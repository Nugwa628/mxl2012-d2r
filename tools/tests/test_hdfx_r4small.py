"""hdfx round 4, lane small: free CASC slot pick (8), runs-folder detection for tree copies (9), the bench clearing
round unkillable classes (10)."""
import importlib.util
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import hdkit_site  # noqa: E402
import localconfig  # noqa: E402

BUILD_INFO = "Branch!STRING:0|Version!STRING:0\nus|1.6.%s\n"


class FreeCascSlot(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.dirs = {}
        for n, build in ((5, "95032"), (6, "95032"), (7, "95032"), (2, "93847")):
            d = self.tmp / ("s%d" % n)
            d.mkdir()
            (d / ".build.info").write_text(BUILD_INFO % build)
            (d / "D2RLoader.exe").write_text("")
            self.dirs[n] = str(d)
        import game_slots
        self.busy = set()
        for p in (mock.patch.object(game_slots, "slot_dir", lambda n: self.dirs[n]),
                  mock.patch.object(game_slots, "present", lambda n: n in self.dirs),
                  mock.patch.object(hdkit_site, "game_dir_free", lambda g: g not in self.busy)):
            p.start()
            self.addCleanup(p.stop)

    def pick(self):
        return hdkit_site.pick_free_slot_dir(5, slots=(2, 5, 6, 7))

    def test_default_slot_while_free(self):
        self.assertEqual(self.pick(), self.dirs[5])

    def test_busy_default_takes_a_free_slot_of_the_same_build(self):
        self.busy = {self.dirs[5], self.dirs[6]}
        self.assertEqual(self.pick(), self.dirs[7])   # slot 2 is free but another build

    def test_nothing_free_keeps_the_default(self):
        self.busy = {self.dirs[n] for n in (5, 6, 7)}
        self.assertEqual(self.pick(), self.dirs[5])

    def test_casc_game_dir_env_wins_and_default_picks(self):
        self.busy = {self.dirs[5]}
        env = {k: v for k, v in os.environ.items() if k not in ("HDKIT_CASC_GAME", "MXL_SLOT", "MXL_D2R_GAME")}
        with mock.patch.dict(os.environ, env, clear=True), \
                mock.patch("game_slots.LINUX_SLOTS", (2, 5, 6, 7)):
            self.assertEqual(hdkit_site.casc_game_dir(), self.dirs[6])
            os.environ["HDKIT_CASC_GAME"] = "/x"
            self.assertEqual(hdkit_site.casc_game_dir(), "/x")


class RunsDirOfACopy(unittest.TestCase):
    def test_copy_deep_under_the_runs_folders_parent(self):
        r = Path(tempfile.mkdtemp())
        (r / "mxl2012-runs").mkdir()
        copy = r / "build" / "hdfx-r3-integrate" / "nocull"      # a copy of the tree: tools/ is copy/tools
        self.assertEqual(localconfig.default_runs_dir(copy), r / "mxl2012-runs")
        self.assertEqual(localconfig.default_runs_dir(r / "wt" / "lane"), r / "mxl2012-runs")


class BenchClear(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with mock.patch.dict(os.environ, {"MXL_SLOT": "5"}):
            spec = importlib.util.spec_from_file_location("hdfx_gamecheck_r4", TOOLS / "hdfx_calib" / "gamecheck.py")
            cls.m = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(cls.m)

    def test_unkillable_class_is_skipped_and_the_rest_die(self):
        mons = [{"id": 18, "class": 179, "dist": 1}, {"id": 20, "class": 5, "dist": 3}, {"id": 21, "class": 6, "dist": 2},
                {"id": 22, "class": 7, "dist": 4}, {"id": 30, "class": 271, "dist": 1}]
        calls = []

        def H(cmd):
            calls.append(cmd)
            uid = int(cmd.split()[1])
            if uid == 22:
                return False, ["kill FAIL"]
            mons[:] = [m for m in mons if m["id"] != uid]
            return True, []
        gc = self.m.gc
        with mock.patch.object(gc, "unkillable_classes", lambda: {179}), \
                mock.patch.object(gc, "hstate", lambda: {"mons": list(mons)}), mock.patch.object(gc, "H", H):
            out = self.m.clear_area()
        self.assertEqual(calls, ["kill 21", "kill 20", "kill 22"])   # nearest first, never 179 or the hireling
        self.assertEqual(out, {"killed": [21, 20], "failed": [22], "unkillable": [179]})


class WraithEmissive(unittest.TestCase):
    """Item 7: the game's ps_models adds albedo x (1 - ORM alpha) x EmissiveIntensity (unitlight/shader/ps_models.glsl
    lines 326 and 697); the viewer used the MaskTexture's red, which on VariantMaterial units is the KTINT mask (Wraith:
    EmissiveIntensity 50 over KTINT r -> white bones)."""

    def test_shader_reads_orm_alpha(self):
        src = (TOOLS / "hdkit" / "view" / "shaders.wgsl").read_text()
        self.assertIn("let emask = 1.0 - orm.a;", src)
        self.assertNotIn("let emask = mask4.r;", src)

    def test_bone_binding_with_default_overlay(self):
        """--overlay defaults to `auto` since lane overlays; the bone binding must test the resolved overlay, or every
        --unit effect fell back to the origin (the Wraith's wing trails under the floor after the r3 merge)."""
        src = (TOOLS / "hdkit" / "view" / "fxcli.py").read_text()
        self.assertIn("drv is None and not overlay and not a.offset", src)
        from hdkit.view import fxcli
        self.assertEqual(fxcli.build_parser().parse_args(["x.particles"]).overlay, "auto")


def _adapter():
    try:
        import wgpu
        return wgpu.gpu.request_adapter_sync(power_preference="high-performance") is not None
    except Exception:  # noqa: BLE001
        return False


@unittest.skipUnless(os.environ.get("HDFX_GPU_TESTS") == "1" and _adapter(), "GPU tests: set HDFX_GPU_TESTS=1 (gate first)")
class WraithEmissiveGpu(unittest.TestCase):
    def quad(self, orm_a, emissive):
        import numpy as np
        from hdkit.view import camera, gpu, gr2, scene
        tex = lambda px, srgb: scene.Texture("t", 0, [np.full((4, 4, 4), px, np.uint8)], srgb)   # noqa: E731
        cam = camera.OrthoCamera(k=10.0)
        r, up, w = cam.basis()
        P = np.array([-r - up, r - up, r + up, -r + up], float) * 3.0 + np.array([0.0, 5.0, 0.0])
        m = gr2.Mesh("q", P, np.tile(w, (4, 1)), np.tile(np.append(r, 1.0), (4, 1)), np.array([[0, 0], [1, 0], [1, 1], [0, 1.0]]),
                     np.array([[0, 1, 2], [0, 2, 3]]), {}, [], params={"emissive": emissive} if emissive else {})
        part = scene.Part("p", "p.model", [m], None, {"AlbedoTexture": tex((60, 60, 60, 255), True),
                                                       "ORMTexture": tex((255, 128, 0, orm_a), False),
                                                       "MaskTexture": tex((255, 255, 255, 255), False)})   # KTINT r = 1
        R = gpu.Renderer(msaa=4)
        lin = R.render(R.prepare(scene.Unit("q", [part]), cam=cam), cam, (64, 64), (32, 32), light=gpu.Light(), glow=False,
                       linear=True)
        cov = lin[..., 3] > 0.99
        self.assertGreater(int(cov.sum()), 50)
        return float(np.median(lin[cov][:, :3]))

    def test_orm_alpha_masks_emissive(self):
        plain = self.quad(255, 0.0)
        self.assertAlmostEqual(self.quad(255, 50.0), plain, delta=0.01)   # ORM a = 1: no emissive despite KTINT r = 1
        self.assertGreater(self.quad(0, 2.0), plain + 0.05)                # ORM a = 0: albedo x 2 added


if __name__ == "__main__":
    unittest.main()
