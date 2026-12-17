"""Resolve and stage the official Windows base package for the desktop updater."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import stat
import tempfile
import zipfile

import requests


REPOSITORY = 'https://github.com/HaJi-Lan/gangan-mouse'
RELEASE_API = 'https://api.github.com/repos/HaJi-Lan/gangan-mouse/releases/latest'
GITHUB_PROXIES = ('gh-proxy.com', 'gh-proxy.org', 'ghfast.top')
TAG = r'V[0-9]+(?:\.[0-9]+){1,2}'
MAX_ARCHIVE = 2 * 1024**3
MAX_UNPACKED = 8 * 1024**3
CHUNK = 1024**2


def archive_name(tag):
    if not re.fullmatch(TAG, tag):
        raise ValueError('发行版标签格式无效')
    return f'GanganMouse-{tag}-Windows-x64.zip'


def github_urls(url):
    return [url, *(f'https://{host}/{url}' for host in GITHUB_PROXIES)]


def get_github(url, requester=None, **kwargs):
    errors = []
    requester = requester or requests.get
    for candidate in github_urls(url):
        try:
            response = requester(candidate, **kwargs)
            response.raise_for_status()
            return response
        except requests.RequestException as error:
            errors.append(f'{candidate}: {error}')
    raise requests.RequestException('All GitHub sources failed. ' + ' | '.join(errors))


def resolve():
    response = get_github(RELEASE_API, timeout=(15, 30), headers={'User-Agent': 'GanganMouse-Updater'})
    release = response.json()
    tag = release['tag_name']
    if release['draft'] or release['prerelease']:
        raise ValueError('找不到正式发行版')
    assets = [asset for asset in release['assets'] if asset['name'] == archive_name(tag)
              and asset['state'] == 'uploaded']
    if len(assets) != 1:
        raise ValueError('正式发行版缺少 Windows x64 基础包')
    asset = assets[0]
    digest = asset.get('digest') or ''
    size = asset['size']
    if not re.fullmatch(r'sha256:[a-f0-9]{64}', digest) or not 0 < size <= MAX_ARCHIVE:
        raise ValueError('基础包缺少有效的 SHA-256 或大小')
    return {'tag': tag, 'size': size, 'sha256': digest[7:]}


def unpack(bundle, target, commit, report=lambda stage, percent: None):
    with zipfile.ZipFile(bundle) as archive:
        entries = archive.infolist()
        if len(entries) > 100_000 or sum(entry.file_size for entry in entries) > MAX_UNPACKED:
            raise ValueError('基础包解压后体积超出限制')
        paths = {}
        for entry in entries:
            name = entry.filename
            parts = name.rstrip('/').split('/')
            if (len(parts) < 2 or parts[0] != 'GanganMouse' or '\\' in name
                    or entry.orig_filename != name or stat.S_ISLNK(entry.external_attr >> 16)
                    or any(part in ('', '.', '..') or re.search(r'[<>:"|?*\x00-\x1f]', part)
                           or part.endswith((' ', '.')) or PureWindowsPath(part).is_reserved()
                           for part in parts[1:])):
                raise ValueError(f'基础包包含不可解压的路径：{name}')
            relative = '/'.join(parts[1:])
            key = relative.casefold()
            if key in paths:
                raise ValueError(f'基础包包含重复路径：{name}')
            paths[key] = (relative, entry)

        for filename in ('GanganMouse.exe', 'GanganMouseUpdater.exe', 'WebView2Loader.dll', '.git/HEAD',
                         'toolkit/python.exe', 'toolkit/Git/cmd/git.exe', 'runtime/gangan-core-revision',
                         'scripts/release_update.py', 'bridge/worker.py', 'config/template.json', 'script.py'):
            if filename.casefold() not in paths or paths[filename.casefold()][1].is_dir():
                raise ValueError(f'基础包缺少文件：{filename}')
        revision = paths['runtime/gangan-core-revision'][1]
        if revision.file_size > 128 or archive.read(revision).decode('ascii').strip() != commit:
            raise ValueError('基础包版本与发行版标签指向的提交不同')
        percent = 0
        report('unpack', percent)
        for count, (relative, entry) in enumerate(paths.values(), 1):
            destination = target / relative
            if entry.is_dir():
                destination.mkdir(parents=True, exist_ok=True)
            else:
                destination.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(entry) as source, destination.open('xb') as output:
                    shutil.copyfileobj(source, output, CHUNK)
            completed = count * 100 // len(paths)
            if completed != percent:
                percent = completed
                report('unpack', percent)


def stage(tag, expected_size, expected_hash, commit, target, report=lambda stage, percent: None):
    url = f'{REPOSITORY}/releases/download/{tag}/{archive_name(tag)}'
    digest = hashlib.sha256()
    downloaded = 0
    percent = 0
    report('download', percent)
    with tempfile.TemporaryFile(dir=target.parent) as bundle:
        with requests.Session() as session:
            # Keep the selected proxy on GitHub's redirect to the asset CDN.
            session.trust_env = False
            session.proxies = {key: requests.utils.prepend_scheme_if_needed(value, 'http')
                               for key, value in requests.utils.get_environ_proxies(url).items()
                               if key in ('http', 'https', 'all') and value}
            session.verify = os.environ.get('REQUESTS_CA_BUNDLE') or os.environ.get('CURL_CA_BUNDLE') or True
            with get_github(url, requester=session.get,
                            headers={'User-Agent': 'GanganMouse-Updater'},
                            stream=True, timeout=(20, 90)) as response:
                for block in response.iter_content(CHUNK):
                    downloaded += len(block)
                    if downloaded > expected_size:
                        raise ValueError('基础包下载大小超出发行版记录')
                    digest.update(block)
                    bundle.write(block)
                    completed = downloaded * 100 // expected_size
                    if completed != percent:
                        percent = completed
                        report('download', percent)
        report('verify', None)
        if downloaded != expected_size or digest.hexdigest() != expected_hash:
            raise ValueError('基础包下载不完整或 SHA-256 校验失败')
        bundle.seek(0)
        unpack(bundle, target, commit, report)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    commands.add_parser('resolve')
    download = commands.add_parser('stage')
    download.add_argument('tag')
    download.add_argument('size', type=int)
    download.add_argument('sha256')
    download.add_argument('commit')
    download.add_argument('target', type=Path)
    args = parser.parse_args()
    if args.action == 'resolve':
        print(json.dumps(resolve()))
    else:
        stage(args.tag, args.size, args.sha256, args.commit, args.target,
              lambda name, percent: print(json.dumps([name, percent]), flush=True))
