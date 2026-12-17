import contextlib
import io
import json
import re
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # python -I leaves the script folder off sys.path

import rune_letters_pack as rl  # noqa: E402

GEMS = "name\tletter\ttransform\tcode\nEl Rune\tr01L\t0\tr01\nZod Rune\tr33L\t0\tr33\nSha Rune\tSha\t0\tr34\nNo Rune\tNo\t0\tr43\nXar Rune\tXar\t0\tr47\nChipped Topaz\t\t0\tgcy\n"
ITEM_NAMES = [{"Key": "xar", "enUS": "Ornate Plate"}, {"Key": "hax", "enUS": "Hand Axe"}]
ITEM_RUNES = [{"Key": "r01L", "enUS": "El"}, {"Key": "r33L", "enUS": "Zod"}, {"Key": "RuneQuote", "enUS": "'"}]
UI = [{"Key": "No", "enUS": "NO"}, {"Key": "On", "enUS": "ON"}]


def write(path: Path, content: str):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def make_inputs(root: Path, gems: str = GEMS, extra_ns=None):
    source, base = root / "source", root / "strings"
    write(source / rl.GEMS_REL, gems)
    write(base / "item-names.json", json.dumps(ITEM_NAMES))
    write(base / "item-runes.json", json.dumps(ITEM_RUNES))
    write(base / "item-nameaffixes.json", "[]")
    write(base / "ui.json", json.dumps(UI))
    for rel, rows in (extra_ns or {}).items():
        write(source / rl.SOURCE_STRINGS_REL / rel, json.dumps(rows))
    return source, base


