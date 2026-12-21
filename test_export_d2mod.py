import contextlib
import hashlib
import io
import json
import os
import stat
import struct
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))  # python -I leaves the script folder off sys.path

import export_d2mod as ex  # noqa: E402
import spa1  # noqa: E402
from hd_items import EXPECTED as HD_EXPECTED  # noqa: E402

REAL_HD_ITEMS = os.environ.get("D2MOD_HD_ITEMS")
SMALL_EXPECTED = {"visuals": 7, "selected": 3, "native": 4, "shrines": 2}
ITEMS = "hd/global/ui/items"

FILES = {
    "global/excel/armor.txt": b"a",
    "global/excel/base/misc.txt": b"b",
    "global/monsters/!6/cof/!6wlhth.cof": b"c",
    "hd/character/enemy/x.model": b"m",
    "hd/vfx/y.particles": b"p",
    "hd/vfx/textures/T_FX_Ice.texture": b"t",
    "global/tiles/a.ds1": b"d",
    "global/tiles/a.dt1": b"d",
    "hd/ui/z.sprite": b"s",
    "global/sfx/s.flac": b"f",
    "local/lng/strings/modpack/ui.json": b"{}",
    "hd/env/preset/p.json": b"{}",
    "local/font/f.dat": b"x",
}


def make_tree(root: Path, files=FILES):
    for rel, data in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)


class ExportBase(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("D2MOD_HD_ITEMS", None)
        self.tmp = Path(self._tmp.name)
        self.src = self.tmp / "src" / "data"
        make_tree(self.src)
        self.out = self.tmp / "mods" / "median-xl-2012"

    def run_main(self, *argv):
        buf, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
            code = ex.main(list(argv))
        return code, buf.getvalue(), err.getvalue()


class ModTomlTests(ExportBase):
    def test_schema_parses(self):
        ex.export(self.src, self.out, "copy")
        meta = tomllib.loads((self.out / "mod.toml").read_text())
        self.assertEqual({k: meta[k] for k in ex.EXPECTED_META}, ex.EXPECTED_META)
        self.assertEqual(meta["asset_overlays"], [{"dir": "data", "virtual_prefix": "data", "priority": 0}])
        self.assertNotIn("reference_panels", meta)

    def test_wiki_reference_panel_exported_when_present(self):
        rel = "mod-wiki/wiki.tsv"
        wiki = self.src / rel
        wiki.parent.mkdir(parents=True, exist_ok=True)
        wiki.write_text("V\t1\nC\tuniq\tUniques\n", encoding="utf-8")
        ex.export(self.src, self.out, "copy")
        meta = tomllib.loads((self.out / "mod.toml").read_text())
        self.assertEqual(meta["reference_panels"], [ex.wiki_panel_entry(rel)])
        self.assertEqual(ex.verify(self.out)[0], [])

    def test_verify_rejects_bad_toml(self):
        ex.export(self.src, self.out, "copy")
        (self.out / "mod.toml").write_text('id = "other"\n')
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("id" in e for e in errors))
        self.assertTrue(any("asset_overlays" in e for e in errors))
        (self.out / "mod.toml").write_text("not = [toml")
        self.assertIn("mod.toml", ex.verify(self.out)[0][0])


class ExportModeTests(ExportBase):
    def test_copy_mode(self):
        used = ex.export(self.src, self.out, "copy")
        self.assertEqual(used, {"copy": len(FILES), "hardlink": 0})
        dst = self.out / "data" / "global/excel/armor.txt"
        self.assertEqual(dst.read_bytes(), b"a")
        self.assertNotEqual(dst.stat().st_ino, (self.src / "global/excel/armor.txt").stat().st_ino)
        self.assertEqual(ex.verify(self.out)[0], [])

    def test_hardlink_mode(self):
        used = ex.export(self.src, self.out, "hardlink")
        self.assertEqual(used["hardlink"], len(FILES))
        dst = self.out / "data" / "global/excel/armor.txt"
        self.assertEqual(dst.stat().st_ino, (self.src / "global/excel/armor.txt").stat().st_ino)
        self.assertFalse(dst.is_symlink())
        self.assertEqual(ex.verify(self.out)[0], [])

    def test_hardlink_falls_back_to_copy(self):
        orig = os.link
        os.link = lambda *a, **k: (_ for _ in ()).throw(OSError(18, "EXDEV"))
        try:
            used = ex.export(self.src, self.out, "hardlink")
        finally:
            os.link = orig
        self.assertEqual(used, {"copy": len(FILES), "hardlink": 0})

    def test_junk_excluded_and_only_data_tree_exported(self):
        make_tree(self.src, {".DS_Store": b"", "global/x.bak": b"", "OpenLoader.dll": b"", "global/a.txt~": b""})
        (self.src.parent / "OpenLoader.toml").write_text("x")
        ex.export(self.src, self.out, "copy")
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), ["data", "mod.toml"])
        self.assertEqual(len(list((self.out / "data").rglob("*.bak"))), 0)
        self.assertFalse((self.out / "data" / ".DS_Store").exists())
        self.assertEqual(ex.verify(self.out)[1]["total"], len(FILES))

    def test_reexport_replaces_previous(self):
        ex.export(self.src, self.out, "copy")
        (self.src / "global/excel/armor.txt").write_bytes(b"new")
        (self.src / "hd/vfx/y.particles").unlink()
        ex.export(self.src, self.out, "copy")
        self.assertEqual((self.out / "data/global/excel/armor.txt").read_bytes(), b"new")
        self.assertFalse((self.out / "data/hd/vfx/y.particles").exists())
        self.assertEqual([p.name for p in self.out.parent.iterdir()], ["median-xl-2012"])

    def test_refuses_foreign_out_dir(self):
        self.out.mkdir(parents=True)
        (self.out / "keep.txt").write_text("mine")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy")
        self.assertTrue((self.out / "keep.txt").exists())

    def test_refuses_out_inside_source(self):
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.src / "pkg", "copy")

    def test_resolve_source_accepts_parent(self):
        self.assertEqual(ex.resolve_source(str(self.src.parent)), self.src.resolve())
        self.assertEqual(ex.resolve_source(str(self.src)), self.src.resolve())
        with self.assertRaises(ex.ExportError):
            ex.resolve_source(str(self.tmp / "mods"))


