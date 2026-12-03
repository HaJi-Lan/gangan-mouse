"""Verify the stable release update over HTTP using a self-contained ZIP."""

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
from pathlib import Path
import struct
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from release_update import resolve, stage


class ReleaseUpdateTests(unittest.TestCase):
    commit = 'a' * 40

    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.program = b'MZ' + bytes(58) + struct.pack('<I', 64) + b'PE\0\0\x64\x86'
        raw = BytesIO()
        with zipfile.ZipFile(raw, 'w') as archive:
            archive.writestr('GanganMouse/runtime/gangan-core-revision', self.commit)
            archive.writestr('GanganMouse/GanganMouse.exe', self.program)
            archive.writestr('GanganMouse/config/account.json', 'must not be extracted')
            archive.writestr('GanganMouse/toolkit/python.exe', 'portable Python')
            archive.writestr('GanganMouse/toolkit/Git/cmd/git.exe', 'portable Git')
        self.bundle = raw.getvalue()
        self.downloads = {'/bundle.zip': self.bundle}
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                data = (json.dumps([fixture.release]).encode() if self.path.startswith('/releases?')
                        else fixture.downloads[self.path])
                self.send_response(200)
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.addCleanup(server.server_close)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.shutdown)
        self.endpoint = f'http://127.0.0.1:{server.server_port}'
        self.release = dict(tag_name='V1.2', draft=False, prerelease=False, assets=[{
            'state': 'uploaded',
            'name': 'GanganMouse-V1.2-Windows-x64.zip',
            'browser_download_url': self.endpoint + '/bundle.zip',
            'size': len(self.bundle),
            'digest': 'sha256:' + hashlib.sha256(self.bundle).hexdigest(),
        }])

    def resolve(self, platform='GitHub', branch='main'):
        return resolve(self.endpoint + '/releases', platform, branch)

    def test_download_extracts_only_the_verified_program(self):
        release, = self.resolve()
        self.assertEqual(release['tag'], 'V1.2')
        stage(self.root, self.commit, **release['package'])
        directory = self.root / 'runtime/release-update'
        self.assertEqual([path.name for path in directory.iterdir()], ['GanganMouse.exe'])
        self.assertEqual((directory / 'GanganMouse.exe').read_bytes(), self.program)
        self.assertFalse((self.root / 'config').exists())

    def test_rejects_bundle_with_wrong_checksum_or_commit(self):
        package = self.resolve()[0]['package']
        with self.assertRaisesRegex(ValueError, '提交'):
            stage(self.root, 'b' * 40, **package)
        package['sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'SHA-256'):
            stage(self.root, self.commit, **package)
        self.assertFalse((self.root / 'runtime/release-update/GanganMouse.exe').exists())

    def test_major_update_stages_runtime_without_extracting_user_files(self):
        release, = self.resolve()
        stage(self.root, self.commit, **release['package'], with_toolkit=True)
        directory = self.root / 'runtime/release-update'
        self.assertEqual((directory / 'toolkit/python.exe').read_text(), 'portable Python')
        self.assertEqual((directory / 'toolkit/Git/cmd/git.exe').read_text(), 'portable Git')
        self.assertFalse((self.root / 'config').exists())

    def test_requires_a_stable_release_with_one_verifiable_base(self):
        self.release['prerelease'] = True
        self.assertEqual(self.resolve(), [])
        self.assertEqual(len(self.resolve(branch='dev')), 1)
        self.release['prerelease'] = False
        digest = self.release['assets'][0]['digest']
        self.release['assets'][0]['digest'] = None
        self.assertEqual(self.resolve(), [])
        self.release['assets'][0]['digest'] = digest
        self.release['assets'] *= 2
        self.assertEqual(self.resolve(), [])

    def test_gitee_joins_parts_in_order_and_verifies_full_zip(self):
        name = 'GanganMouse-V1.2-Windows-x64.zip'
        checksum = f'{hashlib.sha256(self.bundle).hexdigest()}  {name}\n'.encode()
        start = len(self.bundle) // 3
        files = {'.003': self.bundle[2 * start:], '.001': self.bundle[:start],
                 '.002': self.bundle[start:2 * start], '.sha256': checksum}
        self.release.pop('draft')
        self.release['assets'] = [
            {'name': name + suffix, 'browser_download_url': self.endpoint + '/' + name + suffix}
            for suffix, data in files.items()
        ]
        self.downloads.update({'/' + name + suffix: data for suffix, data in files.items()})
        package = self.resolve('Gitee')[0]['package']
        stage(self.root, self.commit, **package)
        self.assertEqual((self.root / 'runtime/release-update/GanganMouse.exe').read_bytes(), self.program)
        self.release['assets'].pop(2)
        self.assertEqual(self.resolve('Gitee'), [])
        self.downloads['/' + name + '.002'] = b'corrupt part'
        with self.assertRaisesRegex(ValueError, 'SHA-256'):
            stage(self.root, self.commit, **package)
