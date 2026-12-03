import unittest

from compare import compare


class Comparison(unittest.TestCase):
    def test_deltas_and_incompatible_runs(self):
        k = ("hot-copy-v1", 2, 101)
        base = {("hot-copy-v1", size, 101): (100, 200) for size in (1, 2, 4, 8, 16)}
        self.assertIn((*k, 25, -25), list(compare(base, {**base, k: (125, 150)})))
        with self.assertRaises(ValueError):
            list(compare(base, {("changed", 2, 101): (100, 200)}))
        del base[k]
        with self.assertRaises(ValueError):
            list(compare(base, base))