class PathRuleTests(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(ex.normalize_virtual_path("Global/Excel/Armor.TXT"), "global/excel/armor.txt")
        self.assertEqual(ex.normalize_virtual_path("global/monsters/!6/cof/!6wlhth.cof"),
                         "global/monsters/!6/cof/!6wlhth.cof")

    def test_invalid(self):
        for bad in ("", "/abs/x", "a//b", "a/./b", "a/../b", "..", "C:/x", "c:x", "a\\b", "a/b/", "a\x00b", "a\x1fb"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                ex.normalize_virtual_path(bad)

    def test_verify_flags_invalid_names(self):
        with tempfile.TemporaryDirectory() as t:
            out = Path(t) / "pkg"
            (out / "data").mkdir(parents=True)
            (out / "mod.toml").write_text(ex.MOD_TOML)
            (out / "data" / "bad\\name.txt").write_bytes(b"x")
            errors, _ = ex.verify(out)
            self.assertTrue(any("invalid virtual path" in e and "backslash" in e for e in errors))


class VerifyTests(ExportBase):
    def test_case_collision_detected(self):
        ex.export(self.src, self.out, "copy")
        try:
            (self.out / "data/global/excel/ARMOR.txt").write_bytes(b"dup")
            if (self.out / "data/global/excel/ARMOR.txt").samefile(self.out / "data/global/excel/armor.txt"):
                self.skipTest("case-insensitive filesystem")
        except OSError:
            self.skipTest("filesystem rejects case variants")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("case-insensitive collision" in e for e in errors), errors)

    def test_symlink_escape_rejected(self):
        ex.export(self.src, self.out, "copy")
        outside = self.tmp / "outside.txt"
        outside.write_text("x")
        os.symlink(outside, self.out / "data/global/excel/evil.txt")
        os.symlink(self.tmp, self.out / "data/escdir")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("escapes overlay root: data/global/excel/evil.txt" in e for e in errors), errors)
        self.assertTrue(any("escapes overlay root: data/escdir" in e for e in errors), errors)

    def test_internal_symlink_still_flagged(self):
        ex.export(self.src, self.out, "copy")
        os.symlink(self.out / "data/global/excel/armor.txt", self.out / "data/global/excel/link.txt")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("symlink in overlay" in e for e in errors), errors)

    def test_junk_in_package_flagged(self):
        ex.export(self.src, self.out, "copy")
        (self.out / "data/global/x.bak").write_bytes(b"")
        (self.out / "OpenLoader.dll").write_bytes(b"")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("junk file" in e for e in errors), errors)
        self.assertTrue(any("unexpected entries" in e for e in errors), errors)

    def test_category_counts(self):
        ex.export(self.src, self.out, "copy")
        errors, counts = ex.verify(self.out)
        self.assertEqual(errors, [])
        self.assertEqual(counts, {"total": len(FILES), "txt_excel": 2, "txt_all": 2, "model": 1, "particles": 1,
                                  "ds1": 1, "dt1": 1, "sprite": 1, "flac": 1, "json_strings": 1, "json_all": 2})

    def test_cli_export_and_verify_only(self):
        code, out, _ = self.run_main("--source", str(self.src), "--out", str(self.out))
        self.assertEqual(code, 0)
        self.assertIn(f"total         {len(FILES)}", out)
        code, out, _ = self.run_main("--verify-only", "--out", str(self.out))
        self.assertEqual(code, 0)
        self.assertIn("verify OK", out)
        (self.out / "mod.toml").unlink()
        code, _, err = self.run_main("--verify", "--out", str(self.out))
        self.assertEqual(code, 1)
        self.assertIn("verify FAILED", err)

    def test_refuses_unrelated_mod_toml_without_ownership_header(self):
        self.out.mkdir(parents=True)
        (self.out / "mod.toml").write_text('id = "handcrafted"\nname = "Other"\n')
        (self.out / "keep.txt").write_text("precious")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy")
        self.assertEqual((self.out / "keep.txt").read_text(), "precious")

    def test_source_symlink_rejected_before_copy(self):
        outside = self.tmp / "secret.txt"
        outside.write_text("outside")
        os.symlink(outside, self.src / "global/excel/leak.txt")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy")
        self.assertFalse(self.out.exists())

    def test_symlinked_data_root_rejected_by_verify(self):
        ex.export(self.src, self.out, "copy")
        other = self.tmp / "other_data"
        other.mkdir()
        import shutil
        shutil.rmtree(self.out / "data")
        os.symlink(other, self.out / "data")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("must not be a symlink" in e for e in errors), errors)

    def test_resolve_source_rejects_symlink_root_and_discovered_data(self):
        link_root = self.tmp / "src_link"
        os.symlink(self.src, link_root)
        with self.assertRaises(ex.ExportError):
            ex.resolve_source(str(link_root))
        code, _, err = self.run_main("--source", str(link_root), "--out", str(self.out))
        self.assertEqual(code, 2)
        self.assertIn("symlink", err)
        parent = self.tmp / "parent_with_link"
        parent.mkdir()
        os.symlink(self.src, parent / "data")
        with self.assertRaises(ex.ExportError):
            ex.resolve_source(str(parent))


