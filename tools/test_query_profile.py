import unittest

from query_profile import inspect


class QueryProfileTests(unittest.TestCase):
    def test_compiler_overrides_are_not_tree_features(self):
        args = ["-C", "opt-level=3", "--cfg", 'feature="enhanced-determinism"']
        features = ["enhanced-determinism"]
        for name in ("parry2d", "parry3d"):
            argv = inspect(name, args + [r"C:\private\bin\rustc.exe", "dep=/private/libdep.rlib"], features)
            self.assertEqual(argv[-2:], ["<path>/rustc.exe", "dep=<path>/libdep.rlib"])
            for extra in (["-C", "target-cpu=native"], ["-Ctarget-feature=+fma"],
                          ["--codegen=target-feature=+avx"], ["--cfg", 'feature="simd8"'],
                          ["--target", "other"], ["@response"]):
                with self.subTest(crate=name, flags=extra), self.assertRaises(ValueError):
                    inspect(name, args + extra, features)
            with self.assertRaises(ValueError):
                inspect(name, args[:2], features)
