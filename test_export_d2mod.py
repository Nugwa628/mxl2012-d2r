import contextlib
import io
import os
import tempfile
import tomllib
import unittest
from pathlib import Path

import export_d2mod as ex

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


if __name__ == "__main__":
    unittest.main()
