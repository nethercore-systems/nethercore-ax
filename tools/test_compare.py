import csv
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from compare import compare, load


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

    def test_calibration_csv(self):
        header = "case,mib,samples,p50_ns,p95_ns\n"
        row = "hot-copy-v1,16,101,100,120"
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "copy.csv"
            path.write_text(header + row, encoding="utf-8")
            self.assertEqual(load(path), {("hot-copy-v1", 16, 101): (100, 120)})
            for report in (header + row.replace(",120", ',"120'), header + row + ",extra",
                           header + row.rsplit(",", 1)[0], header.replace("samples", "count") + row):
                with self.subTest(report=report), self.assertRaises((csv.Error, ValueError)):
                    path.write_text(report, encoding="utf-8")
                    load(path)
