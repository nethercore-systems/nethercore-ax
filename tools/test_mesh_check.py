import ast
from pathlib import Path
import subprocess
import sys
import unittest

from pickup_support import BOTH, digest, pickup_trace


class PickupReceipts(unittest.TestCase):
    def test_checks_import_independently(self):
        tools = Path(__file__).resolve().parent
        checks = {p.stem for p in tools.glob('*_check.py') if not p.name.startswith('test_')}
        checks.add('test_gltf_material')
        runners = checks | {p.stem for p in tools.glob('test_*.py')}
        for check in sorted(checks | {p.stem for p in tools.glob('*_support.py')}):
            with self.subTest(check=check):
                script = f'import sys, {check}; print(*sys.modules)'
                modules = subprocess.check_output([sys.executable, '-B', '-c', script], cwd=tools, text=True)
                self.assertFalse((runners - {check}).intersection(modules.split()))
                # Startup misses imports deferred until a scenario runs.
                tree = ast.parse((tools / f'{check}.py').read_bytes())
                for node in ast.walk(tree):
                    if isinstance(node, ast.ImportFrom):
                        self.assertNotIn(node.module, runners)
                    elif isinstance(node, ast.Import):
                        for alias in node.names:
                            self.assertNotIn(alias.name, runners)

    def test_cpu_modes_are_not_interchangeable(self):
        identity = dict(player_sha256='console', rom_sha256='rom', inputs_sha256=digest(BOTH),
                        context_sha256='context', rules_sha256='rules', mesh={},
                        required=['cpu_game'], effective=['cpu_game'])
        run = dict(exit=0, partial=False, last_confirmed=1, forward=2, identity=identity,
                   result=dict(tick=1, outcome=dict(values={'1': 1, '2': 0})))
        caps = ['cpu_game', 'draw_rects']
        first, second = dict(slot=1, rects=[]), dict(slot=2, rects=[])
        draw = dict(run, identity=dict(identity, required=caps, effective=caps), views=[first, second])

        def trace(report, mode):
            return pickup_trace(report, 'console', 'rom', mode=mode)

        self.assertEqual(trace(run, 'run'), trace(draw, 'draw'))
        for views in ([first, first], [second, first], [None, None], [dict(first, slot=True), second],
                      [first, dict(second, slot=2.0)], [first, {'slot': 2}], [dict(first, rects={}), second]):
            with self.subTest(views=views), self.assertRaises(AssertionError):
                trace(dict(draw, views=views), 'draw')
        for mode, report in [('draw', run), ('run', draw), ('draw', dict(run, identity=draw['identity'])),
                             ('run', dict(run, views=draw['views'])),
                             ('draw', dict(draw, identity=dict(identity, required=caps))),
                             ('draw', dict(draw, identity=dict(identity, effective=caps)))]:
            with self.subTest(mode=mode, report=report), self.assertRaises(AssertionError):
                trace(report, mode)
