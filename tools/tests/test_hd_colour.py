"""Unit tests of tools/hd_colour.py (a luma-keeping hue shift of the colours D2R's particle scripts compute) and its
`colour` recipe in tools/hd_authored.py. The script edit runs on a synthetic script through hdkit.fx.vm; the whole-file
test uses D2R's Lightning Fury from the shared cache and is skipped where it is absent.
Run (from tools/): python -I -m unittest discover -s tests -p "test_hd_colour.py" """
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import fxpaths  # noqa: E402
import hd_authored as ha  # noqa: E402
import hd_cbvm as cb  # noqa: E402
import hd_colour as hcol  # noqa: E402
import hd_particles as hp  # noqa: E402
from hdkit.fx import vm  # noqa: E402
from test_hd_cbvm import blob, particle_file, reg  # noqa: E402  (the synthetic particle file of the cbvm tests)

FURY = "data/hd/vfx/particles/missiles/lightning_strike/Lightning_Fury.particles"
DEEP_BLUE = (0.30, 0.49, 1.0)


def fury() -> bytes:
    p = fxpaths.ci(fxpaths.D2R_CACHE / FURY)
    return p.read_bytes() if p.exists() else b""


F, F4 = "float", "float4"


def c(k, t=F):
    return reg("c", k, t)


def consts(*vals) -> list[bytes]:
    return [struct.pack("<8f", *((list(v) * 8)[:8])) for v in vals]


def vct_code() -> list:
    """Color = (c0, c1, c2, c3): D2R Lightning Javelin's way (vct of three constant channels and an alpha)."""
    return [cb.Ins(0x6D, [reg("s", 0, F4), c(0), c(1), c(2), c(3)]), cb.Ins(0x6A, [reg("s", 0, F4)], [0]), cb.Ins(0x7D)]


def mul_code() -> list:
    """Color = Other * c0.float4, and c0 also scales Age (a shared constant): Lightning Fury's ribbons."""
    return [cb.Ins(0x69, [reg("s", 0, F4)], [2]), cb.Ins(0x73, [reg("s", 0, F4), reg("s", 0, F4), c(0, F4)]),
            cb.Ins(0x6A, [reg("s", 0, F4)], [0]),
            cb.Ins(0x73, [reg("s", 1, F4), reg("s", 0, F4), c(0, F4)]), cb.Ins(0x6A, [reg("s", 1, F4)], [1]),
            cb.Ins(0x7D)]


def script(code, cs) -> tuple[cb.Script, bytes]:
    data = particle_file([blob(code, cs, names=(2, 3, 4))])   # externals Color, Age, Other
    return cb.scripts(hp.ParticleFile(data))[0], data


def run(s: cb.Script, other=(0, 0, 0, 0)) -> dict:
    s.ext_desc = [[0, 34, 4, 0, 6] for _ in s.ext_names]       # every external a float4 particle stream
    env = vm.Env(s, n=1)
    env.streams["Other"] = np.array([other], np.float32)
    vm.run(s, 1, env)
    return env.streams


class Shift(unittest.TestCase):
    def test_luma_is_kept_and_the_hue_moves(self):
        u = hcol.shift_vector(DEEP_BLUE)
        self.assertAlmostEqual(hcol.luma(u), 0.0, places=6)
        for x in ((1, 1, 1), (0.81, 0.85, 1.0), (0.2, 0.7, 0.3)):
            y = hcol.shift_rgb(x, u)
            self.assertAlmostEqual(hcol.luma(y), hcol.luma(x), places=5)
        white = hcol.shift_rgb((0.5, 0.5, 0.5, 0.7), u)
        t = np.array(DEEP_BLUE) * 0.5 / hcol.luma(DEEP_BLUE)
        np.testing.assert_allclose(white[:3], t, atol=1e-6)   # a grey becomes the target hue at its own brightness
        self.assertEqual(white[3], 0.7)                        # alpha kept

    def test_from_hue_maps_onto_to_hue(self):
        frm = (0.81, 0.85, 1.0)
        y = hcol.shift_rgb(frm, hcol.shift_vector(DEEP_BLUE, frm))
        np.testing.assert_allclose(np.array(y) / hcol.luma(y), np.array(DEEP_BLUE) / hcol.luma(DEEP_BLUE), atol=1e-6)

    def test_strength_and_gain(self):
        x = (0.7, 0.8, 0.9)
        self.assertEqual(hcol.shift_rgb(x, hcol.shift_vector(DEEP_BLUE, strength=0.0)), list(x))
        np.testing.assert_allclose(hcol.shift_rgb(x, (0, 0, 0), gain=2), [1.4, 1.6, 1.8])

    def test_black_target_is_refused(self):
        with self.assertRaises(ValueError):
            hcol.shift_vector((0, 0, 0))

    def test_constants_clamp_at_zero(self):
        self.assertGreaterEqual(min(hcol.shift_rgb((0, 1, 0), hcol.shift_vector((1, 0, 1)))), 0.0)


