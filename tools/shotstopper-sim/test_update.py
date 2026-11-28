"""python -m unittest (no Bluetooth needed)."""

import unittest

import update as u


class UpdateTests(unittest.TestCase):
    def test_status_layout(self):
        s = u.Status(running=3_003_004, staged=3_003_005, blocked=0x0102, state=u.STAGED, progress=100, flags=3,
                     free_heap=0x11223344, min_free_heap=5)
        self.assertEqual(s.encode()[:16], (3_003_004).to_bytes(4, "little") + (3_003_005).to_bytes(4, "little")
                         + bytes([2, 1, 0, 0, 3, 100, 3, 0]))
        self.assertEqual(s.encode()[16:], bytes([0x44, 0x33, 0x22, 0x11, 5, 0, 0, 0]))
        self.assertEqual(len(u.Status().encode()), 24)

    def test_a_staged_check_downloads_first(self):
        steps = u.check_steps(u.STAGED, 12)
        self.assertEqual(steps[0][1]["state"], u.CHECKING)
        self.assertIn({"state": u.DOWNLOADING, "progress": 0}, [c for _, c in steps])
        self.assertEqual(steps[-1][1], {"state": u.STAGED, "staged": 13})
        times = [t for t, _ in steps]
        self.assertEqual(times, sorted(times))

    def test_other_outcomes(self):
        self.assertEqual(u.check_steps(u.WIFI_FAILED, 1)[-1][1], {"state": u.WIFI_FAILED})
        self.assertEqual(u.check_steps(u.NO_WIFI, 1), [(0, {"state": u.NO_WIFI})])
        self.assertNotIn("checking", u.OUTCOMES)
        self.assertEqual(u.OUTCOMES["current"], u.CURRENT)

    def test_runs_abort_only_a_check_in_progress(self):
        self.assertTrue(u.can_abort(u.CHECKING) and u.can_abort(u.DOWNLOADING))
        self.assertFalse(u.can_abort(u.STAGED) or u.can_abort(u.CURRENT))


if __name__ == "__main__":
    unittest.main()
