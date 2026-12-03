import unittest
from io import BytesIO

from tick_trace import compare


class TickTrace(unittest.TestCase):
    def test_first_difference(self):
        header = b"inputs 020003\n"
        first, second, last = b"0 02\n", b"1 02\n", b"2 05\n"
        trace = header + first + second + last
        compare(BytesIO(trace), BytesIO(trace))
        for candidate, error in [
            (trace.replace(b"020003", b"020004"), "input identity"),
            (header + first + last, "tick 1"),
            (header + first + second, "tick 2"),
            (header + second + first + last, "tick 0"),
            (header + first + b"1 03\n" + last, "tick 1"),
        ]:
            with self.subTest(candidate=candidate):
                for left, right in [(trace, candidate), (candidate, trace)]:
                    with self.assertRaisesRegex(ValueError, error):
                        compare(BytesIO(left), BytesIO(right))

        # Two identically broken traces must not pass.
        for broken, error in [
            (b"", "input identity"),
            (header + first + second, "tick 2"),
            (header + second + first + last, "tick 0"),
            (header + first + b"1 zz\n" + last, "tick 1"),
            (trace + last, "tick 3"),
        ]:
            with self.subTest(broken=broken), self.assertRaisesRegex(ValueError, error):
                compare(BytesIO(broken), BytesIO(broken))