def png_bytes(width, height, seed=1):
    image_mod = spa1.require_pillow()
    img = image_mod.new("RGBA", (width, height))
    img.putdata([tuple((seed * 37 + i * 11 + c * 53) % 256 for c in range(4)) for i in range(width * height)])
    buf = io.BytesIO()
    img.save(buf, "PNG")
    return buf.getvalue()


CLIENT_JSON_BYTES = (
    b'{ "schemaVersion": 1,\r\n  "login": {"serviceName": "Test Realm",\r\n'
    b'    "backdrop": {"sprite": "assets/backdrop.sprite", "frame": 0, "fit": "cover"},\r\n'
    b'    "logo": {"sprite": "assets/logo.sprite", "scale": 1.5}}  }  \r\n'
)


def make_login_art(root: Path, client=CLIENT_JSON_BYTES):
    root.mkdir(parents=True, exist_ok=True)
    (root / "client.json").write_bytes(client)
    (root / "backdrop.png").write_bytes(png_bytes(8, 4, seed=1))
    (root / "logo.png").write_bytes(png_bytes(4, 4, seed=2))
    return root


def make_selection(root: Path, expected=SMALL_EXPECTED, seed=1, as_zip=False):
    """A valid selection of tiny 2x2 PNGs: sprites wired to misc/item<i>, shrines to shrine/s<i>."""
    members = {}
    sprites = []
    for i in range(expected["selected"]):
        png = png_bytes(2, 2, seed=seed * 100 + i)
        members[f"remaining/g/s{i}.png"] = png
        sprites.append({"id": f"s{i}", "subgroup": "g", "source": "neon", "size": [2, 2],
                        "sha256": hashlib.sha256(png).hexdigest(), "png": f"remaining/g/s{i}.png",
                        "wired_sprites": [f"misc/item{i}"]})
    shrines = []
    for i in range(expected["shrines"]):
        png = png_bytes(2, 2, seed=seed * 100 + 50 + i)
        members[f"shrines/h{i}.png"] = png
        shrines.append({"index": i, "name": f"Shrine {i}", "colour_name": "red", "grey_dat_id": i,
                        "sprite": f"shrine/s{i}", "png": f"shrines/h{i}.png",
                        "sha256": hashlib.sha256(png).hexdigest()})
    manifest = {"policy": "test", "native_excluded_count": expected["native"], "remaining_count": expected["selected"],
                "astra_overrides": [], "sprites": sprites, "shrines": shrines}
    members["selection_manifest.json"] = json.dumps(manifest).encode()
    if as_zip:
        with zipfile.ZipFile(root, "w") as zf:
            for name, data in members.items():
                zf.writestr(name, data)
    else:
        for name, data in members.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(data)
    return root


class LoginArtTests(ExportBase):
    def setUp(self):
        super().setUp()
        self.art = make_login_art(self.tmp / "art")

    def test_client_json_copied_unchanged_and_sprites_encoded(self):
        used = ex.export(self.src, self.out, "copy", login_art=self.art)
        self.assertEqual(used["login_sprites"], 2)
        self.assertEqual((self.out / "client.json").read_bytes(), CLIENT_JSON_BYTES)
        w, h, rgba = spa1.png_rgba(self.art / "backdrop.png")
        self.assertEqual((self.out / "assets/backdrop.sprite").read_bytes(), spa1.encode(w, h, rgba))
        head = spa1.header((self.out / "assets/logo.sprite").read_bytes())
        self.assertEqual((head.width, head.height, head.frames), (4, 4, 1))
        self.assertEqual(ex.verify(self.out, require_login=True)[0], [])
        self.assertEqual(ex.verify(self.out)[1]["total"], len(FILES))

    def test_default_export_has_no_login_art(self):
        used = ex.export(self.src, self.out, "copy")
        self.assertEqual(used, {"copy": len(FILES), "hardlink": 0})
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), ["data", "mod.toml"])

    def test_export_refuses_bad_art(self):
        cases = {
            "bad json": lambda: (self.art / "client.json").write_bytes(b'{"login": 3}'),
            "no sprites": lambda: (self.art / "client.json").write_bytes(b'{"login": {"title": "x"}}'),
            "missing png": lambda: (self.art / "logo.png").unlink(),
            "not a png": lambda: (self.art / "logo.png").write_bytes(b"nope" * 8),
            "wrong dir": lambda: (self.art / "client.json").write_bytes(
                b'{"login": {"logo": {"sprite": "elsewhere/logo.sprite"}}}'),
            "nested": lambda: (self.art / "client.json").write_bytes(
                b'{"login": {"logo": {"sprite": "assets/sub/logo.sprite"}}}'),
            "frame": lambda: (self.art / "client.json").write_bytes(
                b'{"login": {"logo": {"sprite": "assets/logo.sprite", "frame": 1}}}'),
            "oversize": lambda: (self.art / "logo.png").write_bytes(png_bytes(ex.common.MAX_LOGIN_DIM + 1, 1)),
        }
        for name, mutate in cases.items():
            with self.subTest(name):
                art = make_login_art(self.tmp / f"art-{name.replace(' ', '-')}")
                self.art = art
                mutate()
                with self.assertRaises(ex.ExportError):
                    ex.export(self.src, self.out, "copy", login_art=art)
                self.assertFalse(self.out.exists())

    def test_export_refuses_symlinked_png(self):
        (self.art / "logo.png").unlink()
        os.symlink(self.art / "backdrop.png", self.art / "logo.png")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", login_art=self.art)

    def test_verify_requires_login(self):
        ex.export(self.src, self.out, "copy")
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("client.json is missing" in e for e in errors), errors)
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "client.json").write_bytes(
            b'{"login": {"backdrop": {"sprite": "assets/backdrop.sprite"}}}')
        (self.out / "assets/logo.sprite").unlink()
        self.assertEqual(ex.verify(self.out)[0], [])
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("lacks login.logo" in e for e in errors), errors)

    def test_verify_assets_without_client_json(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "client.json").unlink()
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("assets/ exists without client.json" in e for e in errors), errors)

    def test_verify_unreferenced_entries_in_assets(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "assets/extra.sprite").write_bytes(b"x")
        (self.out / "assets/sub").mkdir()
        os.symlink(self.out / "assets/logo.sprite", self.out / "assets/link.sprite")
        errors, _ = ex.verify(self.out, require_login=True)
        for name in ("extra.sprite", "sub", "link.sprite"):
            self.assertTrue(any(f"assets/{name}" in e and "does not reference" in e for e in errors), (name, errors))

    def test_verify_missing_or_bad_sprite(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "assets/logo.sprite").unlink()
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("logo.sprite: missing" in e for e in errors), errors)
        (self.out / "assets/logo.sprite").write_bytes(b"not a sprite" * 10)
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("assets/logo.sprite" in e and "SpA1" in e for e in errors), errors)

    def test_verify_symlinked_sprite_and_frame_range(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "assets/logo.sprite").unlink()
        os.symlink(self.out / "assets/backdrop.sprite", self.out / "assets/logo.sprite")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("must not be a symlink" in e for e in errors), errors)
        (self.out / "assets/logo.sprite").unlink()
        (self.out / "assets/logo.sprite").write_bytes((self.out / "assets/backdrop.sprite").read_bytes())
        (self.out / "client.json").write_bytes(
            b'{"login": {"backdrop": {"sprite": "assets/backdrop.sprite", "frame": 1},'
            b' "logo": {"sprite": "assets/logo.sprite"}}}')
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("frame 1 is not below the 1 frames" in e for e in errors), errors)

    def test_verify_bad_client_json(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        (self.out / "client.json").write_bytes(b'{"login": {"nope": 1}}')
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("unknown key" in e for e in errors), errors)

    def test_verify_oversize_sprite(self):
        ex.export(self.src, self.out, "copy", login_art=self.art)
        with mock.patch.object(ex.common, "MAX_SPRITE_BYTES", 100):
            errors, _ = ex.verify(self.out)
        self.assertTrue(any("larger than 100 bytes" in e for e in errors), errors)


