"""Discriminators for the Linux check. No display, Vulkan loader or Rust build."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

import linux_support as linux


class LinuxCheck(unittest.TestCase):
    def test_named_results(self):
        a, b = linux.HOOK, linux.GAME
        lines = [f'test {b} ... ok', f'test {a} ... ok', '',
                 f'---- {a} stdout ----', 'recovered', '',
                 f'---- {b} stdout ----', 'resized', '',
                 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;']
        good = '\r\n'.join(lines)
        def check(text, status=0):
            run = subprocess.CompletedProcess(['cargo'], status, text, stderr='driver warning')
            return linux.observations(run, (a, b))

        self.assertEqual(check(good), {a: ['recovered'], b: ['resized']})
        for text in ('test result: ok. 0 passed; 0 failed; 0 ignored;',
                     good.replace(a, 'renamed'), good.replace('recovered', ''),
                     good.replace(' ... ok', ' ... FAILED', 1), good.split('test result:')[0]):
            with self.subTest(text=text), self.assertRaises(AssertionError):
                check(text)
        with self.assertRaises(subprocess.CalledProcessError):
            check(good, 101)

    def test_single_driver(self):
        with tempfile.TemporaryDirectory() as d, patch.dict(os.environ, {}, clear=True):
            manifest = str(Path(d).resolve()/'lvp.json')
            Path(manifest).write_text('{}')
            for value in ('', manifest + '.absent', manifest + os.pathsep + manifest):
                with self.assertRaisesRegex(RuntimeError, 'Lavapipe'):
                    linux.select_driver(value)
            linux.select_driver(manifest)
            for name in ('VK_DRIVER_FILES', 'VK_ICD_FILENAMES'):
                self.assertEqual(os.environ[name], manifest)
                with patch.dict(os.environ, {name: manifest + '.other'}), self.assertRaises(RuntimeError):
                    linux.select_driver(manifest)

    def test_loadable_wrong_adapter(self):
        g = dict(backend='Vulkan', device_type='Cpu', adapter='llvmpipe (LLVM)', driver='llvmpipe',
                 driver_info='Mesa 21.2.6')
        linux.check_adapter(g)
        for field, value in [('backend', 'Dx12'), ('device_type', 'DiscreteGpu'), ('adapter', 'Other'),
                             ('driver', 'other'), ('driver_info', '')]:
            with self.subTest(field=field), self.assertRaisesRegex(RuntimeError, 'Lavapipe'):
                linux.check_adapter({**g, field: value})

    def test_host(self):
        def host(node=None, properties='', accessible=True):
            def paths(root, pattern):
                return [Path('/dev')/node] if node and Path(node).match(pattern) else []
            with (patch.object(os, 'getuid', create=True, return_value=1),
                  patch.object(Path, 'glob', paths), patch.object(Path, 'is_char_device', return_value=True),
                  patch.object(os, 'access', return_value=accessible),
                  patch.object(subprocess, 'check_output', return_value=properties)):
                linux.check_host()

        with patch.dict(os.environ, {}, clear=True):
            host()
            host('input/js0', accessible=False)
            host('input/event1', 'ID_INPUT_KEYBOARD=1')
            for node in ('dri/renderD128', 'snd/pcmC0D0p', 'dxg', 'input/js0', 'input/event0'):
                with self.subTest(node=node), self.assertRaises(RuntimeError):
                    host(node)
            with self.assertRaises(RuntimeError):
                host('input/event1', 'ID_INPUT_KEYBOARD=1\nID_INPUT_JOYSTICK=1')
            for key in ('DISPLAY', 'WAYLAND_DISPLAY'):
                with patch.dict(os.environ, {key: 'active'}), self.assertRaises(RuntimeError):
                    host()

    def test_offline_sink_required(self):
        with (tempfile.TemporaryDirectory() as d, patch.object(linux.sys, 'platform', 'linux'),
              patch.dict(os.environ, {}, clear=True), patch('builtins.print')):
            root = Path(d)
            (root/'offline.json').write_text('{"bank": {}, "encore": {}}')
            capture = Mock()
            with patch.object(linux, 'check_host') as host, self.assertRaises(AssertionError):
                linux.check(root, capture)
            host.assert_not_called()
            capture.assert_not_called()
            self.assertEqual(json.loads((root/'report.json').read_bytes())['failure']['case'], 'offline sound')

    def test_only_failing_tick(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            stage = root/'play'/'corrected'
            stage.mkdir(parents=True)
            items = []
            for tick in (1, 2):
                png = f'{tick}.png'
                (stage/png).write_bytes(b'rgba')
                items.append(dict(path=png, role='frame', tick=tick))
            (stage/'report.json').write_text(json.dumps(dict(artifacts=items, failed_tick=2)))
            (root/'expected-2.rgba').write_bytes(b'rgba')
            (root/'corrected-delta-2.rgba').write_bytes(b'delta')
            linux.keep_failure(root, {'case': 'corrected'}, root/'failure')
            self.assertEqual({p.name for p in (root/'failure').iterdir()},
                             {'report.json', '2.png', 'expected-2.rgba', 'corrected-delta-2.rgba'})
