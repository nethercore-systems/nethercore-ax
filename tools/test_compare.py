import unittest

from compare import compare


class Comparison(unittest.TestCase):
    def test_deltas_and_incompatible_runs(self):
        k = ("hot-copy-v1", 2, 101)
        base = {k: (100, 200)}
        self.assertEqual(list(compare(base, {k: (125, 150)})), [(*k, 25, -25)])
        with self.assertRaises(ValueError):
            list(compare(base, {("changed", 2, 101): (100, 200)}))