class HdItemsOverlayTests(ExportBase):
    def setUp(self):
        super().setUp()
        self.sel = make_selection(self.tmp / "sel")
        self.zip = make_selection(self.tmp / "sel.zip", as_zip=True)

    def export(self, mode="copy", sel=None, **kw):
        return ex.export(self.src, self.out, mode, hd_items=sel or self.sel, hd_expected=SMALL_EXPECTED, **kw)

    def verify(self, **kw):
        return ex.verify(self.out, hd_items=self.sel, hd_expected=SMALL_EXPECTED, **kw)

    def test_overlay_adds_and_replaces_from_dir_and_zip(self):
        make_tree(self.src, {f"{ITEMS}/misc/item0.sprite": b"old"})
        for sel in (self.sel, self.zip):
            with self.subTest(sel=sel.name):
                used = self.export(sel=sel)
                self.assertEqual((used["hd_added"], used["hd_replaced"]), (9, 1))
                self.assertEqual((used["copy"], used["hardlink"]), (len(FILES) + 1, 0))
                replaced = (self.out / "data" / ITEMS / "misc/item0.sprite").read_bytes()
                self.assertEqual(spa1.header(replaced).width, 2)
                self.assertTrue((self.out / "data" / ITEMS / "misc/item0.lowend.sprite").is_file())
                self.assertTrue((self.out / "data" / ITEMS / "shrine/s1.sprite").is_file())
                lock = json.loads((self.out / "assets.lock.json").read_text(encoding="utf-8"))
                self.assertEqual(lock["set"], "hd-items-v005")
                self.assertEqual(len(lock["files"]), 10)
                self.assertEqual(self.verify()[0], [])
                self.assertEqual(ex.verify(self.out)[0], [])

    def test_hardlink_mode_never_writes_through_to_source(self):
        original = self.src / ITEMS / "misc/item0.sprite"
        make_tree(self.src, {f"{ITEMS}/misc/item0.sprite": b"ORIGINAL"})
        self.export("hardlink")
        exported = self.out / "data" / ITEMS / "misc/item0.sprite"
        self.assertEqual(original.read_bytes(), b"ORIGINAL")
        self.assertEqual(original.stat().st_nlink, 1)
        self.assertNotEqual(original.stat().st_ino, exported.stat().st_ino)
        self.assertNotEqual(exported.read_bytes(), b"ORIGINAL")
        untouched = self.src / "global/excel/armor.txt"
        self.assertEqual(untouched.stat().st_ino, (self.out / "data/global/excel/armor.txt").stat().st_ino)
        self.assertEqual(self.verify()[0], [])

    def test_case_variant_source_file_is_replaced(self):
        make_tree(self.src, {f"{ITEMS}/misc/Item0.SPRITE": b"old"})
        used = self.export()
        self.assertEqual(used["hd_replaced"], 1)
        self.assertEqual(self.verify()[0], [])

    def test_bad_selection_leaves_out_untouched(self):
        (self.sel / "remaining/g/s0.png").write_bytes(b"corrupt")
        with self.assertRaises(ex.ExportError):
            self.export()
        self.assertFalse(self.out.exists())

    def test_wrong_expected_counts_refused(self):
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", hd_items=self.sel)

    def test_lock_tamper_and_missing_detected(self):
        self.export()
        target = self.out / "data" / ITEMS / "misc/item1.sprite"
        data = bytearray(target.read_bytes())
        data[-1] ^= 0xFF
        target.write_bytes(bytes(data))
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("misc/item1.sprite" in e and "sha256" in e for e in errors), errors)
        errors, _ = self.verify()
        self.assertTrue(any("misc/item1.sprite" in e for e in errors), errors)
        target.unlink()
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("misc/item1.sprite: missing" in e for e in errors), errors)
        errors, _ = self.verify()
        self.assertTrue(any("misc/item1.sprite" in e for e in errors), errors)

    def test_lock_symlinked_file_and_bad_lock(self):
        self.export()
        target = self.out / "data" / ITEMS / "misc/item1.sprite"
        keep = target.read_bytes()
        target.unlink()
        side = self.tmp / "side.sprite"
        side.write_bytes(keep)
        os.symlink(side, target)
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("must not be a symlink" in e for e in errors), errors)
        (self.out / "assets.lock.json").write_text("[1]")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("must be a JSON object" in e for e in errors), errors)
        (self.out / "assets.lock.json").write_text("{nope")
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("not valid JSON" in e for e in errors), errors)

    def test_verify_mismatched_selection_and_missing_lock(self):
        self.export()
        other = make_selection(self.tmp / "other", seed=2)
        errors, _ = ex.verify(self.out, hd_items=other, hd_expected=SMALL_EXPECTED)
        self.assertTrue(errors)
        errors, _ = ex.verify(self.out, hd_items=self.tmp / "nowhere", hd_expected=SMALL_EXPECTED)
        self.assertTrue(any("hd items" in e for e in errors), errors)
        (self.out / "assets.lock.json").unlink()
        errors, _ = self.verify()
        self.assertTrue(any("assets.lock.json" in e for e in errors), errors)
        self.assertEqual(ex.verify(self.out)[0], [])

    def test_login_art_and_hd_items_combine(self):
        used = self.export(login_art=make_login_art(self.tmp / "art"))
        self.assertEqual((used["login_sprites"], used["hd_added"]), (2, 10))
        self.assertEqual(self.verify(require_login=True)[0], [])
        self.assertEqual(sorted(p.name for p in self.out.iterdir()),
                         ["assets", "assets.lock.json", "client.json", "data", "mod.toml"])


