"""Find Windows releases and extract the program from a verified ZIP."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import struct
import sys
from tempfile import TemporaryDirectory
import zipfile

import requests
from requests.adapters import HTTPAdapter
from urllib3.util.retry import Retry


MAX_ARCHIVE = 2 * 1024**3
MAX_EXE = 64 * 1024**2
BLOCK_SIZE = 1024**2
BASE_NAME = r'GanganMouse-.+-Windows-x64\.zip'


def download_session(url):
    session = requests.Session()
    # Keep the system or environment proxy across the redirect to GitHub's CDN.
    session.trust_env = False
    session.proxies = {key: requests.utils.prepend_scheme_if_needed(value, 'http')
                       for key, value in requests.utils.get_environ_proxies(url).items()
                       if key in ('http', 'https', 'all') and value}
    session.verify = os.environ.get('REQUESTS_CA_BUNDLE') or os.environ.get('CURL_CA_BUNDLE') or True
    session.headers['User-Agent'] = 'GanganMouse-Updater'
    retry = HTTPAdapter(max_retries=Retry(total=2, connect=2, read=0, backoff_factor=0.5,
                                          status_forcelist=(502, 503, 504), allowed_methods=('GET',)))
    session.mount('https://', retry)
    session.mount('http://', retry)
    return session


def http_url(value):
    return isinstance(value, str) and value.startswith(('https://', 'http://'))


def github_package(assets):
    packages = [asset for asset in assets if asset.get('state') == 'uploaded'
                and re.fullmatch(BASE_NAME, asset['name'])]
    if len(packages) != 1:
        return None
    asset = packages[0]
    url, size, digest = asset.get('browser_download_url'), asset.get('size'), asset.get('digest') or ''
    if http_url(url) and isinstance(size, int) and 0 < size <= MAX_ARCHIVE:
        if re.fullmatch(r'sha256:[0-9a-f]{64}', digest):
            return dict(urls=[url], size=size, sha256=digest.removeprefix('sha256:'))
    return None


def gitee_package(assets):
    checksums = [asset for asset in assets if re.fullmatch(BASE_NAME + r'\.sha256', asset['name'])]
    if len(checksums) != 1:
        return None
    checksum = checksums[0]
    name = checksum['name'].removesuffix('.sha256')
    full = [asset for asset in assets if asset['name'] == name]
    if full:
        if len(full) != 1:
            return None
        parts = full
    else:
        parts = sorted((asset for asset in assets
                        if re.fullmatch(re.escape(name) + r'\.[0-9]{3}', asset['name'])),
                       key=lambda asset: asset['name'])
        if not parts or any(asset['name'] != f'{name}.{index:03d}'
                            for index, asset in enumerate(parts, 1)):
            return None
    urls = [part.get('browser_download_url') for part in parts]
    checksum_url = checksum.get('browser_download_url')
    if http_url(checksum_url) and all(map(http_url, urls)):
        return dict(urls=urls, checksum_url=checksum_url)
    return None


def resolve(endpoint, platform, branch):
    package_for = github_package if platform == 'GitHub' else gitee_package
    candidates = []
    with download_session(endpoint) as session:
        page = 1
        while True:
            response = session.get(endpoint, params={'page': page, 'per_page': 30}, timeout=(20, 90))
            response.raise_for_status()
            releases = response.json()
            for release in releases:
                if release.get('draft') or (branch == 'main' and release.get('prerelease')):
                    continue
                package = package_for(release.get('assets') or [])
                if package:
                    candidates.append(dict(tag=release['tag_name'],
                                           target=release.get('target_commitish') or '',
                                           package=package))
            if len(releases) < 30:
                return candidates
            page += 1


def extract_program(bundle, commit, destination):
    with zipfile.ZipFile(bundle) as archive:
        revision = archive.getinfo('GanganMouse/runtime/gangan-core-revision')
        if revision.file_size > 128 or archive.read(revision).decode('ascii').strip() != commit:
            raise ValueError('基础包中的源码提交与 Release 标签不匹配')
        program = archive.getinfo('GanganMouse/GanganMouse.exe')
        if not 64 <= program.file_size <= MAX_EXE:
            raise ValueError('基础包中的程序大小无效')
        with archive.open(program) as source, destination.open('xb') as target:
            while block := source.read(BLOCK_SIZE):
                target.write(block)
    with destination.open('rb') as program:
        header = program.read(64)
        offset = struct.unpack_from('<I', header, 60)[0]
        program.seek(offset)
        if header[:2] != b'MZ' or program.read(6) != b'PE\0\0\x64\x86':
            raise ValueError('基础包中的程序不是 Windows x64 EXE')


def read_checksum(url):
    with download_session(url) as session, session.get(url, stream=True, timeout=(20, 90)) as response:
        response.raise_for_status()
        data = response.raw.read(1025, decode_content=True)
    match = re.fullmatch(rb'([0-9a-fA-F]{64})(?:[ \t]+[^\r\n]+)?\r?\n?', data)
    if not match or len(data) > 1024:
        raise ValueError('基础包缺少有效的 SHA-256')
    return match[1].decode('ascii').lower()


def extract_toolkit(bundle, destination):
    required = {'python.exe', 'Git/cmd/git.exe'}
    prefix = 'GanganMouse/toolkit/'
    total = 0
    with zipfile.ZipFile(bundle) as archive:
        for member in archive.infolist():
            if member.is_dir() or not member.filename.startswith(prefix):
                continue
            name = member.filename.removeprefix(prefix)
            relative = PureWindowsPath(name)
            if (relative.anchor or not relative.parts or '\\' in name
                    or any(part in ('', '.', '..') or part.rstrip(' .') != part
                           or re.search(r'[:*?"<>|\x00-\x1f]', part)
                           or PureWindowsPath(part).is_reserved() for part in name.split('/'))):
                raise ValueError('基础包中的运行环境路径无效')
            total += member.file_size
            if total > MAX_ARCHIVE:
                raise ValueError('基础包中的运行环境超出允许大小')
            target = destination.joinpath(*relative.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(member) as source, target.open('xb') as output:
                shutil.copyfileobj(source, output, BLOCK_SIZE)
            required.discard(name)
    if required:
        raise ValueError('基础包缺少 Python 或 Git 运行环境')


def stage(root, commit, urls, size=None, sha256=None, checksum_url=None, with_toolkit=False):
    directory = root / 'runtime' / 'release-update'
    directory.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix='download-', dir=directory) as temporary:
        bundle = Path(temporary) / 'release.zip'
        digest = hashlib.sha256()
        downloaded = 0
        if checksum_url:
            sha256 = read_checksum(checksum_url)
        with bundle.open('xb') as target:
            for url in urls:
                with download_session(url) as session, session.get(url, stream=True, timeout=(20, 90)) as response:
                    response.raise_for_status()
                    for block in response.iter_content(BLOCK_SIZE):
                        downloaded += len(block)
                        if downloaded > (size if size is not None else MAX_ARCHIVE):
                            raise ValueError('基础包超出允许的文件大小')
                        digest.update(block)
                        target.write(block)
        if (size is not None and downloaded != size) or digest.hexdigest() != sha256:
            raise ValueError('基础包大小或 SHA-256 校验失败')
        program = Path(temporary) / 'GanganMouse.exe'
        extract_program(bundle, commit, program)
        if with_toolkit:
            toolkit = Path(temporary) / 'toolkit'
            extract_toolkit(bundle, toolkit)
            shutil.rmtree(directory / 'toolkit', ignore_errors=True)
            toolkit.replace(directory / 'toolkit')
        program.replace(directory / 'GanganMouse.exe')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    resolve_command = commands.add_parser('resolve')
    resolve_command.add_argument('endpoint')
    resolve_command.add_argument('platform', choices=('GitHub', 'Gitee'))
    resolve_command.add_argument('branch', choices=('main', 'dev'))
    stage_command = commands.add_parser('stage')
    stage_command.add_argument('root', type=Path)
    stage_command.add_argument('commit')
    stage_command.add_argument('package', type=json.loads)
    stage_command.add_argument('--with-toolkit', action='store_true')
    args = parser.parse_args()
    if args.command == 'resolve':
        print(json.dumps(resolve(args.endpoint, args.platform, args.branch)))
    else:
        stage(args.root, args.commit, **args.package, with_toolkit=args.with_toolkit)


if __name__ == '__main__':
    try:
        main()
    except requests.HTTPError as error:
        sys.exit(f'无法获取正式版本（HTTP {error.response.status_code}）')
    except requests.RequestException as error:
        sys.exit(f'更新连接失败（{type(error).__name__}）')
    except (OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
        sys.exit(str(error))
