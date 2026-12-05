"""hdfx_render_sbs: dup shots (frozen game frames) are left out of the side by side."""
import sys
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)

import hdfx_render_sbs as sbs  # noqa: E402


class TestLiveShots(unittest.TestCase):
    def bench(self):
        shots = [{"n": i, "file": "s%d.png" % i, "t": 3.5 + 0.1 * i, "dup": i >= 3} for i in range(6)]
        return {"shots": shots, "clock": [[0.0, 100.0], [10.0, 350.0]], "frames_at_spawn": 100}

    def test_dups_left_out(self):
        keep, n = sbs.live_shots(self.bench())
        self.assertEqual(n, 3)
        self.assertEqual([s["n"] for s in keep], [0, 1, 2])

    def test_ages_follow_live_shots(self):
        b = self.bench()
        b["shots"], _ = sbs.live_shots(b)
        a = sbs.ages(b)
        self.assertEqual(len(a), 3)
        self.assertTrue(all(x < y for x, y in zip(a, a[1:])))      # every age advances, none repeated

    def test_no_flag_keeps_all(self):
        b = {"shots": [{"t": 1.0}, {"t": 2.0}]}
        self.assertEqual(sbs.live_shots(b), (b["shots"], 0))


if __name__ == "__main__":
    unittest.main()
