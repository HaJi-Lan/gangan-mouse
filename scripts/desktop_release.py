"""Publish and retain the Windows update assets for the selected main revision."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess

from install_prebuilt import binary_revision, file_hash, validate_manifest


TAG = 'desktop-builds'
SUFFIXES = ('LICENSE.txt', 'NOTICES.txt', 'Windows-x64.exe', 'Windows-x64.json')
ASSET_NAME = re.compile(r'GanganMouse-([0-9a-f]{40})-(' + '|'.join(map(re.escape, SUFFIXES)) + ')')


def gh(*args):
    return subprocess.check_output(['gh', *args], encoding='utf-8')


def release_assets(repo):
    endpoint = f'repos/{repo}/releases/tags/{TAG}'
    try:
        release = json.loads(gh('api', endpoint))
    except subprocess.CalledProcessError as error:
        # The CLI prints the REST body on errors as well as a message on stderr.
        body = json.loads(error.stdout or '{}')
        if str(body.get('status')) != '404':
            raise
        return None
    if release['draft'] or release['tag_name'] != TAG:
        raise RuntimeError(f'{TAG} must be a published release')
    groups = {}
    pages = json.loads(gh('api', '--paginate', '--slurp',
                          f'repos/{repo}/releases/{release["id"]}/assets?per_page=100'))
    for asset in (entry for page in pages for entry in page):
        match = ASSET_NAME.fullmatch(asset['name'])
        if match:
            commit, suffix = match.groups()
            groups.setdefault(commit, {})[suffix] = asset
    return groups


def complete(group):
    return all(suffix in group and group[suffix]['state'] == 'uploaded'
               and group[suffix]['size'] > 0 and group[suffix].get('digest') for suffix in SUFFIXES)


def verified(repo, commit, group):
    if not complete(group):
        return False
    manifest_id = group['Windows-x64.json']['id']
    data = gh('api', '-H', 'Accept: application/octet-stream', f'repos/{repo}/releases/assets/{manifest_id}')
    try:
        manifest = json.loads(data)
        validate_manifest(manifest, commit)
    except ValueError:
        return False
    exe = group['Windows-x64.exe']
    return (exe['size'], exe['digest']) == (manifest['size'], f'sha256:{manifest["sha256"]}')


def output(**values):
    with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as stream:
        for key, value in values.items():
            print(f'{key}={value}', file=stream)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('plan', 'publish'))
    args = parser.parse_args()
    repo = os.environ['GH_REPO']
    head = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
    commit = binary_revision(Path.cwd(), head)
    inventory = release_assets(repo)
    groups = inventory or {}
    ready = verified(repo, commit, groups.get(commit, {}))
    if args.mode == 'plan':
        print(f'Push {head} uses Windows build {commit}. Existing assets verified: {ready}')
        output(commit=commit, build=str(not ready).lower())
        return

    if not ready:
        if inventory is None:
            gh('release', 'create', TAG, '--prerelease', '--target', commit,
               '--title', 'Desktop update binaries', '--notes',
               'Windows x64 executables and SHA-256 manifests for in-app updates. For first-time use, download the base ZIP from the latest stable release.')
        files = {suffix: Path('desktop-assets') / f'GanganMouse-{commit}-{suffix}' for suffix in SUFFIXES}
        # Upload the manifest after its EXE and notices so clients see a complete build.
        for path in files.values():
            gh('release', 'upload', TAG, str(path), '--clobber')
        groups = release_assets(repo)
        current = groups.get(commit, {})
        if not verified(repo, commit, current):
            raise RuntimeError(f'GitHub assets for {commit} failed verification')
        for suffix, path in files.items():
            if current[suffix]['digest'] != 'sha256:' + file_hash(path):
                raise RuntimeError(f'GitHub digest differs from the build for {path.name}')

    previous = (revision for revision in
                subprocess.check_output(['git', 'log', '--first-parent', '--format=%H', commit], text=True).splitlines()[1:]
                if verified(repo, revision, groups.get(revision, {})))
    keep = {commit, next(previous, None)}
    for revision, group in groups.items():
        if revision not in keep:
            for asset in group.values():
                gh('api', '--method', 'DELETE', f'repos/{repo}/releases/assets/{asset["id"]}')
                print(f'Removed {asset["name"]}')
    output(uploaded=str(not ready).lower())


if __name__ == '__main__':
    main()
