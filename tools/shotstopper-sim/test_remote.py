"""python -m unittest (no Bluetooth needed)."""

import unittest

import remote as r

IDLE = dict(running=False, paddle_on=False, scale_ready=True, manual=False)


class RemoteTests(unittest.TestCase):
    def test_limits_are_refused_not_clamped(self):
        self.assertEqual(r.check(bytes([3, 2, 0, 0]), **IDLE), r.NONE)
        self.assertEqual(r.check(bytes([3, 16, 0, 0]), **IDLE), r.BAD_ARGS)
        self.assertEqual(r.check(bytes([5, 10, 31, 3]), **IDLE), r.BAD_ARGS)
        self.assertEqual(r.check(bytes([5, 10, 10, 11]), **IDLE), r.BAD_ARGS)
        self.assertEqual(r.check(bytes([3, 5, 0]), **IDLE), r.BAD_ARGS)  # not 4 bytes
        self.assertEqual(r.check(bytes([9, 0, 0, 0]), **IDLE), r.BAD_ARGS)

    def test_refusals_in_the_forks_order(self):
        self.assertEqual(r.check(bytes([1, 0, 0, 0]), **{**IDLE, "running": True, "paddle_on": True}), r.BUSY)
        self.assertEqual(r.check(bytes([3, 2, 0, 0]), **{**IDLE, "paddle_on": True}), r.PADDLE_ON)
        self.assertEqual(r.check(bytes([1, 0, 0, 0]), **{**IDLE, "scale_ready": False}), r.NO_SCALE)
        self.assertEqual(r.check(bytes([3, 2, 0, 0]), **{**IDLE, "scale_ready": False}), r.NONE)  # timed: no scale needed
        self.assertEqual(r.check(bytes([1, 0, 0, 0]), **{**IDLE, "manual": True}), r.MANUAL)
        self.assertEqual(r.check(bytes([4, 10, 10, 8]), **{**IDLE, "manual": True}), r.NONE)

    def test_backflush_ends_after_the_last_on_phase(self):
        self.assertEqual(r.phases(5, 10, 10, 2), [(0, r.ON, 1), (10_000, r.PAUSE, 1), (20_000, r.ON, 2), (30_000, r.IDLE, 0)])
        self.assertEqual(r.phases(3, 2, 0, 0), [(0, r.ON, 1), (2_000, r.IDLE, 0)])

    def test_run_state_layout(self):
        self.assertEqual(r.Run(r.SRC_HUB, 4, r.PAUSE, 3, 8, 0, 41).encode(), bytes([2, 4, 2, 3, 8, 0, 41]))


if __name__ == "__main__":
    unittest.main()
