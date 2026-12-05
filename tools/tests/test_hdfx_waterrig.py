"""Tests for the capture water comparison and scene rig selection."""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import numpy as np
from PIL import Image

from hdfx_calib import plan_sbs, water_compare
import projtemp  # noqa: F401  (temp files stay inside the project, tools/projtemp.py)
from hdkit.fx import lighting
from hdkit.view import fxcli
from test_hdfx_lighting import FakeFS, vis_doc


class WaterComparison(unittest.TestCase):
    def test_water_over_the_pre_draw_colour_once(self):
        red = 15 << 6
        green = red << 11
        blue = (15 << 5) << 22
        scene = np.array([[red, green, blue]], np.uint32)
        target = np.array([[blue, red, blue]], np.uint32)
        water = np.array([[[0.0, 0.0, 0.5, 0.5], [0, 0, 0, 0], [1, 0, 0, 1]]])

        game, viewer, mask = water_compare.compare(scene, target, scene, water, 0.5)

        np.testing.assert_array_equal(game, [[[0, 0, 1], [1, 0, 0], [0, 0, 1]]])
        np.testing.assert_allclose(viewer, [[[0.5, 0, 0.25], [0, 1, 0], [0.5, 0, 0]]])
        np.testing.assert_array_equal(mask, [[True, False, False]])


class SceneEvent(unittest.TestCase):
    def test_den_event_reads_vis_and_keeps_the_cave_cube(self):
        quat = {"x": -0.212607518, "y": 0.768177748, "z": -0.318189651, "w": -0.51328}
        base = "data/hd/env/vis/act1_caves_day.json"
        den = "data/hd/env/vis/denofevil_vis.json"
        cube = "data/hd/env/ibl/act1_caves_CUBEMAP.ibls"
        fs = FakeFS({
            "data/hd/env/biome/act1_caves.json": {
                "visualDataFilenames": [{"visualDataFilename": base}], "iblSettings": {"cubemapFilename": cube}},
            "data/hd/env/weather/vis_event_map.json": {"DenOfEvil": {"definition": den}},
            base: vis_doc((1, 1, 1), 0, quat, ibl_i=2.0),
            den: vis_doc((1, 0, 0), 4, quat, ibl_i=1.0),
        })
        scene = lighting.resolve_rig("scene:act1_caves;tod=1.54;clut=lut", fs).lighting
        event = lighting.resolve_rig("scene:act1_caves;tod=1.54;clut=lut;event=DenOfEvil", fs).lighting
        self.assertEqual((scene.ibl, event.ibl), (2.0, 1.0))
        self.assertEqual(event.sources["event"], "DenOfEvil")
        self.assertEqual(event.dirs(lighting.TERRAIN_MASK)[0]["color"], [4, 0, 0])
        np.testing.assert_array_equal(event.sh, scene.sh)


class PlanRig(unittest.TestCase):
    def test_plan_rig_and_explicit_game_override(self):
        class ViewerCalled(Exception):
            pass

        def check_run(cmd, **kwargs):
            self.assertEqual(fxcli.build_parser().parse_args(cmd[4:]).rig, expected)
            raise ViewerCalled

        scene = "scene:act1_caves;event=DenOfEvil"
        with tempfile.TemporaryDirectory() as td:
            p = Path(td)
            Image.new("RGB", (16, 9)).save(p / "twin_0_0.png")
            bench = {"items": [{"name": "shrine"}], "shots": [], "plan": [{"rig": scene}]}
            argv = [td, "shrine", "water.particles", "--out", td]
            with patch.object(plan_sbs, "launch_frame", return_value=(0, "")), \
                 patch.object(plan_sbs, "ages", return_value=[]), \
                 patch.object(plan_sbs.subprocess, "run", side_effect=check_run):
                for expected, opts in ((scene, []), ("game", ["--rig", "game"]),
                                       ("game", ["--", "--rig", "game"])):
                    (p / "bench.json").write_text(json.dumps(bench))
                    with self.subTest(opts=opts), self.assertRaises(ViewerCalled):
                        plan_sbs.main(argv + opts)
                bench.pop("plan")
                (p / "bench.json").write_text(json.dumps(bench))
                expected = "game"
                with self.assertRaises(ViewerCalled):
                    plan_sbs.main(argv)
