"""mxl2012_prep: missiles.txt names with capitals are lower-cased with every reference (lane hdfx-leftovers).

D2R's HD client never finds a missile row whose name has a capital in data/hd/missiles/missiles.json, so such a row
draws nothing in HD (Mon Super DC's ghost, Ghost Arrow's goldchainA, bug #571).
"""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import mxl2012_prep as prep  # noqa: E402


class MissileCase(unittest.TestCase):
    def test_names_and_references_lower_cased(self):
        with tempfile.TemporaryDirectory() as d:
            named = Path(d)
            prep.write(named / "missiles.txt", ["Missile", "*ID", "SubMissile1", "CltHitSubMissile1"],
                       [["Mon Super DC in air", "1", "", "Mon Super DC control"],
                        ["Mon Super DC control", "2", "Mon Super DC delay", ""],
                        ["Mon Super DC delay", "3", "", ""],
                        ["firebolt", "4", "", ""],
                        ["FireBolt", "5", "", ""]])          # its lower-case form is taken: left as it is
            prep.write(named / "skills.txt", ["skill", "srvmissilea", "cltmissilea"],
                       [["Mon Super DC", "Mon Super DC in air", "Mon Super DC in air"]])
            low = prep.mixed_case_missiles(named)
            self.assertEqual(low, {"Mon Super DC in air": "mon super dc in air", "Mon Super DC control": "mon super dc control",
                                   "Mon Super DC delay": "mon super dc delay"})
            prep.apply_renames(named, {"missiles": low})
            _h, m = prep.normalise((named / "missiles.txt").read_text("utf-8"))
            self.assertEqual([r[0] for r in m], ["mon super dc in air", "mon super dc control", "mon super dc delay", "firebolt",
                                                 "FireBolt"])
            self.assertEqual(m[0][3], "mon super dc control")
            self.assertEqual(m[1][2], "mon super dc delay")
            _h, s = prep.normalise((named / "skills.txt").read_text("utf-8"))
            self.assertEqual(s[0], ["Mon Super DC", "mon super dc in air", "mon super dc in air"])   # the skill's own name stays


if __name__ == "__main__":
    unittest.main()