def snapshot(root: Path):
    """{relative path: bytes or None for a directory} of everything below `root`."""
    return {p.relative_to(root).as_posix(): (None if p.is_dir() else p.read_bytes()) for p in sorted(root.rglob("*"))}


def case_sensitive(path: Path) -> bool:
    probe = path / "CaseProbe"
    probe.write_bytes(b"x")
    try:
        return not (path / "caseprobe").exists()
    finally:
        probe.unlink()


class SafetyTests(ExportBase):
    def setUp(self):
        super().setUp()
        self.art = make_login_art(self.tmp / "art")
        self.sel = make_selection(self.tmp / "sel")

    def export(self, mode="copy", **kw):
        return ex.export(self.src, self.out, mode, hd_items=self.sel, hd_expected=SMALL_EXPECTED, **kw)

    def test_duplicate_case_source_paths_refused_before_placing(self):
        if not case_sensitive(self.tmp):
            self.skipTest("case-insensitive filesystem")
        make_tree(self.src, {f"{ITEMS}/misc/item0.sprite": b"lower", f"{ITEMS}/misc/ITEM0.sprite": b"UPPER"})
        before = snapshot(self.src)
        with self.assertRaises(ex.ExportError) as raised:
            self.export("hardlink")
        self.assertIn("collide case-insensitively", str(raised.exception))
        self.assertEqual(snapshot(self.src), before)
        self.assertEqual(sorted(p.name for p in self.src.rglob("item0.sprite")), ["item0.sprite"])
        self.assertEqual((self.src / ITEMS / "misc/item0.sprite").stat().st_nlink, 1)
        self.assertEqual((self.src / ITEMS / "misc/ITEM0.sprite").stat().st_nlink, 1)
        self.assertFalse(self.out.parent.exists())

    def test_file_and_directory_case_collision_refused(self):
        if not case_sensitive(self.tmp):
            self.skipTest("case-insensitive filesystem")
        make_tree(self.src, {"hd/Thing": b"file", "hd/thing/inner.txt": b"x"})
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy")
        self.assertFalse(self.out.exists())

    def test_overlay_writes_never_go_through_a_hardlink(self):
        original, linked = self.tmp / "a.bin", self.tmp / "b.bin"
        original.write_bytes(b"ORIGINAL")
        os.link(original, linked)
        self.assertTrue(ex._write_new(linked, b"new"))
        self.assertEqual((original.read_bytes(), linked.read_bytes()), (b"ORIGINAL", b"new"))
        self.assertEqual(original.stat().st_nlink, 1)
        side = self.tmp / "side.bin"
        side.write_bytes(b"SIDE")
        link = self.tmp / "link.bin"
        os.symlink(side, link)
        ex._write_new(link, b"fresh")
        self.assertEqual((side.read_bytes(), link.is_symlink(), link.read_bytes()), (b"SIDE", False, b"fresh"))

    def test_symlinked_out_refused(self):
        real = self.tmp / "real-out"
        real.mkdir()
        (real / "keep.txt").write_text("mine")
        os.symlink(real, self.out.parent.mkdir(parents=True) or self.out)
        with self.assertRaises(ex.ExportError) as raised:
            ex.export(self.src, self.out, "copy")
        self.assertIn("symlink", str(raised.exception))
        self.assertEqual(snapshot(real), {"keep.txt": b"mine"})
        code, _, err = self.run_main("--source", str(self.src), "--out", str(self.out))
        self.assertEqual(code, 2)
        self.assertIn("symlink", err)

    def test_preexisting_sibling_directories_are_never_touched(self):
        names = [f".{self.out.name}.{kind}{suffix}" for kind in ("bak", "old", "tmp", "stage")
                 for suffix in ("", f"-{os.getpid()}", f".{os.getpid()}")]
        self.out.parent.mkdir(parents=True)
        for name in names:
            (self.out.parent / name).mkdir()
            (self.out.parent / name / "precious.txt").write_text(name)
        for _ in range(2):
            ex.export(self.src, self.out, "copy")
        for name in names:
            self.assertEqual((self.out.parent / name / "precious.txt").read_text(), name)
        self.assertEqual(sorted(p.name for p in self.out.parent.iterdir()), sorted([*names, self.out.name]))
        self.assertEqual(stat.S_IMODE(self.out.stat().st_mode), 0o755)

    def test_out_overlapping_login_art_or_hd_items_refused(self):
        cases = {
            "inside login art": (self.art / "pkg", {"login_art": self.art}),
            "is login art": (self.art, {"login_art": self.art}),
            "contains login art": (self.tmp, {"login_art": self.art}),
            "inside hd dir": (self.sel / "pkg", {"hd_items": self.sel}),
            "contains hd dir": (self.tmp, {"hd_items": self.sel}),
            "is hd zip": (self.tmp / "sel.zip", {"hd_items": make_selection(self.tmp / "sel.zip", as_zip=True)}),
        }
        for name, (out, kw) in cases.items():
            with self.subTest(name), self.assertRaises(ex.ExportError):
                ex.export(self.src, out, "copy", hd_expected=SMALL_EXPECTED, **kw)
        self.assertEqual(sorted(p.name for p in self.art.iterdir()), ["backdrop.png", "client.json", "logo.png"])

    def test_symlinked_login_art_root_refused(self):
        link = self.tmp / "art-link"
        os.symlink(self.art, link)
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", login_art=link)
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", login_art=self.art / "client.json")
        self.assertFalse(self.out.exists())

    def test_backdrop_only_art_leaves_previous_package_intact(self):
        self.export(login_art=self.art)
        before = snapshot(self.out)
        backdrop_only = make_login_art(
            self.tmp / "art-backdrop",
            b'{"login": {"serviceName": "X", "backdrop": {"sprite": "assets/backdrop.sprite"}}}')
        with self.assertRaises(ex.ExportError) as raised:
            self.export(login_art=backdrop_only)
        self.assertIn("staged package failed verification", str(raised.exception))
        self.assertEqual(snapshot(self.out), before)
        self.assertEqual(ex.verify(self.out, require_login=True)[0], [])
        self.assertEqual([p.name for p in self.out.parent.iterdir()], [self.out.name])

    def test_staging_is_cleaned_after_any_refusal(self):
        self.out.parent.mkdir(parents=True)
        (self.tmp / "art" / "logo.png").write_bytes(b"x")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", login_art=self.art)
        os.symlink(self.src, self.src.parent / "data-link")
        make_tree(self.src, {"hd/ok.txt": b"x"})
        os.symlink(self.tmp, self.src / "hd/escape")
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy")
        self.assertEqual(list(self.out.parent.iterdir()), [])

    def test_truncated_or_corrupt_login_png_refused(self):
        good = png_bytes(8, 4, seed=3)
        for name, data in {"truncated": good[:60], "corrupt": good[:40] + b"\x00" * (len(good) - 40),
                           "header only": good[:24]}.items():
            with self.subTest(name):
                (self.art / "logo.png").write_bytes(data)
                with self.assertRaises(ex.ExportError):
                    ex.export(self.src, self.out, "copy", login_art=self.art)
                self.assertFalse(self.out.exists())


