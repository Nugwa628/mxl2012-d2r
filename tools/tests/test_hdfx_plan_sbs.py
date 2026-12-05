"""Lane r3-intersect2: the bench's unit facing record (hdfx_calib/benchrec.py) and plan_sbs's dead-unit placement."""
import json
import math
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)

from hdfx_calib import benchrec, plan_sbs  # noqa: E402
from hdkit.view import camera  # noqa: E402

ANSWER = "facing id=17 class=524 mode=1 dir=37 key=5 x=5793 y=4945 px=5785 py=4943"


class FacingRecord(unittest.TestCase):
    def test_parse(self):
        f = benchrec.unit_facing(["something else", ANSWER])
        self.assertEqual(f, {"mode": 1, "dir": 37, "key": 5, "at": [5793, 4945], "player": [5785, 4943]})

    def test_no_player_part(self):
        f = benchrec.unit_facing([ANSWER.split(" px=")[0]])
        self.assertEqual(f["at"], [5793, 4945])
        self.assertNotIn("player", f)

    def test_missing(self):
        self.assertIsNone(benchrec.unit_facing(["facing: no client monster with that id"]))
        self.assertIsNone(benchrec.unit_facing(None))

    def test_key_matches_the_games_table(self):
        # sprite_dir_logic.h KeyOf: ((dir & 63) + 4) >> 3 & 7; camera.key_dir64 is its inverse on the 8 key directions
        for d in range(64):
            k = (((d & 63) + 4) >> 3) & 7
            self.assertLessEqual(abs(((camera.key_dir64(k) - d + 32) % 64) - 32), 4)


class DeadUnitPlace(unittest.TestCase):
    player = [5785, 4943]

    def item(self, **unit):
        return {"name": "wall_a", "unit": dict({"id": 17, "at": [5792, 4944]}, **unit)}

    def test_client_spot_and_yaw_at_the_kill(self):
        fk = benchrec.unit_facing([ANSWER])
        fs = dict(fk, at=[5790, 4940], dir=0)
        p = plan_sbs.dead_unit_place(self.item(facing=fs, facing_at_kill=fk), self.player)
        self.assertEqual(p["at"], [8, 2])                  # the client's spot at the kill, not the server's [7, 1]
        self.assertAlmostEqual(p["yaw"], camera.facing_yaw(37))
        self.assertIn("at the kill", p["from"])
        self.assertIsNone(p["offset"])

    def test_spawn_facing_when_no_kill_record(self):
        fs = benchrec.unit_facing([ANSWER])
        p = plan_sbs.dead_unit_place(self.item(facing=fs), self.player)
        self.assertEqual(p["at"], [8, 2])
        self.assertIn("at the spawn", p["from"])

    def test_relative_to_the_clients_player(self):
        fs = dict(benchrec.unit_facing([ANSWER]), player=[5786, 4943])
        p = plan_sbs.dead_unit_place(self.item(facing=fs), self.player)
        self.assertEqual(p["at"], [7, 2])

    def test_server_spot_fallback(self):
        p = plan_sbs.dead_unit_place(self.item(), self.player)
        self.assertEqual(p["at"], [7, 1])
        self.assertIsNone(p["yaw"])
        self.assertIn("server", p["from"])
        self.assertIsNone(plan_sbs.dead_unit_place({"name": "x"}, self.player))

    def test_binding_offset_turns_with_the_unit(self):
        xf = np.eye(4)
        xf[:3, 3] = [2.0, 3.0, 0.0]                          # 2 units along the unit's +x, 3 up
        fs = dict(benchrec.unit_facing([ANSWER]), dir=16)    # a quarter turn clockwise from the screen's bottom
        p = plan_sbs.dead_unit_place(self.item(facing=fs), self.player, xf)
        v = camera.rot_y(camera.facing_yaw(16)) @ np.array([2.0, 3.0, 0.0])
        self.assertAlmostEqual(p["offset"][0], v[0] / 2.0, places=3)
        self.assertAlmostEqual(p["offset"][1], v[2] / 2.0, places=3)
        self.assertAlmostEqual(p["offset"][2], 3.0, places=3)
        self.assertAlmostEqual(math.hypot(p["offset"][0], p["offset"][1]), 1.0, places=3)   # 2 units = 1 sub-tile

    def test_root_binding_is_straight_up(self):
        xf = np.eye(4)
        xf[1, 3] = 3.0                                       # barricadetower_death: root, (0, 3, 0)
        p = plan_sbs.dead_unit_place(self.item(facing=benchrec.unit_facing([ANSWER])), self.player, xf)
        self.assertEqual(p["offset"], [0.0, 0.0, 3.0])


