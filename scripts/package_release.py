"""Build the portable Windows base ZIP from a clean commit and local runtimes."""
import argparse
from fnmatch import fnmatchcase
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = 'https://github.com/HaJi-Lan/gangan-mouse.git'
PYTHON_RUNTIME = (3, 14)
LEGACY_TOOLKIT_EXCLUDES = (
    'fluentui.dll', 'FramelessHelperCore.dll', 'FramelessHelperQuick.dll',
    # Only the removed AutoCheckinBigGod task needs these packages.
    'Lib/site-packages/frida', 'Lib/site-packages/frida-*.dist-info',
    'Lib/site-packages/frida_tools', 'Lib/site-packages/frida_tools-*.dist-info',
    'Lib/site-packages/oas_checkin_biggod', 'Lib/site-packages/oas_checkin_biggod-*.dist-info',
    'Lib/site-packages/prompt_toolkit', 'Lib/site-packages/prompt_toolkit-*.dist-info',
    'Lib/site-packages/wcwidth', 'Lib/site-packages/wcwidth-*.dist-info',
    'Scripts/frida.exe', 'Scripts/frida-*.exe',
)
PYTHON_INSTALL_EXCLUDES = (
    # The release runtime does not compile Python extensions or use the GUI toolkit.
    'Doc', 'Include', 'include', 'libs', 'tcl', 'Tools',
    'python-3.*-amd64.exe', 'python-3.*-amd64.exe.*',
    'DLLs/_tkinter.pyd', 'DLLs/tcl*.dll', 'DLLs/tk*.dll',
    'Lib/ensurepip', 'Lib/idlelib', 'Lib/test', 'Lib/tkinter',
    'Lib/turtledemo', 'Lib/venv',
    'Lib/site-packages/PyWin32.chm',
)


def git(*args, cwd=ROOT):
    return subprocess.check_output(['git', *args], cwd=cwd).decode().strip()


def copy_tree(source, destination, excluded=()):
    def ignore(directory, names):
        relative = Path(directory).relative_to(source)
        return [name for name in names if name in ('__pycache__', '.pytest_cache')
                or name.endswith(('.pyc', '.pyo'))
                or any(fnmatchcase((relative / name).as_posix(), pattern) for pattern in excluded)]
    shutil.copytree(source, destination, ignore=ignore)


def locked_requirements(path):
    return {line.split(' #', 1)[0].strip() for line in path.read_text('utf-8').splitlines()
            if line.strip() and not line.lstrip().startswith('#')}


def stage(destination, runtime_base=None):
    if git('status', '--porcelain'):
        raise RuntimeError('Commit source changes before packaging')
    if destination.exists():
        raise RuntimeError('Stage already exists; choose a new directory')
    destination.parent.mkdir(parents=True, exist_ok=True)
    commit = git('rev-parse', 'HEAD')
    subprocess.run(['git', 'clone', '--no-local', '--no-checkout', str(ROOT), str(destination)], check=True)
    git('checkout', '-B', 'main', commit, cwd=destination)
    git('remote', 'set-url', 'origin', SOURCE, cwd=destination)
    git('config', 'credential.helper', '', cwd=destination)
    git('config', 'core.autocrlf', 'true', cwd=destination)
    # A fresh clone has no credentials, developer identity, old OAS history, or local agent files.
    shutil.copy2(ROOT / 'GanganMouse.exe', destination / 'GanganMouse.exe')
    shutil.copy2(ROOT / 'GanganMouseUpdater.exe', destination / 'GanganMouseUpdater.exe')
    if runtime_base is not None:
        if (runtime_base / 'requirements-in.txt').read_text('utf-8') != (destination / 'requirements-in.txt').read_text('utf-8'):
            raise RuntimeError('requirements-in.txt changed. Package with a toolkit prepared for this commit.')
        if not locked_requirements(destination / 'requirements.txt') <= locked_requirements(runtime_base / 'requirements.txt'):
            raise RuntimeError('New or changed packages require a toolkit prepared for this commit.')
        runtime_python = runtime_base / 'toolkit/python.exe'
        version = subprocess.check_output(
            [str(runtime_python), '-c', 'import sys; print(".".join(map(str, sys.version_info[:2])))'],
            cwd=runtime_base,
        ).decode().strip()
        if tuple(map(int, version.split('.'))) != PYTHON_RUNTIME:
            raise RuntimeError(f'Toolkit Python must be {PYTHON_RUNTIME[0]}.{PYTHON_RUNTIME[1]}, found {version}.')
        copy_tree(
            runtime_base / 'toolkit', destination / 'toolkit',
            LEGACY_TOOLKIT_EXCLUDES + PYTHON_INSTALL_EXCLUDES,
        )
    else:
        copy_tree(ROOT / 'runtime/upstream/toolkit', destination / 'toolkit', ('Git', *LEGACY_TOOLKIT_EXCLUDES))
        git_runtime = Path(shutil.which('git')).resolve().parents[1]
        if not (git_runtime / 'LICENSE.txt').is_file():
            raise RuntimeError('A complete Git for Windows runtime with LICENSE.txt is required')
        copy_tree(git_runtime, destination / 'toolkit/Git')
    # Clients download prebuilt programs; compiler and crate caches remain in CI
    # and developer checkouts. Python and Git retain their component licenses.
    (destination / 'runtime').mkdir()
    (destination / 'runtime/gangan-core-revision').write_text(git('rev-parse', 'HEAD'), encoding='ascii')
    print(json.dumps({'stage': str(destination), 'commit': git('rev-parse', 'HEAD')}, ensure_ascii=False), flush=True)