class KeepValue(unittest.TestCase):
    def test_the_strongest_channel_is_kept(self):
        m = hcol.shift_vector((0.05, 0.18, 1.0), keep="value")
        self.assertIsInstance(m, hcol.Scale)
        np.testing.assert_allclose(hcol.shift_rgb((1.0, 1.0, 1.0, 0.5), m), [0.05, 0.18, 1.0, 0.5], atol=1e-6)
        y = hcol.shift_rgb((0.708, 0.776, 1.0), m)
        self.assertAlmostEqual(max(y), 1.0)                  # D2R's near-white lightning keeps its blue at full

    def test_from_and_strength(self):
        m = hcol.shift_vector((1.0, 0.55, 0.7), frm=(0.5, 0.5, 1.0), keep="value")
        np.testing.assert_allclose(hcol.shift_rgb((0.5, 0.5, 1.0), m), [1.0, 0.55, 0.7], atol=1e-6)
        self.assertEqual(tuple(hcol.shift_vector((1, 0, 0), keep="value", strength=0)), (1.0, 1.0, 1.0))

    def test_bad_keep_is_refused(self):
        with self.assertRaises(ValueError):
            hcol.shift_vector((1, 0, 0), keep="hue")
        with self.assertRaises(ValueError):
            hcol.shift_vector((0, 0, 0), keep="value")

    def test_value_shift_in_a_script(self):
        s, _d = script(vct_code(), consts([0.81], [0.85], [1.0], [0.6]))
        m = hcol.shift_vector((0.05, 0.18, 1.0), keep="value")
        hcol._shift_layer([s], {"Color"}, m, 1.0)
        np.testing.assert_allclose(run(s)["Color"][0], [0.81 * 0.05, 0.85 * 0.18, 1.0, 0.6], atol=1e-6)


class ScriptEdit(unittest.TestCase):
    def test_vct_channels_are_shifted(self):
        s, _d = script(vct_code(), consts([0.81], [0.85], [1.0], [0.6]))
        code = [cb.Ins(i.op, list(i.regs), list(i.imm)) for i in s.code]
        u = hcol.shift_vector(DEEP_BLUE)
        self.assertEqual(hcol._shift_layer([s], {"Color"}, u, 1.0), (1, 1, 0))
        self.assertEqual([i.op for i in s.code], [i.op for i in code])     # no instruction added
        out = run(s)["Color"][0]
        np.testing.assert_allclose(out, hcol.shift_rgb((0.81, 0.85, 1.0, 0.6), u), atol=1e-6)
        self.assertAlmostEqual(hcol.luma(out), hcol.luma((0.81, 0.85, 1.0)), places=5)

    def test_a_shared_colour_constant_is_copied_not_changed(self):
        s, _d = script(mul_code(), consts([0.708, 0.776, 1.0, 1.0]))
        u = hcol.shift_vector(DEEP_BLUE)
        self.assertEqual(hcol._shift_layer([s], {"Color"}, u, 1.0), (1, 1, 0))
        out = run(s, (0.5, 0.5, 0.5, 1.0))
        want = np.array(hcol.shift_rgb((0.708, 0.776, 1.0, 1.0), u)) * 0.5
        np.testing.assert_allclose(out["Color"][0][:3], want[:3], atol=1e-6)
        # Age = Color * c0: still D2R's constant, on the shifted colour
        np.testing.assert_allclose(out["Age"][0][:3], want[:3] * [0.708, 0.776, 1.0], atol=1e-6)

    def test_colour_from_another_script_is_followed(self):
        """Color = Other in the evolve script, Other = vct of constants in the spawn script (Lightning Fury's 7/8)."""
        spawn, _d = script([cb.Ins(0x6D, [reg("s", 0, F4), c(0), c(1), c(2), c(3)]), cb.Ins(0x6A, [reg("s", 0, F4)], [2]),
                            cb.Ins(0x7D)], consts([0.77], [0.82], [1.0], [1.0]))
        evolve, _d = script([cb.Ins(0x69, [reg("s", 0, F4)], [2]), cb.Ins(0x6A, [reg("s", 0, F4)], [0]), cb.Ins(0x7D)], [])
        st, k, bare = hcol._shift_layer([evolve, spawn], {"Color"}, hcol.shift_vector(DEEP_BLUE), 1.0)
        self.assertEqual((st, k, bare), (2, 1, 1))     # the evolve store has no constant of its own
        self.assertEqual(len(spawn.consts), 7)

    def test_grey_and_non_colour_constants_are_left(self):
        s, _d = script(mul_code(), consts([2.0, 2.0, 2.0, 2.0]))
        self.assertEqual(hcol._shift_layer([s], {"Color"}, hcol.shift_vector(DEEP_BLUE), 1.0), (1, 0, 1))
        s, _d = script(vct_code(), consts([0.81], [0.85], [1.0], [0.6]))
        self.assertEqual(hcol._shift_layer([s], {"Age"}, hcol.shift_vector(DEEP_BLUE), 1.0), (0, 0, 0))

    def test_edited_script_rebuilds(self):
        s, data = script(vct_code(), consts([0.81], [0.85], [1.0], [0.6]))
        hcol._shift_layer([s], {"Color"}, hcol.shift_vector(DEEP_BLUE), 1.0)
        new = cb.write_scripts(hp.ParticleFile(data), [s])
        s2 = cb.scripts(hp.ParticleFile(new))[0]
        self.assertEqual((s2.code, s2.head[0], s2.head[7]), (s.code, s.head[0], s.head[7]))
        self.assertEqual(len(s2.consts), 7)                 # three shifted channels added, D2R's kept
        self.assertEqual(cb.roundtrip(new), (1, True))