class BodyMaskTest(unittest.TestCase):
    def test_corpse_recolour_does_not_change_pool_measurement(self):
        twin = np.zeros((400, 160, 3), dtype=np.uint8)
        game = twin.copy()
        game[120:126, 60:70] = 40
        game[130:133, 78:85] = 30
        viewer = game.copy()
        viewer[120:126, 60:70] = 100
        mask = np.zeros(twin.shape[:2], dtype=np.uint8)
        mask[120:126, 60:70] = 255
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "corpse.png"
            Image.fromarray(mask).save(path)
            body = plan_sbs.load_body_mask(path, twin.shape[:2])
            with self.assertRaisesRegex(ValueError, "expected"):
                plan_sbs.load_body_mask(path, (160, 400))

        def measured(img, exclusion=None):
            return plan_sbs.stats(*plan_sbs.footprint(img, twin, 10, exclusion))

        self.assertNotEqual(measured(game), measured(viewer))
        self.assertEqual(measured(game, body), measured(viewer, body))
        self.assertEqual(measured(game, body)["added_sum"], 630.0)
        for img in (game, viewer):
            # 7x3 pool pixels left in the ellipse after removing the body from its denominator.
            self.assertEqual(plan_sbs.caster_light(img, twin, (80, 120), rx=23, ry=20, body_mask=body), 0.86)

    def test_game_reference_and_bounded_floor_use_the_body_mask(self):
        item = {"name": "viper", "dx": 0, "dy": 0, "fire": {"t_ask": 0, "frames": [100, 100]},
                "track": [[1, 125, []], [2, 150, []], [3, 175, []]]}
        shots = [{"item": 0, "t": t, "file": f"{t}.png"} for t in (1, 2, 3)]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / "bench.json").write_text(json.dumps({"items": [item], "shots": shots}))
            plate = np.zeros((300, 40, 3), dtype=np.uint8)
            background = plate + 30
            Image.fromarray(plate).save(path / "twin_0_0.png")
            Image.fromarray(background).save(path / "game.png")
            mask = plate[..., 0].copy()
            mask[70, 20] = 255
            Image.fromarray(mask).save(path / "mask.png")
            for t, effect in enumerate((12, 18, 60), 1):
                frame = background.copy()
                frame[70, 20] = 255
                frame[72, 22] += effect
                Image.fromarray(frame).save(path / f"{t}.png")
            viewer = path / "viewer"
            viewer.mkdir()
            render = plate.copy()
            render[72, 22] = 22
            render_path = viewer / "frame.png"
            Image.fromarray(render).save(render_path)
            (viewer / "metrics.json").write_text(json.dumps({"frames": [{"png": str(render_path)}]}))
            args = [tmp, "viper", "effect.particles", "--out", tmp, "--twin", "run", "--no-render", "--min-age", "3",
                    "--game-twin", str(path / "game.png"), "--body-mask", str(path / "mask.png"),
                    "--floor-age", "1", "--floor-end-age", "2"]
            with patch("builtins.print"):
                plan_sbs.main(args)
            result = json.loads((path / "metrics.json").read_text())
            self.assertEqual(result["summary"]["game_added_sum_floor"], 15)
            self.assertEqual(result["summary"]["game_floor_age_window"], [1, 2])
            self.assertEqual(result["shots"][0]["game"]["added_sum"], 45)
            self.assertEqual(result["shots"][0]["viewer"]["added_sum"], 22)


class AttributeBefore(unittest.TestCase):
    def test_forward_switch_and_use_operation_wall_time(self):
        # The operation precedes a capture stall. The classic frame clock advances 2 frames in 1 s.
        fire = {"ok": True, "cmd": "operate 45 2", "t_ask": 9.95, "t": 10.0, "frames": [100, 101],
                "reply": ["operate object id=45 class=276: result 1, object mode now 1"]}
        bench = {"items": [{"name": "shrine", "fire": fire, "track": [[11.0, 102, []]]}],
                 "shots": [{"item": 0, "t": 10.8, "file": "shot.png"}]}
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / "bench.json").write_text(json.dumps(bench))
            Image.new("RGB", (100, 100)).save(path / "twin_0_0.png")
            args = [tmp, "shrine", "effect.particles", "--out", tmp,
                    "--attr-before=ObjectState=0@3", "--", "--attr", "ObjectState=1"]
            with patch.object(plan_sbs.subprocess, "run", side_effect=RuntimeError("capture argv")) as run:
                with self.assertRaisesRegex(RuntimeError, "capture argv"):
                    plan_sbs.main(args)
            cmd = run.call_args.args[0]
            self.assertIn("--times=0.810", cmd)           # the reply frame: 9.95 + 1 / 25 s (r5-playerlight)
            self.assertEqual(cmd[cmd.index("--attr-before") + 1], "ObjectState=0@3")
            self.assertEqual(cmd[-2:], ["--attr", "ObjectState=1"])

    def test_switch_cannot_fall_after_successful_reply(self):
        fire = {"ok": True, "cmd": "operate 38 2", "t_ask": 11.096, "t_ok": 11.217,
                "frames": [793, 799], "reply": ["operate object id=38 class=276: result 1, object mode now 1"]}
        clk = np.array([[11.096, 793], [11.433, 801]])
        self.assertEqual(plan_sbs.object_switch_time({"fire": fire}, clk), 11.217)

    def test_an_unsuccessful_operation_has_no_switch_time(self):
        fire = {"ok": True, "cmd": "operate 45 2", "t": 10.0,
                "reply": ["operate object id=45 class=276: result 0, object mode now 2", "operate OK"]}
        self.assertIsNone(plan_sbs.object_switch_time({"fire": fire}))


if __name__ == "__main__":
    unittest.main()