class Fixture(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.source, self.base = make_inputs(self.root)
        self.out = self.root / "out" / rl.PACK_ID

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = rl.main(["--source", str(self.source), "--base-strings", str(self.base), "--out", str(self.out), *args])
        return rc, out.getvalue(), err.getvalue()


class LetterKey(unittest.TestCase):
    def test_d2r_keys_r01_to_r33_any_case(self):
        for cell in ("r01L", "r33L", "R01l", "r10L", "r20l"):
            self.assertTrue(rl.is_d2r_letter_key(cell), cell)

    def test_other_cells_are_not_d2r_keys(self):
        for cell in ("r00L", "r34L", "r56L", "r1L", "r011L", "Sha", "No", "", "r01", "rL01", "r0aL"):
            self.assertFalse(rl.is_d2r_letter_key(cell), cell)


class Parsing(unittest.TestCase):
    def test_gems_with_bom_crlf_and_reordered_columns(self):
        text = "﻿code\tname\tletter\r\nr01\tEl\tr01L\r\ngcy\tTopaz\t\r\n\r\n"
        # the BOM is stripped by read_text; parse_gems sees the decoded text
        rows = rl.parse_gems(text.lstrip("﻿"))
        self.assertEqual(rows, [("r01", "r01L"), ("gcy", "")])

    def test_gems_without_letter_column_fails(self):
        with self.assertRaises(rl.PackError):
            rl.parse_gems("code\tname\nr01\tEl\n")

    def test_empty_gems_fails(self):
        with self.assertRaises(rl.PackError):
            rl.parse_gems("")

    def test_strings_first_entry_wins_and_falls_back_to_enus(self):
        text = '﻿[{"Key":"a","enUS":"one"},{"Key":"a","enUS":"two"},{"Key":"b","enUS":"B","frFR":"F"},{"Key":"c"},{"x":1}]'
        self.assertEqual(rl.parse_strings(text), {"a": "one", "b": "B"})
        self.assertEqual(rl.parse_strings(text, "frFR"), {"a": "one", "b": "F"})

    def test_broken_strings_json_is_empty(self):
        self.assertEqual(rl.parse_strings("[{"), {})
        self.assertEqual(rl.parse_strings('{"Key":"a"}'), {})


class Planning(Fixture):
    def plan(self, gems=GEMS, extra_ns=None):
        source, base = make_inputs(self.root / "p", gems, extra_ns)
        return rl.plan(*rl.load_inputs(source, base))

    def test_great_rune_cells_get_a_key_and_d2r_keys_are_resolved(self):
        r = self.plan()
        self.assertEqual(r["entries"], {"Sha": "Sha", "Xar": "Xar"})
        self.assertEqual(r["resolved"], {"r01": ("r01L", "El"), "r33": ("r33L", "Zod")})
        self.assertEqual(r["errors"], [])

    def test_ui_key_clash_is_not_keyed(self):
        r = self.plan()
        self.assertEqual(r["collisions"], {"r43": "No"})
        self.assertNotIn("No", r["entries"])

    def test_case_differing_retail_key_does_not_block_a_cell(self):
        # the catalog lookup is case sensitive: item-names `xar` is not the cell `Xar`
        self.assertIn("Xar", self.plan()["entries"])

    def test_gems_and_empty_cells_are_ignored(self):
        r = self.plan("code\tletter\ngcy\tSha\nr34\t\n")
        self.assertEqual((r["entries"], r["resolved"], r["collisions"]), ({}, {}, {}))

    def test_d2r_key_without_text_is_an_error(self):
        r = self.plan("code\tletter\nr20\tr20L\n")
        self.assertEqual(len(r["errors"]), 1)
        self.assertIn("r20L", r["errors"][0])

    def test_cell_already_in_a_mod_namespace_resolves_and_is_not_repeated(self):
        r = self.plan(extra_ns={"x/a.json": [{"Key": "Sha", "enUS": "Shaa"}]})
        self.assertNotIn("Sha", r["entries"])
        self.assertEqual(r["resolved"]["r34"], ("Sha", "Shaa"))

    def test_namespaced_empty_text_does_not_count_as_text(self):
        r = self.plan(extra_ns={"x/a.json": [{"Key": "Sha", "enUS": ""}]})
        self.assertNotIn("Sha", r["entries"])
        self.assertEqual(r["collisions"].get("r34"), "Sha")

    def test_catalog_lookup_order_namespaced_then_retail(self):
        base = {"item-names.json": {"k": "names"}, "item-runes.json": {"k": "runes", "j": "j"}}
        self.assertEqual(rl.catalog_lookup("k", [{"k": "ns"}], base), "ns")
        self.assertEqual(rl.catalog_lookup("k", [], base), "names")
        self.assertEqual(rl.catalog_lookup("j", [], base), "j")
        self.assertEqual(rl.catalog_lookup("zz", [], base), "")

    def test_namespaced_tables_last_sorted_file_first(self):
        source, _ = make_inputs(self.root / "q", extra_ns={
            "ns/a.json": [{"Key": "k", "enUS": "A"}], "ns/z.json": [{"Key": "k", "enUS": "Z"}],
            "ns/notes.txt": [{"Key": "k", "enUS": "T"}], "top.json": [{"Key": "k", "enUS": "TOP"}]})
        tables = rl.namespaced_tables(source)
        self.assertEqual([t["k"] for t in tables], ["Z", "A"])
        self.assertEqual(rl.catalog_lookup("k", tables, {}), "Z")


class ExportAndVerify(Fixture):
    def test_export_writes_manifest_and_strings_only(self):
        rc, out, err = self.run_main()
        self.assertEqual(rc, 0, err)
        files = sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*") if p.is_file())
        self.assertEqual(files, sorted([rl.MARKER, rl.STRINGS_REL]))
        self.assertIn("verify OK", out)
        self.assertIn("r43=No", out)

    def test_manifest_shape(self):
        self.run_main()
        text = (self.out / rl.MARKER).read_text(encoding="utf-8")
        self.assertTrue(text.startswith(rl.OWNERSHIP_HEADER))
        meta = tomllib.loads(text)
        self.assertEqual((meta["id"], meta["side"], meta["required"]), (rl.PACK_ID, "client", False))
        self.assertEqual(meta["dependencies"], [rl.CORE_MOD_ID])
        self.assertEqual(meta["asset_overlays"], [{"dir": "data", "virtual_prefix": "data", "priority": 0}])
        self.assertNotIn("localization_overrides", meta)

    def test_namespaced_path_is_what_the_catalog_reads(self):
        # item_catalog.rs namespaced_string_files: data/local/lng/strings/<ns>/<file>.json, file name longer than 5 chars
        rel = rl.STRINGS_REL
        self.assertRegex(rel, r"^data/local/lng/strings/[^/]+/[^/]+\.json$")
        self.assertGreater(len(rel.rsplit("/", 1)[1]), 5)
        self.assertEqual(rel, rel.lower())

    def test_strings_rows_are_key_and_enus_only(self):
        self.run_main()
        rows = json.loads((self.out / rl.STRINGS_REL).read_text(encoding="utf-8"))
        self.assertEqual(rows, [{"Key": "Sha", "enUS": "Sha"}, {"Key": "Xar", "enUS": "Xar"}])

    def test_pack_never_shadows_a_retail_key(self):
        self.run_main()
        pack = rl.parse_strings((self.out / rl.STRINGS_REL).read_text(encoding="utf-8"))
        for table in rl.load_string_dir(self.base).values():
            self.assertFalse(set(pack) & set(table))

    def test_export_is_idempotent_and_replaces_its_own_package(self):
        self.run_main()
        first = (self.out / rl.STRINGS_REL).read_bytes()
        self.assertEqual(self.run_main()[0], 0)
        self.assertEqual((self.out / rl.STRINGS_REL).read_bytes(), first)
        self.assertEqual([p.name for p in self.out.parent.iterdir()], [rl.PACK_ID])

    def test_refuses_to_replace_a_foreign_directory(self):
        write(self.out / "keep.txt", "mine")
        rc, _, err = self.run_main()
        self.assertEqual(rc, 2)
        self.assertIn("refusing to replace", err)
        self.assertEqual((self.out / "keep.txt").read_text(), "mine")

    def test_refuses_a_foreign_mod_toml(self):
        write(self.out / rl.MARKER, 'id = "other"\n')
        self.assertEqual(self.run_main()[0], 2)
        self.assertEqual((self.out / rl.MARKER).read_text(), 'id = "other"\n')

    def test_empty_existing_directory_is_accepted(self):
        self.out.mkdir(parents=True)
        self.assertEqual(self.run_main()[0], 0)

    def test_nothing_to_pack_is_an_error(self):
        write(self.source / rl.GEMS_REL, "code\tletter\nr01\tr01L\n")
        rc, _, err = self.run_main()
        self.assertEqual(rc, 2)
        self.assertIn("nothing to pack", err)
        self.assertFalse(self.out.exists())

    def test_unresolvable_d2r_key_fails_the_export(self):
        write(self.source / rl.GEMS_REL, "code\tletter\nr20\tr20L\nr34\tSha\n")
        rc, _, err = self.run_main()
        self.assertEqual(rc, 2)
        self.assertIn("r20L", err)

    def test_missing_gems_and_missing_strings_fail(self):
        (self.source / rl.GEMS_REL).unlink()
        self.assertEqual(self.run_main()[0], 2)
        write(self.source / rl.GEMS_REL, GEMS)
        (self.base / "item-runes.json").unlink()
        rc, _, err = self.run_main()
        self.assertEqual(rc, 2)
        self.assertIn("item-runes.json", err)

    def test_verify_passes_on_a_fresh_export(self):
        self.run_main()
        rc, out, _ = self.run_main("--verify")
        self.assertEqual(rc, 0)
        self.assertIn("2 rune letter keys", out)

    def test_verify_fails_without_a_package(self):
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn(rl.MARKER, err)

    def test_verify_catches_a_missing_key(self):
        self.run_main()
        write(self.out / rl.STRINGS_REL, json.dumps([{"Key": "Sha", "enUS": "Sha"}]))
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn("differ", err)

    def test_verify_catches_a_wrong_text(self):
        self.run_main()
        write(self.out / rl.STRINGS_REL, json.dumps([{"Key": "Sha", "enUS": "Shaa"}, {"Key": "Xar", "enUS": "Xar"}]))
        self.assertEqual(self.run_main("--verify")[0], 1)

    def test_verify_catches_a_shadowed_retail_key(self):
        self.run_main()
        rows = json.loads((self.out / rl.STRINGS_REL).read_text(encoding="utf-8")) + [{"Key": "No", "enUS": "No"}]
        write(self.out / rl.STRINGS_REL, json.dumps(rows))
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn("shadow retail strings", err)
        self.assertIn("'No'", err)

    def test_verify_catches_duplicate_keys_and_bad_rows(self):
        self.run_main()
        write(self.out / rl.STRINGS_REL, json.dumps([{"Key": "Sha", "enUS": "Sha"}, {"Key": "Sha", "enUS": "Sha"}, {"Key": "Xar", "enUS": "Xar"}]))
        self.assertIn("duplicate", self.run_main("--verify")[2])
        write(self.out / rl.STRINGS_REL, json.dumps([{"Key": "Sha"}]))
        self.assertIn("array of", self.run_main("--verify")[2])
        write(self.out / rl.STRINGS_REL, "[{")
        self.assertEqual(self.run_main("--verify")[0], 1)

    def test_verify_catches_manifest_drift_and_extra_files(self):
        self.run_main()
        manifest = self.out / rl.MARKER
        manifest.write_text(manifest.read_text().replace('side = "client"', 'side = "both"') + '\n[[localization_overrides]]\nkey = "x"\ntext = "y"\n')
        write(self.out / "stray.txt", "x")
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn("side", err)
        self.assertIn("localization_overrides", err)
        self.assertIn("package files", err)

    def test_verify_catches_a_lost_ownership_header(self):
        self.run_main()
        manifest = self.out / rl.MARKER
        manifest.write_text(manifest.read_text().replace(rl.OWNERSHIP_HEADER, ""))
        self.assertIn("ownership header", self.run_main("--verify")[2])

    def test_verify_catches_a_symlink(self):
        self.run_main()
        target = self.root / "elsewhere.json"
        target.write_text("[]")
        link = self.out / "data" / "link.json"
        link.symlink_to(target)
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn("symlink", err)

    def test_verify_notices_a_new_great_rune_in_gems(self):
        self.run_main()
        write(self.source / rl.GEMS_REL, GEMS + "Lah Rune\tLah\t0\tr35\n")
        rc, _, err = self.run_main("--verify")
        self.assertEqual(rc, 1)
        self.assertIn("differ", err)


LIVE_SOURCE = rl.DEFAULT_SOURCE / rl.GEMS_REL if rl.DEFAULT_SOURCE else None
LIVE_OUT = rl.DEFAULT_OUT


@unittest.skipUnless(LIVE_SOURCE and LIVE_SOURCE.is_file() and rl.DEFAULT_BASE_STRINGS and rl.DEFAULT_BASE_STRINGS.is_dir(),
                     "no exported core mod data or retail strings (set RUNELETTERS_SOURCE and RUNELETTERS_BASE_STRINGS)")
class LiveData(unittest.TestCase):
    def setUp(self):
        self.rows, self.namespaced, self.base = rl.load_inputs(rl.DEFAULT_SOURCE, rl.DEFAULT_BASE_STRINGS)
        self.result = rl.plan(self.rows, self.namespaced, self.base)

    def test_every_d2r_rune_resolves_and_great_runes_are_covered(self):
        self.assertEqual(self.result["errors"], [])
        self.assertEqual(sorted(self.result["resolved"]), [f"r{n:02d}" for n in range(1, 34)])
        great = {code: cell for code, cell in self.rows if re.fullmatch(r"r(3[4-9]|4\d|5[0-6])", code)}
        self.assertEqual(len(great), 23)
        keyed = set(self.result["entries"]) | set(self.result["collisions"].values())
        self.assertEqual(keyed, set(great.values()))

    def test_only_the_ui_clashes_are_left_out(self):
        self.assertEqual(self.result["collisions"], {"r43": "No", "r50": "On"})
        self.assertEqual(len(self.result["entries"]), 21)

    def test_cells_are_the_literal_rune_names(self):
        self.assertTrue(all(key == text and key.isalpha() and len(key) <= 5 for key, text in self.result["entries"].items()))

    @unittest.skipUnless((LIVE_OUT / rl.MARKER).is_file(), "pack not exported yet")
    def test_exported_pack_verifies(self):
        errors, _ = rl.verify(LIVE_OUT, rl.DEFAULT_SOURCE, rl.DEFAULT_BASE_STRINGS)
        self.assertEqual(errors, [])


if __name__ == "__main__":
    unittest.main()