@unittest.skipUnless(fury(), "D2R's Lightning Fury is not in the shared cache")
class LightningFury(unittest.TestCase):
    def test_every_colour_store_and_the_light_change(self):
        data = fury()
        new, n = hcol.recolour(data, DEEP_BLUE)
        self.assertEqual(cb.roundtrip(new)[1], True)
        self.assertGreater(n["stores"], 0)
        self.assertGreater(n["tables"], 0)                  # the light's constant colour
        # no instruction added, removed or changed but for constant operands; no register count changed
        old = {s.obj: s for s in cb.scripts(hp.ParticleFile(data))}
        for s in cb.scripts(hp.ParticleFile(new)):
            o = old[s.obj]
            self.assertEqual([i.op for i in s.code], [i.op for i in o.code])
            self.assertEqual(s.head[6:8], o.head[6:8])
            for a, b in zip(s.code, o.code):
                for ra, rb in zip(a.regs, b.regs):
                    if ra != rb:
                        self.assertEqual(((ra >> 21) & 3, ra >> 22), (0, rb >> 22))   # only a constant's index moved
        self.assertEqual(hp.ParticleFile(new).textures(), hp.ParticleFile(data).textures())

    def test_authored_recipe(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(ha.hr, "casc_read", return_value=fury()):
            written = {}
            path, _t = ha.edit_particles(Path(tmp), "mxl_x", FURY, {"colour": {"to": list(DEEP_BLUE)}}, written)
            self.assertTrue(path.startswith(ha.PART_DIR + "/mxl_x/"))
            out = (Path(tmp) / path.split("/", 1)[1]).read_bytes()
            self.assertNotEqual(out, fury())
            self.assertEqual(written[path], FURY)


class Recipe(unittest.TestCase):
    def entry(self, colour) -> Path:
        e = {"effects": [{"name": "mxl_x", "kind": "missile", "base": "furylightning",
                          "layers": [{"from": "missile:furylightning", "edit": {"colour": colour}}]}]}
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        f = Path(tmp.name) / "a.json"
        f.write_text(json.dumps(e), "utf-8")
        return f

    def test_a_good_recipe_loads(self):
        self.assertIn("mxl_x", ha.load(self.entry({"to": [0.3, 0.5, 1.0], "strength": 0.8})))
        self.assertIn("mxl_x", ha.load(self.entry({"to": [0.05, 0.18, 1.0], "keep": "value"})))

    def test_bad_recipes_are_refused(self):
        for bad in ({"to": [1, 0]}, {"hue": 200}, {"to": [1, 0, 0], "from": [1]}, [1, 0, 0], {"to": [1, 0, 0], "keep": "hue"}):
            with self.assertRaises(SystemExit):
                ha.load(self.entry(bad))
        with self.assertRaises(ValueError):
            hcol.from_recipe(b"", {"to": [1, 1, 1], "x": 1})


if __name__ == "__main__":
    unittest.main()
