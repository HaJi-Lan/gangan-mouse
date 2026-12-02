"""Entry point for the pinned Gitee Marketplace action."""

import base64
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import quote

import requests
from gitee_release import Gitee


GITEE_API = 'https://gitee.com/api/v5'
PART_SIZE = 95_000_000
SPLIT_NOTE = (
    'Gitee 分卷附件：下载同一文件的所有分卷（`.001`、`.002` 等）并放在同一目录，'
    '用 7-Zip 打开 `.001` 还原原文件。'
)


def github_api(endpoint, *options):
    return json.loads(subprocess.check_output(['gh', 'api', endpoint, *options]))


def github_release_assets(github_repo, release_id):
    pages = github_api(f'{github_repo}/releases/{release_id}/assets?per_page=100', '--paginate', '--slurp')
    return [asset for page in pages for asset in page if asset['state'] == 'uploaded']


def require_success(response, operation):
    if not response.ok:
        raise RuntimeError(f'{operation} failed (HTTP {response.status_code}).')


def push_release_tag(tag, owner, repo, username, token):
    ref = f'refs/tags/{tag}'
    commit = subprocess.check_output(['git', 'rev-parse', '--verify', f'{ref}^{{commit}}'], text=True).strip()
    credentials = base64.b64encode(f'{username}:{token}'.encode()).decode()
    print(f'::add-mask::{credentials}', flush=True)
    subprocess.run(
        ['git', 'push', f'https://gitee.com/{owner}/{repo}.git', f'{ref}:{ref}'],
        env={**os.environ, 'GIT_TERMINAL_PROMPT': '0', 'GIT_CONFIG_COUNT': '1',
             'GIT_CONFIG_KEY_0': 'http.https://gitee.com/.extraHeader',
             'GIT_CONFIG_VALUE_0': f'Authorization: Basic {credentials}'},
        check=True,
    )
    return commit


def gitee_release(session, url, release, commit, assets, token):
    tag = release['tag_name']
    response = session.get(f'{url}/tags/{quote(tag, safe="")}', params={'access_token': token}, timeout=30)
    notes = release['body'] or '-'
    if any(asset['size'] > PART_SIZE for asset in assets):
        notes = f'{notes}\n\n{SPLIT_NOTE}'
    metadata = {
        'tag_name': tag,
        'name': release['name'] or tag,
        'body': notes,
        'prerelease': str(release['prerelease']).lower(),
    }
    destination = None
    if response.status_code != 404:
        require_success(response, f'Look up Gitee release {tag}')
        destination = response.json()

    # Gitee can return HTTP 200 with a JSON null when only the Git tag exists.
    if destination is None:
        response = session.post(url, data={**metadata, 'access_token': token,
                                           'target_commitish': commit}, timeout=30)
        require_success(response, f'Create Gitee release {tag}')
        destination = response.json()

    if not isinstance(destination, dict) or not destination.get('id'):
        raise RuntimeError(f'Gitee did not return a release ID for {tag}.')
    if (destination['name'] != metadata['name'] or destination['body'] != notes
            or destination['prerelease'] != release['prerelease']):
        response = session.patch(f'{url}/{destination["id"]}',
                                 data={**metadata, 'access_token': token}, timeout=30)
        require_success(response, 'Update Gitee release')
    return destination


def list_attachment_names(session, url, token):
    names = set()
    page = 1
    while True:
        response = session.get(url, params={'access_token': token, 'page': page, 'per_page': 100}, timeout=30)
        require_success(response, 'List Gitee release attachments')
        attachments = response.json()
        names.update(attachment['name'] for attachment in attachments)
        if len(attachments) < 100:
            return names
        page += 1


def acquire_asset(asset, github_repo, path):
    with path.open('wb') as destination:
        subprocess.run(
            ['gh', 'api', f'{github_repo}/releases/assets/{asset["id"]}',
             '-H', 'Accept: application/octet-stream', '--method', 'GET'],
            stdout=destination, check=True,
        )
    if path.stat().st_size != asset['size']:
        raise RuntimeError(f'Incomplete download for {asset["name"]}.')


def sync_asset(client, repo, release_id, github_repo, asset, existing, *, rotating_release_id=None):
    name, size = asset['name'], asset['size']
    if Path(name).name != name or name in {'', '.', '..'}:
        raise ValueError(f'Invalid release attachment name {name!r}.')
    parts = [name]
    if size > PART_SIZE:
        parts = [f'{name}.{index:03d}' for index in range(1, (size - 1) // PART_SIZE + 2)]
    if existing.issuperset(parts):
        return

    with TemporaryDirectory(prefix='gitee-release-') as directory:
        work = Path(directory)
        original = work / name
        try:
            acquire_asset(asset, github_repo, original)
        except subprocess.CalledProcessError:
            if rotating_release_id is None:
                raise
            # Windows publishing can prune a build while its mirror is still running.
            current_assets = github_release_assets(github_repo, rotating_release_id)
            if any(current['id'] == asset['id'] for current in current_assets):
                raise
            print(f'Skipping {name} because GitHub removed the attachment.', flush=True)
            return
        with original.open('rb') as source:
            for index, part in enumerate(parts):
                if part in existing:
                    continue
                path = work / part
                if len(parts) > 1:
                    source.seek(index * PART_SIZE)
                    path.write_bytes(source.read(PART_SIZE))
                success, result = client.upload_asset(repo, release_id, file_name=part, file_path=path)
                if not success:
                    raise RuntimeError(f'Gitee rejected {part}: {result}')
                existing.add(part)
                if len(parts) > 1:
                    path.unlink()


def main():
    tag = os.environ['RELEASE_TAG']
    token = os.environ['gitee_token']
    github_repo = f'repos/{os.environ["github_owner"]}/{os.environ["github_repo"]}'
    release = github_api(f'{github_repo}/releases/tags/{quote(tag, safe="")}')
    if release['draft']:
        raise ValueError(f'Release {tag} is still a draft.')
    assets = github_release_assets(github_repo, release['id'])

    with requests.Session() as session:
        user = session.get(f'{GITEE_API}/user', params={'access_token': token}, timeout=30)
        require_success(user, 'Identify the Gitee token owner')
        username = user.json()['login']
        owner, repo = os.environ.get('gitee_owner') or username, os.environ['gitee_repo']
        if any(not re.fullmatch(r'[A-Za-z0-9_.-]+', part) or part in {'.', '..'} for part in (owner, repo)):
            raise ValueError('Gitee owner and repository must be individual URL path components.')
        commit = push_release_tag(tag, owner, repo, username, token)
        url = f'{GITEE_API}/repos/{owner}/{repo}/releases'
        destination = gitee_release(session, url, release, commit, assets, token)
        release_id = destination['id']
        existing = list_attachment_names(session, f'{url}/{release_id}/attach_files', token)

    client = Gitee(owner, token)
    rotating_release_id = release['id'] if tag == 'desktop-builds' else None
    for asset in assets:
        sync_asset(client, repo, release_id, github_repo, asset, existing,
                   rotating_release_id=rotating_release_id)


if __name__ == '__main__':
    try:
        main()
    except requests.RequestException:
        sys.exit('Gitee API request failed.')