def archive(source, output):
    if git('status', '--porcelain', cwd=source):
        raise RuntimeError('Stage source differs from its commit')
    output.parent.mkdir(parents=True, exist_ok=True)
    paths = []
    for path in source.rglob('*'):
        if not path.is_file():
            continue
        rel = path.relative_to(source)
        if rel.parts[0] == '.build-tools':
            continue
        if path.name.startswith(('.global-cache', '.package-cache')):
            continue
        if rel.parts[0] in ('target', 'log', 'runtime') or '__pycache__' in rel.parts or path.suffix in ('.pyc', '.pyo'):
            if rel.as_posix() != 'runtime/gangan-core-revision':
                continue
        if rel.parts[0] == 'config' and path.name != 'template.json':
            continue
        if rel.parts[0] == '.git' and (rel.parts[1] in ('logs', 'hooks') or path.name in ('FETCH_HEAD', 'ORIG_HEAD', 'COMMIT_EDITMSG')):
            continue
        paths.append(path)
    assert not any('.git-credentials' in p.parts or p.name in ('credentials', 'credentials.toml', '.env') for p in paths)
    with zipfile.ZipFile(output, 'x', zipfile.ZIP_DEFLATED, compresslevel=6, allowZip64=True, strict_timestamps=False) as bundle:
        for index, path in enumerate(sorted(paths)):
            bundle.write(path, 'GanganMouse/' + path.relative_to(source).as_posix())
            if index % 2000 == 0:
                print(f'Packed {index}/{len(paths)} files', flush=True)
    with zipfile.ZipFile(output) as bundle:
        assert bundle.testzip() is None
        names = set(bundle.namelist())
        for required in ('GanganMouse.exe', 'GanganMouseUpdater.exe', 'README.md', 'LICENSE', '.git/HEAD',
                         'WebView2Loader.dll', 'licenses/WebView2Loader.txt',
                         'toolkit/python.exe', 'toolkit/Git/cmd/git.exe'):
            assert 'GanganMouse/' + required in names, required
        assert not any(name.startswith('GanganMouse/.build-tools/') for name in names)
    hasher = hashlib.sha256()
    with output.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            hasher.update(chunk)
    digest = hasher.hexdigest()
    output.with_suffix('.zip.sha256').write_text(f'{digest}  {output.name}\n', encoding='ascii')
    print(json.dumps({'zip': str(output), 'bytes': output.stat().st_size, 'sha256': digest}, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('operation', choices=('stage', 'zip'))
    parser.add_argument('--stage', type=Path, required=True)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--runtime-base', type=Path, help='Extracted base package for the same Python dependencies')
    args = parser.parse_args()
    if args.operation == 'stage':
        stage(args.stage.resolve(), args.runtime_base.resolve() if args.runtime_base else None)
    else:
        if not args.output:
            parser.error('--output is required for zip')
        archive(args.stage.resolve(), args.output.resolve())