class StrictVerifyTests(ExportBase):
    def setUp(self):
        super().setUp()
        self.art = make_login_art(self.tmp / "art")
        self.sel = make_selection(self.tmp / "sel")
        ex.export(self.src, self.out, "copy", login_art=self.art, hd_items=self.sel, hd_expected=SMALL_EXPECTED)

    def set_client(self, text: bytes):
        (self.out / "client.json").write_bytes(text)

    def lock_errors(self):
        return ex.verify(self.out)[0]

    def test_require_login_needs_service_name(self):
        self.set_client(b'{"login": {"backdrop": {"sprite": "assets/backdrop.sprite"},'
                        b' "logo": {"sprite": "assets/logo.sprite"}}}')
        self.assertEqual(ex.verify(self.out)[0], [])
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("serviceName" in e for e in errors), errors)

    def test_zero_dimension_sprite_rejected(self):
        path = self.out / "assets/logo.sprite"
        data = bytearray(path.read_bytes())
        fields = list(ex.common.SPA1_HEADER.unpack_from(data))
        fields[4] = 0
        ex.common.SPA1_HEADER.pack_into(data, 0, *fields)
        path.write_bytes(bytes(data))
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("zero dimension" in e for e in errors), errors)

    def test_oversize_dimension_sprite_rejected(self):
        path = self.out / "assets/logo.sprite"
        data = bytearray(path.read_bytes())
        fields = list(ex.common.SPA1_HEADER.unpack_from(data))
        height = ex.common.MAX_LOGIN_DIM + 1
        fields[1], fields[2], fields[3], fields[4] = ex.common.SPA1_BC1_VERSIONS[0], 4, 4, height
        data = bytearray(ex.common.SPA1_HEADER.pack(*fields))
        path.write_bytes(bytes(data) + bytes(8 * ((height + 3) // 4)))
        errors, _ = ex.verify(self.out)
        self.assertTrue(any("pixel limit" in e for e in errors), errors)

    def test_sprite_reference_outside_assets_stem_rejected(self):
        (self.out / "assets/sub").mkdir()
        (self.out / "assets/sub/logo.sprite").write_bytes((self.out / "assets/logo.sprite").read_bytes())
        self.set_client(b'{"login": {"serviceName": "X", "backdrop": {"sprite": "assets/backdrop.sprite"},'
                        b' "logo": {"sprite": "assets/sub/logo.sprite"}}}')
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("must be assets/<name>.sprite" in e for e in errors), errors)
        self.set_client(b'{"login": {"serviceName": "X", "backdrop": {"sprite": "assets/backdrop.sprite"},'
                        b' "logo": {"sprite": "data/logo.sprite"}}}')
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(any("must be assets/<name>.sprite" in e for e in errors), errors)

    def test_deeply_nested_client_json_is_an_error_not_a_crash(self):
        self.set_client(b'{"login": ' + b"[" * 100000 + b"]" * 100000 + b"}")
        errors, _ = ex.verify(self.out, require_login=True)
        self.assertTrue(errors)

    def write_lock(self, text):
        (self.out / "assets.lock.json").write_text(text, encoding="utf-8")

    def test_lock_duplicate_keys_rejected_at_any_depth(self):
        text = (self.out / "assets.lock.json").read_text(encoding="utf-8")
        self.write_lock(text.replace('"schemaVersion": 1', '"schemaVersion": 1, "schemaVersion": 1', 1))
        self.assertTrue(any("duplicate JSON key 'schemaVersion'" in e for e in self.lock_errors()))
        self.write_lock(text.replace('"visuals": 7', '"visuals": 7, "visuals": 7', 1))
        self.assertTrue(any("duplicate JSON key 'visuals'" in e for e in self.lock_errors()))

    def test_lock_non_finite_numbers_rejected(self):
        text = (self.out / "assets.lock.json").read_text(encoding="utf-8")
        self.write_lock(text.replace('"visuals": 7', '"visuals": NaN', 1))
        self.assertTrue(any("non-finite" in e for e in self.lock_errors()))

    def test_lock_over_one_mebibyte_rejected(self):
        text = (self.out / "assets.lock.json").read_text(encoding="utf-8")
        self.write_lock(text + " " * (1 << 20))
        self.assertTrue(any("larger than 1048576 bytes" in e for e in self.lock_errors()))

    def test_lock_counts_files_must_match_listing(self):
        lock = json.loads((self.out / "assets.lock.json").read_text(encoding="utf-8"))
        lock["counts"]["files"] += 1
        self.write_lock(json.dumps(lock))
        self.assertTrue(any("counts.files" in e for e in self.lock_errors()))
        errors, _ = ex.verify(self.out, hd_items=self.sel, hd_expected=SMALL_EXPECTED)
        self.assertTrue(any("counts.files" in e for e in errors), errors)

    def test_deeply_nested_lock_is_an_error_not_a_crash(self):
        self.write_lock("[" * 100000 + "]" * 100000)
        self.assertTrue(any("nested too deeply" in e for e in self.lock_errors()))
        errors, _ = ex.verify(self.out, hd_items=self.sel, hd_expected=SMALL_EXPECTED)
        self.assertTrue(any("nested too deeply" in e for e in errors), errors)


class CliFlagTests(ExportBase):
    def setUp(self):
        super().setUp()
        self.art = make_login_art(self.tmp / "art")
        self.full = make_selection(self.tmp / "full", expected=HD_EXPECTED)
        self.base = ["--source", str(self.src), "--out", str(self.out)]

    def test_login_art_flag(self):
        code, out, err = self.run_main(*self.base, "--login-art", str(self.art))
        self.assertEqual((code, err), (0, ""))
        self.assertIn("login art: 2 sprites", out)
        self.assertIn("hd items: none", out)
        self.assertEqual((self.out / "client.json").read_bytes(), CLIENT_JSON_BYTES)

    def test_default_login_art_is_the_brand_dir(self):
        code, out, _ = self.run_main(*self.base)
        self.assertEqual(code, 0, out)
        self.assertIn("login art: 2 sprites", out)
        self.assertEqual((self.out / "client.json").read_bytes(), (ex.DEFAULT_LOGIN_ART / "client.json").read_bytes())

    def test_no_login_art_flag(self):
        code, out, _ = self.run_main(*self.base, "--no-login-art")
        self.assertEqual(code, 0)
        self.assertIn("login art: none", out)
        self.assertFalse((self.out / "client.json").exists())
        self.assertFalse((self.out / "assets").exists())

    def test_login_flags_are_exclusive(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as raised:
            ex.main([*self.base, "--no-login-art", "--login-art", str(self.art)])
        self.assertEqual(raised.exception.code, 2)

    def test_bad_login_art_exits_two(self):
        (self.art / "logo.png").unlink()
        code, _, err = self.run_main(*self.base, "--login-art", str(self.art))
        self.assertEqual(code, 2)
        self.assertIn("error:", err)

    def test_hd_items_flag(self):
        code, out, err = self.run_main(*self.base, "--no-login-art", "--hd-items", str(self.full))
        self.assertEqual((code, err), (0, ""))
        wired = HD_EXPECTED["selected"] + HD_EXPECTED["shrines"]
        self.assertIn(f"hd items: added {2 * wired}, replaced 0, total {2 * wired} files", out)
        self.assertIn("verify OK", out)

    def test_hd_items_env_var(self):
        with mock.patch.dict(os.environ, {"D2MOD_HD_ITEMS": str(self.full)}):
            code, out, _ = self.run_main(*self.base, "--no-login-art")
        self.assertEqual(code, 0)
        self.assertIn("hd items: added", out)
        self.assertTrue((self.out / "assets.lock.json").is_file())
        with mock.patch.dict(os.environ, {"D2MOD_HD_ITEMS": ""}):
            code, out, _ = self.run_main(*self.base, "--no-login-art")
        self.assertIn("hd items: none", out)
        self.assertFalse((self.out / "assets.lock.json").exists())

    def test_hd_items_refusal_exits_two(self):
        code, _, err = self.run_main(*self.base, "--hd-items", str(self.tmp / "nowhere"))
        self.assertEqual(code, 2)
        self.assertIn("hd items", err)

    def test_verify_only_honours_login_and_hd_flags(self):
        self.run_main(*self.base, "--login-art", str(self.art), "--hd-items", str(self.full))
        verify = ["--verify-only", "--out", str(self.out)]
        self.assertEqual(self.run_main(*verify, "--require-login", "--hd-items", str(self.full))[0], 0)
        other = make_selection(self.tmp / "other", expected=HD_EXPECTED, seed=2)
        code, _, err = self.run_main(*verify, "--hd-items", str(other))
        self.assertEqual(code, 1)
        self.assertIn("verify FAILED", err)
        (self.out / "assets/logo.sprite").unlink()
        code, _, err = self.run_main(*verify, "--require-login")
        self.assertEqual(code, 1)
        self.assertIn("logo.sprite", err)

    def test_verify_only_require_login_without_login_art(self):
        self.run_main(*self.base, "--no-login-art")
        verify = ["--verify-only", "--out", str(self.out)]
        self.assertEqual(self.run_main(*verify)[0], 0)
        code, _, err = self.run_main(*verify, "--require-login")
        self.assertEqual(code, 1)
        self.assertIn("client.json is missing", err)

    def test_verify_only_hd_items_without_lock_fails(self):
        self.run_main(*self.base, "--no-login-art")
        code, _, err = self.run_main("--verify-only", "--out", str(self.out), "--hd-items", str(self.full))
        self.assertEqual(code, 1)
        self.assertIn("assets.lock.json", err)

    def test_no_login_art_with_require_login_leaves_existing_out_untouched(self):
        self.assertEqual(self.run_main(*self.base, "--login-art", str(self.art))[0], 0)
        before = (self.out / "client.json").read_bytes()
        code, _, err = self.run_main(*self.base, "--no-login-art", "--require-login")
        self.assertEqual(code, 2)
        self.assertIn("--require-login", err)
        self.assertEqual((self.out / "client.json").read_bytes(), before)

    def test_symlinked_ancestor_paths_are_refused(self):
        real_parent = self.tmp / "real-parent"
        real_parent.mkdir()
        linked_parent = self.tmp / "linked-parent"
        os.symlink(real_parent, linked_parent)
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, linked_parent / "pkg", "copy", login_art=self.art)
        linked_art_parent = self.tmp / "linked-art-parent"
        os.symlink(self.art.parent, linked_art_parent)
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", login_art=linked_art_parent / self.art.name)
        linked_hd_parent = self.tmp / "linked-hd-parent"
        os.symlink(self.full.parent, linked_hd_parent)
        with self.assertRaises(ex.ExportError):
            ex.export(self.src, self.out, "copy", hd_items=linked_hd_parent / self.full.name)


class RealDataTests(ExportBase):
    def test_tracked_login_art_sprites_are_byte_identical(self):
        used = ex.export(self.src, self.out, "copy", login_art=ex.DEFAULT_LOGIN_ART)
        self.assertEqual(used["login_sprites"], 2)
        digest = lambda rel: hashlib.sha256((self.out / rel).read_bytes()).hexdigest()  # noqa: E731
        self.assertEqual(digest("assets/backdrop.sprite"),
                         "afff0b0b3969a20849931844580d7a633da9763105cf963ae6ae40e4782820a1")
        self.assertEqual(digest("assets/logo.sprite"),
                         "0633e4ca00d5440e56eeeb58d28b1431e87ad6130590d41ff4e58ccc55f2801a")
        self.assertEqual((self.out / "client.json").read_bytes(), (ex.DEFAULT_LOGIN_ART / "client.json").read_bytes())
        self.assertEqual(ex.verify(self.out, require_login=True)[0], [])

    @unittest.skipUnless(REAL_HD_ITEMS and Path(REAL_HD_ITEMS).exists(), "set D2MOD_HD_ITEMS to the reviewed selection")
    def test_real_selection_exports_and_verifies(self):
        hd = Path(REAL_HD_ITEMS)
        used = ex.export(self.src, self.out, "hardlink", login_art=ex.DEFAULT_LOGIN_ART, hd_items=hd)
        self.assertEqual(used["hd_added"] + used["hd_replaced"], 220)
        lock = json.loads((self.out / "assets.lock.json").read_text(encoding="utf-8"))
        self.assertEqual((len(lock["files"]), lock["counts"]["files"]), (220, 220))
        self.assertEqual(ex.verify(self.out, hd_items=hd, require_login=True)[0], [])
        self.assertEqual(ex.verify(self.out, require_login=True)[0], [])


if __name__ == "__main__":
    unittest.main()
