#!/usr/bin/env python3
"""Check artifact layouts and all-or-nothing extraction with synthetic bytes."""
import os
from pathlib import Path
import runpy
import stat
import struct
import tempfile
import unittest
from unittest import mock
import zipfile


unpack = runpy.run_path(str(Path(__file__).resolve().parents[2] / 'Scripts/ci_unpack_artifact.py'))['unpack']
ERRORS = (ValueError, OSError, zipfile.BadZipFile, RuntimeError)


class UnpackArtifactTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix='coderim-artifact-')
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.source, self.dest = self.root / 'raw', self.root / 'new/verified'
        self.source.mkdir()
        self.archive = self.source / 'download'

    def write(self, names, method=zipfile.ZIP_STORED):
        with zipfile.ZipFile(self.archive, 'w', compression=method) as z:
            for i, name in enumerate(names):
                z.writestr(name, bytes(range(256)) + str(i).encode())

    def reject(self, *, existing=False):
        with self.assertRaisesRegex(ERRORS, r'\S'):
            unpack(self.source, self.dest)
        if not existing:
            self.assertFalse(self.dest.exists() or self.dest.is_symlink())
        self.assertFalse((self.dest.parent / 'escaped').exists() or (self.root / 'escaped').exists())

    def test_windows_742_and_signed_menu_probe_layouts(self):
        windows = [f'Artifacts/CodeRim-Windows-2.1.41-{arch}{suffix}{checksum}'
                   for arch in ('arm64', 'x64') for suffix in ('-Setup.msi', '.zip') for checksum in ('', '.sha256')]
        windows.append('Artifacts/SHA256SUMS-windows.txt')
        windows += [f'Windows/tests/{p}/bin/Release/net10.0/TestResults/{p}_net10.0_x64.log'
                    for p in ('CodeRim.Core.Tests', 'CodeRim.UsageCore.Tests')]
        menu = ['observations.json']
        for side in ('release', 'rust'):
            menu += [f'{side}/MenuProbe.app/Contents/{f}' for f in
                     ('MacOS/MenuProbe', 'Info.plist', '_CodeSignature/CodeResources')]
            menu += [f'{side}{suffix}-popup.png' for suffix in ('', '-button', '-repeat')]
        for names, method in ((windows, zipfile.ZIP_STORED), (menu, zipfile.ZIP_DEFLATED)):
            self.write(names, method)
            dest = self.dest / str(method)
            unpack(self.source, dest)
            actual = {f.relative_to(dest).as_posix(): f.read_bytes() for f in dest.rglob('*') if f.is_file()}
            self.assertEqual(actual, {name: bytes(range(256)) + str(i).encode() for i, name in enumerate(names)})

    def test_unsafe_names_types_and_collisions(self):
        slash = zipfile.ZipInfo('entry')
        slash.filename = r'dir\file'  # Keep the raw separator even on a Windows writer.
        bad = (slash, '../escaped', 'x/../y', 'x/./y', 'x//y', (self.root / 'escaped').as_posix(),
               'C:/path', 'a:b', 'a b', 'é', 'bad./x', 'bad.', 'Nul.txt', 'aux/file', 'com1.LOG', 'LPT9', 'folder/')
        conflicts = [('a', 'A'), ('dir/a', 'DIR/b'), ('dir', 'dir/a'), ('dir/a', 'dir'), ('a', 'A/b')]
        for kind in (stat.S_IFLNK, stat.S_IFIFO, stat.S_IFDIR):
            entry = zipfile.ZipInfo('entry')
            entry.create_system, entry.external_attr = 3, (kind | 0o777) << 16
            conflicts.append(('ok', entry))
        for names in conflicts + [('ok', name) for name in bad]:
            with self.subTest(names=names):
                self.write(names)
                self.reject()

    def test_corrupt_second_member_and_truncated_archive_leave_no_output(self):
        self.write(['ok', 'broken'])
        raw = self.archive.read_bytes()
        for damaged in (raw[:-22], raw.replace(bytes(range(256)) + b'1', b'x' * 257)):
            self.archive.write_bytes(damaged)
            self.reject()

    def test_member_count_and_total_declared_size(self):
        self.write(str(i) for i in range(1025))
        self.reject()
        self.write(['a', 'b'])
        data = bytearray(self.archive.read_bytes())
        # Two small stored entries claim slightly over 2 GiB together, without allocating it.
        for offset in (data.index(b'PK\x01\x02'), data.rindex(b'PK\x01\x02')):
            struct.pack_into('<I', data, offset + 24, (1 << 30) + 1)
        self.archive.write_bytes(data)
        self.reject()

    def test_only_successful_hosted_restores_discard_the_raw_copy(self):
        self.write(["payload"])
        raw = self.root / "raw-store"
        self.source.rename(raw)
        archive = raw / self.archive.name
        env = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "RUNNER_TEMP": str(self.root)}
        for wrong in ({"GITHUB_ACTIONS": "false"}, {"RUNNER_ENVIRONMENT": "self-hosted"}, {"RUNNER_TEMP": str(raw)}):
            with mock.patch.dict(os.environ, {**env, **wrong}), self.assertRaises(ValueError):
                unpack(raw, self.dest, discard_download=True)
            self.assertTrue(archive.is_file())
        with mock.patch.dict(os.environ, env):
            original = archive.read_bytes()
            archive.write_bytes(b"truncated")
            with self.assertRaises(zipfile.BadZipFile):
                unpack(raw, self.dest, discard_download=True)
            self.assertEqual(archive.read_bytes(), b"truncated")
            archive.write_bytes(original)
            kept = self.root / "kept"
            with mock.patch.object(Path, "unlink", side_effect=PermissionError()), \
                    self.assertRaisesRegex(RuntimeError, "restored but"):
                unpack(raw, kept, discard_download=True)
            self.assertEqual(archive.read_bytes(), original)
            self.assertEqual((kept / "payload").read_bytes(), bytes(range(256)) + b"0")
            unpack(raw, self.dest, discard_download=True)
            self.assertFalse(archive.exists())
            self.assertEqual((self.dest / "payload").read_bytes(), bytes(range(256)) + b"0")

    def test_input_count_and_stale_destination(self):
        self.reject()
        self.write(['file'])
        extra = self.source / 'extra'
        extra.write_bytes(self.archive.read_bytes())
        self.reject()
        extra.unlink()
        self.dest.mkdir(parents=True)
        self.reject(existing=True)
        self.dest.rmdir()
        self.dest.symlink_to(self.source, target_is_directory=True)
        self.reject(existing=True)
        self.assertTrue(self.dest.is_symlink())
        self.assertEqual(list(self.source.iterdir()), [self.archive])
        self.dest.unlink()
        target = self.archive.rename(self.root / 'outside')
        self.archive.symlink_to(target)
        self.reject()


if __name__ == '__main__':
    unittest.main()
