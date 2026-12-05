"""The shipped Witch effect routes retain the existing classic data in both banks."""
import json
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import build
import witch_effects as witch
from txt_migrate import read_tsv, write_tsv


class WitchEffects(unittest.TestCase):
    def test_private_rows_preserve_classic_cells_and_fade(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            excel = data / "global/excel"
            banks = (excel, excel / "base")
            overlays = [["slayercloud", "359", "SlayerCloud"], ["flyingredparticles", "518", "expansion\\tiger_Strike_B"]]
            states = [["meslayer", "232", "slayercloud", "80", "255"]]
            props = [[name] + (["fade", "", "state", "232"] + [""] * 8) * 3 for name in witch.CLOUD_MONSTERS]
            other = ["slayer"] + (["fade", "", "state", "232"] + [""] * 8) * 3
            skills = [["Witch Deadly Pounce", "73", "flyingredparticles"], ["Vengalific", "845", ""]]
            props_header = ["Id", *[f"{part}{suffix}" for suffix in ("", " (N)", " (H)")
                                    for i in range(1, 7) for part in (f"prop{i}", f"par{i}")]]
            for bank in banks:
                write_tsv(bank / "overlay.txt", ["overlay", "*ID", "Filename"], overlays)
                write_tsv(bank / "states.txt", ["state", "*ID", "overlay1", "colorpri", "light-r"], states)
                write_tsv(bank / "monprop.txt", props_header, [*props, other])
                write_tsv(bank / "skills.txt", ["skill", "*Id", "castoverlay"], skills)

            witch.rows(data)
            witch.rows(data)
            for bank in banks:
                self.assertEqual(read_tsv(bank / "overlay.txt")[1],
                                 [*overlays, [witch.CLOUD, "519", "SlayerCloud"],
                                  [witch.WINDUP, "520", "expansion\\tiger_Strike_B"]])
                self.assertEqual(read_tsv(bank / "states.txt")[1],
                                 [*states, [witch.STATE, "312", witch.CLOUD, "80", "255"]])
                self.assertEqual(read_tsv(bank / "monprop.txt")[1],
                                 [[name] + (["fade", "", "state", "312"] + [""] * 8) * 3 for name in witch.CLOUD_MONSTERS] + [other])
                self.assertEqual(read_tsv(bank / "skills.txt")[1], [[skills[0][0], "73", witch.WINDUP], skills[1]])

    def test_only_nova_mapping_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            missiles = data / "hd/missiles"
            missiles.mkdir(parents=True)
            nova = "mxl_fx_witchpouncenova"
            (missiles / f"{nova}.json").write_text("{}")
            index = missiles / "missiles.json"
            mappings = {"witchpouncecenter": "null", "witchpouncenova": "fireball_free", "other": "other"}
            index.write_text(json.dumps(mappings))
            witch.build(data)
            self.assertEqual(json.loads(index.read_text()), {**mappings, "witchpouncenova": nova})

    def test_full_build_routes_rows_then_ships_art_and_lookups(self):
        for charm_inventory in ("charminv", "invtabs"):
            steps = [step[:2] for step in build.steps_for(charm_inventory)]
            self.assertLess(steps.index(["witch_effects.py", "rows"]), next(
                i for i, step in enumerate(steps) if step[0] == "effects_hd.py"))
            self.assertLess(steps.index(["m3d_ship.py", "build"]), steps.index(["witch_effects.py", "build"]))
            self.assertLess(steps.index(["witch_effects.py", "build"]), steps.index(["validate.py"]))
