"""Exercise the same inventory gates used after native release qualification."""
import shutil
from pathlib import Path
import tempfile
import unittest

import console_check as stage


class Distribution(unittest.TestCase):
    def test_workspace(self):
        metadata = stage.metadata()
        stage.check_bins(metadata)
        package = next(p for p in metadata['packages'] if p['name'] == 'ax-bench')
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
            install = root / 'install'
            expected = stage.stage_pair(source, install)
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
