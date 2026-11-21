"""python -m unittest (no Bluetooth needed)."""

from pathlib import Path
import unittest

import scenarios


class ScenarioTests(unittest.TestCase):
    def setUp(self):
        self.s = scenarios.load(Path(__file__).with_name("scenarios.txt"))

    def test_names(self):
        self.assertEqual(sorted(self.s), ["dropout", "flush", "manual", "normal"])

    def test_status_sequences_match_the_fork(self):
        seq = lambda n: [v for _, c, v in self.s[n].updates if c == "status"]
        self.assertEqual(seq("normal"), [1, 2, 3, 4])
        self.assertEqual(seq("flush"), [1, 3, 4])
        self.assertEqual(seq("manual"), [1, 3, 4])  # no latch
        self.assertIn((31000, "manual", 0), self.s["manual"].updates)

    def test_encoding_is_little_endian(self):
        self.assertEqual(scenarios.encode("time", 286), b"\x1e\x01")
        self.assertEqual(scenarios.encode("yield", 0xFFFF), b"\xff\xff")
        self.assertEqual(scenarios.encode("status", 2), b"\x02")

    def test_dropout_reports_no_yield(self):
        self.assertIn((13000, "yield", 0xFFFF), self.s["dropout"].updates)


if __name__ == "__main__":
    unittest.main()
