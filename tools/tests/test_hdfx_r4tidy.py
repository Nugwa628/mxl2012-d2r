"""Regression tests for map object alignment, added-light calibration and model ORM alpha."""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)

from hdfx_calib import plan_sbs  # noqa: E402
from hdkit.view import camera  # noqa: E402


class PlanSbs(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        viewer = self.root / "viewer"
        viewer.mkdir()
        self.size = (640, 360)
        twin = Image.new("RGB", self.size)
        twin.save(self.root / "twin_0_0.png")
        shots = []
        for t, value in enumerate((100, 30, 80, 20)):
            img = twin.copy()
            img.putpixel((320, 100), (value,) * 3)
            name = f"{t}.png"
            img.save(self.root / name)
            shots.append({"item": 0, "t": t, "file": name})
        item = {"name": "shrine", "dx": -3, "dy": 1, "near": {"at": [97, 201], "player": [100, 200]},
                "fire": {"t_ask": 0, "frames": [25]}, "track": [[3, 100, []]]}
        (self.root / "bench.json").write_text(json.dumps({"player": [110, 210], "shots": shots, "items": [item]}))
        (viewer / "metrics.json").write_text(json.dumps({"frames": [{"png": str(self.root / "0.png")}] * 4}))

    def run_plan(self, *args, no_render=True):
        cmd = [str(self.root), "shrine", "x.particles", "--out", str(self.root), *args]
        if no_render:
            cmd.append("--no-render")
        with contextlib.redirect_stdout(io.StringIO()), patch.object(plan_sbs.subprocess, "run") as render:
            plan_sbs.main(cmd)
        return json.loads((self.root / "metrics.json").read_text()), render

    def test_at_near_uses_object_corner_for_render_origin(self):
        data, render = self.run_plan("--at", "near", no_render=False)
        expected = camera.unit_pixel(-3.5, 0.5, self.size[1])
        self.assertEqual(data["summary"]["feet_px"], list(expected))
        command = render.call_args.args[0]
        self.assertEqual(command[command.index("--origin") + 1], "%g,%g" % expected)
        data, _ = self.run_plan("--at=-3,1")
        self.assertEqual(data["summary"]["feet_px"], list(camera.unit_pixel(-3, 1, self.size[1])))

    def test_added_sum_subtracts_median_late_game_floor(self):
        data, _ = self.run_plan("--floor-age", "1", "--max-age", "1")
        # The median of all late game frames (30, 80, 20) is 30, even though only the first is in the output.
        self.assertEqual(data["summary"]["game_added_sum_floor"], 30)
        self.assertEqual([s["game"]["added_sum"] for s in data["shots"]], [70, 0])
        self.assertEqual([s["viewer"]["added_sum"] for s in data["shots"]], [100, 100])
        self.assertEqual(data["summary"]["game"]["added_sum_mean"], 35)
        data, _ = self.run_plan("--floor-age", "1")
        self.assertEqual(data["shots"][-1]["game"]["added_sum"], 0)


@unittest.skipUnless(os.environ.get("HDFX_GPU_TESTS") == "1", "GPU tests: set HDFX_GPU_TESTS=1 (gate first)")
class ModelOrmAlpha(unittest.TestCase):
    def test_preview_uses_orm_alpha_for_emissive_only(self):
        from hdkit.view import gpu, gr2, scene

        cam = camera.OrthoCamera(k=10.0)
        right, up, normal = cam.basis()
        positions = np.array([-right - up, right - up, right + up, -right + up]) * 3
        mesh = gr2.Mesh("quad", positions, np.tile(normal, (4, 1)), np.tile(np.append(right, 1), (4, 1)),
                        np.array([[0, 0], [1, 0], [1, 1], [0, 1.0]]), np.array([[0, 1, 2], [0, 2, 3]]), {}, [])
        renderer = gpu.Renderer(msaa=4)
        light = gpu.Light(floor_clip=0.0, key_dir=tuple(normal))

        def draw(alpha, emissive):
            rgba = np.full((4, 4, 4), (255, 128, 0, alpha), np.uint8)
            textures = {"ORMTexture": scene.Texture("orm", 0, [rgba], False)}
            mesh.params = {"emissive": emissive}
            unit = scene.Unit("quad", [scene.Part("quad", "quad.model", [mesh], None, textures)])
            lin = renderer.render(renderer.prepare(unit, cam=cam), cam, (64, 64), (32, 32), light=light,
                                  glow=False, linear=True)
            self.assertGreater(lin[32, 32, 3], 0.99)
            return lin[32, 32, :3]

        plain = draw(0, 0)
        np.testing.assert_allclose(plain, draw(255, 0), atol=0.001)
        np.testing.assert_allclose(plain, draw(255, 2), atol=0.001)
        self.assertTrue(np.all(draw(0, 2) > plain + 0.5))
