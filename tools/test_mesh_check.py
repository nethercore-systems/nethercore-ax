import unittest

from mesh_check import BOTH, digest, pickup_trace


class PickupReceipts(unittest.TestCase):
    def test_cpu_modes_are_not_interchangeable(self):
        identity = dict(player_sha256='player', rom_sha256='rom', inputs_sha256=digest(BOTH),
                        context_sha256='context', rules_sha256='rules', mesh={},
                        required=['cpu_game'], effective=['cpu_game'])
        run = dict(exit=0, partial=False, last_confirmed=1, forward=2, identity=identity,
                   result=dict(tick=1, outcome=dict(values={'1': 1, '2': 0})))
        caps = ['cpu_game', 'draw_rects']
        draw = dict(run, identity=dict(identity, required=caps, effective=caps), views=[{'slot': 1}, {'slot': 2}])

        def trace(report, mode):
            return pickup_trace(report, 'player', 'rom', mode=mode)

        self.assertEqual(trace(run, 'run'), trace(draw, 'draw'))
        for mode, report in [('draw', run), ('run', draw), ('draw', dict(run, identity=draw['identity'])),
                             ('run', dict(run, views=draw['views'])),
                             ('draw', dict(draw, identity=dict(identity, required=caps))),
                             ('draw', dict(draw, identity=dict(identity, effective=caps)))]:
            with self.subTest(mode=mode, report=report), self.assertRaises(AssertionError):
                trace(report, mode)
