"""Exercise the same inventory gates used after native release qualification."""
import json
import os
import shutil
from pathlib import Path
import subprocess
import tarfile
import tempfile
import tomllib
import unittest
import zipfile

import console_check as stage
import kit_support as kit

REVISION = 'a' * 40


class Distribution(unittest.TestCase):
    def test_workspace(self):
        metadata = stage.metadata()
        stage.check_bins(metadata)
        package = next(p for p in metadata['packages'] if p['name'] == 'ax-core')
        console = next(t for t in package['targets'] if t['name'] == 'ax-console')
        package['targets'].append(dict(console, name='ax-core'))
        with self.assertRaisesRegex(ValueError, 'workspace bins'):
            stage.check_bins(metadata)
        package['targets'].pop()
        console['src_path'] = str(Path('tools/wrapper.rs').resolve())
        with self.assertRaisesRegex(ValueError, 'workspace bins'):
            stage.check_bins(metadata)

    def test_actual_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / 'build'
            source.mkdir()
            for name in ('ax-console', 'ax-devkit'):
                (source / (name + stage.SUFFIX)).write_bytes(name.encode())
            install = root / 'kit/apps'
            expected = stage.stage_pair(source, root, REVISION)
            self.assertEqual(sorted(p.name for p in install.iterdir()),
                             ['ax-console' + stage.SUFFIX, 'ax-devkit' + stage.SUFFIX])
            console = install / ('ax-console' + stage.SUFFIX)
            for extra in ('copy-floor' + stage.SUFFIX, 'ax-player' + stage.SUFFIX, 'launch.cmd'):
                path = install / extra
                shutil.copy2(console, path)
                with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, 'stage contents'):
                    stage.check_files(install, expected)
                path.unlink()
            console.unlink()
            with self.assertRaisesRegex(ValueError, 'stage contents'):
                stage.check_files(install, expected)
            console.write_bytes(b'wrapper')
            with self.assertRaisesRegex(ValueError, 'stage identity'):
                stage.check_files(install, expected)

    def test_archives(self):
        # Check the archive against the tracked inputs independently of the packager.
        tracked = set(subprocess.check_output(
            ['git', 'ls-files', 'docs/*-LICENSE.txt', 'authoring/textures', 'examples/frames'],
            cwd=kit.ROOT, text=True).splitlines())
        notices = {p for p in tracked if p.endswith('-LICENSE.txt')} | {'LICENSE-APACHE', 'LICENSE-MIT'}
        packages = tomllib.loads((kit.ROOT / 'Cargo.lock').read_text(encoding='utf-8'))['package']
        sources = {p['name']: p['checksum'] for p in packages if p['name'].startswith('symphonia')}
        for suffix, target, extension in [('.exe', 'windows-x86_64', 'zip'), ('', 'linux-x86_64', 'tar.gz')]:
            with self.subTest(target=target), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                apps = {name + suffix: name.encode() for name in ('ax-console', 'ax-devkit')}
                kit.stage(root, REVISION, apps)
                output = root / 'dev'
                kit.verify(output, REVISION, apps)
                receipt = json.loads((output / 'receipt.json').read_bytes())
                self.assertEqual(receipt['revision'], REVISION)
                self.assertEqual(receipt['target'], target)
                archive = output / f'ax-dev-{target}.{extension}'
                names = {archive.name}
                player = root / 'moved game'
                if suffix:
                    names.add('ax-console-windows-x86_64.zip')
                    self.assertEqual([p.name for p in player.rglob('*.exe')], ['ax-console.exe'])
                    self.assertEqual((player / 'ax-console.exe').read_bytes(), apps['ax-console.exe'])
                else:
                    self.assertFalse(player.exists())
                self.assertEqual(set(receipt['archives']), names)
                folder = root / 'kit'
                for name, data in apps.items():
                    path = folder / 'apps' / name
                    self.assertEqual(path.read_bytes(), data)
                    if not suffix and os.name != 'nt':
                        self.assertTrue(os.access(path, os.X_OK))
                for name in (tracked - notices) | {'START.md', 'docs/ax-game.d.luau', 'docs/texture-generation.md',
                                                  'docs/screen-shaders.md', 'docs/surface-shaders.md'}:
                    self.assertEqual((folder / name).read_bytes(), (kit.ROOT / name).read_bytes())
                for unpacked in [folder, player] if suffix else [folder]:
                    for name in notices:
                        self.assertEqual((unpacked / name).read_bytes(), (kit.ROOT / name).read_bytes())
                    text = (unpacked / 'docs/symphonia-SOURCES.txt').read_text(encoding='utf-8')
                    for name, checksum in sources.items():
                        self.assertIn(f'{checksum}  https://crates.io/api/v1/crates/{name}/0.6.1/download', text)
                    sums = (unpacked / 'SHA256SUMS').read_text().splitlines()
                    self.assertIn(REVISION, sums[0])
                    expected = {f'{stage.digest(p.read_bytes())}  {p.relative_to(unpacked).as_posix()}'
                                for p in unpacked.rglob('*') if p.is_file() and p.name != 'SHA256SUMS'}
                    self.assertCountEqual(sums[1:], expected)
                for revision, changed in [('b' * 40, apps), (REVISION, dict.fromkeys(apps, b'other'))]:
                    with self.assertRaisesRegex(ValueError, 'handoff'):
                        kit.verify(output, revision, changed)
                image = archive.read_bytes()
                archive.write_bytes(image[:-5])
                with self.assertRaisesRegex(ValueError, 'handoff'):
                    kit.verify(output, REVISION, apps)
                files = {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob('*') if p.is_file()}
                with self.assertRaises((EOFError, zipfile.BadZipFile)):
                    kit.extract(archive, files, root / 'truncated')
                archive.unlink()
                with self.assertRaisesRegex(ValueError, 'handoff'):
                    kit.verify(output, REVISION, apps)

    def test_archive_members(self):
        original = {'ax-console.exe': b'game', 'LICENSE-MIT': b'notice'}
        for bad in [{'ax-console.exe': b'game'}, {'LICENSE-MIT': b'notice'},
                    {**original, 'ax-console.exe': b'wrong'}, {**original, 'launch.cmd': b'extra'}]:
            with self.subTest(members=bad), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                path = root / 'test.zip'
                kit.write_archive(path, bad)
                with self.assertRaisesRegex(ValueError, 'archive member'):
                    kit.extract(path, original, root / 'install')

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / 'linux.tar.gz'
            with tarfile.open(path, 'w:gz') as archive:
                archive.addfile(tarfile.TarInfo('apps/ax-console'))  # No execute bits.
            with self.assertRaisesRegex(ValueError, 'wrong archive member'):
                kit.extract(path, {'apps/ax-console': b''}, root / 'install')
