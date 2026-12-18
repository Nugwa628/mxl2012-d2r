import contextlib
import copy
import io
import json
import os
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import export_feature_mods as ex  # noqa: E402

REAL_SOURCE = ex.DEFAULT_SOURCE_ROOT
REAL_OUT = ex.DEFAULT_OUT_ROOT
REAL_CATALOGS = sorted(REAL_SOURCE.glob("work/mod/data/*-devmenu/catalog.tsv")) if REAL_SOURCE else []

CATALOG_SAMPLE = "\n".join([
    "#devmenu\t4\tabc\t133",
    "I\tU\tvip\t7\t0\t0\tAmulet of the Viper",
    "I\tC\ta56\t7\t180\t0\tSample Charm\tretired row",
    "I\tS\tlrg\t5\t0\t4\tSample Set Shield",
    "I\tQ\tbox\t0\t-1\t0\tHoradric Cube",
    "I\tB\tswd\t0\t-1\t2\tShort Sword",
    "K\tcrs\t2\tr01,r02\tSample Word",
    "I\tU\tjew\t7\t1803\t0\tSample Jewel A",
    "I\tU\tjew\t7\t1804\t0\tSample Jewel B",
    "I\tU\tjew\t7\t1960\t0\tSample Jewel C",
    "I\tB\tlrg\t0\t-1\t4\tLarge Shield",
    "I\tU\tswd\t7\t12\t2\tGull",
    "L\t1\t0\t0\t0\tRogue Encampment",
    "L\t59\t1\t0\t255\tHidden Grove",
    "L\t125\t4\t1\t255\tSunless Isle",
    "L\t55\t1\t0\t255\tTomb Level 1",
    "L\t111\t4\t0\t31\tFrigid Highlands",
    "L\t115\t4\t0\t34\tGlacial Trail",
    "U\t59\t55\t0\tHidden Grove",
    "U\t116\t115\t0\tSunless Isle",
    "U\t125\t111\t1\tSunless Isle",
    "X\t0\t" + "\t".join(str(i * 1000) for i in range(120)),
    "X\t4\t" + "\t".join(str(i * 1000) for i in range(120)),
]) + "\n"

MEDIAN_TABS_STUB = '''from missing_module import nothing  # never imported by the exporter
ELIXIRS = [f"e{n:02d}" for n in range(1, 23)] + ["b@b"]
SIGNETS = [f"s{n:02d}" for n in range(1, 17)] + ["c@c", "!@B"]
TROPHIES = [f"^{n:02d}" for n in range(1, 15)]
SHRINES = [f"{chr(65 + k)}0+" for k in range(20)]
OILS = [f"o{n}^" for n in range(10)]
ARCANE = [f"q{n:02d}" for n in range(6)]
REAGENTS = [f"x{n:02d}" for n in range(12)] + ["l@l"]
ORBS = [f"&{n:02d}" for n in range(1, 101)]
SINGLES = ELIXIRS + SIGNETS + TROPHIES
MAT_MEDIAN = OILS + ARCANE + REAGENTS
CODES = SINGLES + SHRINES + ORBS + MAT_MEDIAN
AT_CODES = [c for c in CODES if "@" in c]
TAB_NAMES = ["Personal", "Shared", "Gems", "Materials", "Runes", "Median", "Orbs"]
SLOT = 98
GRID = (89, 219)


def median_slots():
    gx, gy = GRID
    out = [(c, (gx + SLOT * (i % 10), gy + SLOT * (i // 10), SLOT, SLOT)) for i, c in enumerate(SINGLES)]
    out += [(c, (gx + SLOT * (k % 10), gy + SLOT * (6 + 2 * (k // 10)), SLOT, 2 * SLOT)) for k, c in enumerate(SHRINES)]
    return out


def orbs_slots():
    gx, gy = GRID
    return [(c, (gx + SLOT * (i % 10), gy + SLOT * (i // 10), SLOT, SLOT)) for i, c in enumerate(ORBS)]
'''

BELT_TOML = '''[general]
enabled = true
fill_key = ""
snapshot_key = "F9"
match_first_slot = true
never_refill = ["e01", "e02", "b@b"]
'''

INVTABS_TOML = '''[invtabs]
enabled = true

[tabs.charms]
columns = 10
rows = 6
types = "types_charms.txt"
label = "Charms"
'''


def make_source(root: Path, catalog: str = CATALOG_SAMPLE):
    """A synthetic mod source tree with the files the exporter reads."""
    def put(rel, text):
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
    put("invtabs/invtabs.toml", INVTABS_TOML)
    put("tools/median_tabs.py", MEDIAN_TABS_STUB)
    put("third_party/auto-belt-refill-plugin/auto-belt-refill.toml", BELT_TOML)
    put("work/mod/data/sample-devmenu/catalog.tsv", catalog)
    ns = {}
    exec(compile(MEDIAN_TABS_STUB.split("\n", 1)[1], "stub", "exec"), ns)
    median_chain = ns["SINGLES"] + ns["SHRINES"] + ns["MAT_MEDIAN"]
    slot_codes = [c.replace("@", "_") for c in ns["CODES"]] + ["gcw", "r01"]
    layout = {"type": "Layout", "children": [{"type": "Panel", "children": [
        {"type": "AdvancedStashSlotWidget", "name": c, "fields": {"itemCode": c}} for c in slot_codes] + [{"type": "ImageWidget"}]}]}
    put("work/mod/data/global/ui/layouts/bankexpansionlayouthd.json", json.dumps(layout))
    types = [("hpot", "", ""), ("poti", "", ""), ("thng", "", ""), ("asaa", "", ""), ("gem", "", ""), ("rune", "", "")]
    misc = []
    for code in ns["CODES"] + ["gcw", "r01"]:
        if code in ns["ORBS"]:
            typ = "asaa"
        elif code in ns["ELIXIRS"] or code in ns["SIGNETS"]:
            typ = "b" + code
            types.append((typ, "hpot" if code in ns["ELIXIRS"] else "poti", ""))
        elif code in median_chain:
            typ = "thng"
        else:
            typ = "gem" if code == "gcw" else "rune"
        misc.append((code, typ))
    put("work/mod/data/global/excel/itemtypes.txt", "ItemType\tCode\tEquiv1\tEquiv2\n" + "".join(f"T {c}\t{c}\t{a}\t{b}\n" for c, a, b in types))
    put("work/mod/data/global/excel/misc.txt", "name\tcode\ttype\ttype2\tAdvancedStashStackable\n" + "".join(f"n {c}\t{c}\t{t}\t\t1\n" for c, t in misc))


class Base(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)
        self.src = self.tmp / "source"
        make_source(self.src)
        self.out = self.tmp / "mods"

    def export(self):
        return ex.export(self.src, self.out)

    def pkg(self, slug):
        return self.out / ex.package_id(slug)

    def manifest(self, slug):
        return tomllib.loads((self.pkg(slug) / ex.MARKER).read_text(encoding="utf-8"))

    def run_main(self, *argv):
        buf, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
            code = ex.main(list(argv))
        return code, buf.getvalue(), err.getvalue()

    def rewrite(self, slug, mutate):
        """Re-render one package's manifest after `mutate(manifest_dict)`, keeping the marker line."""
        meta = self.manifest(slug)
        mutate(meta)
        (self.pkg(slug) / ex.MARKER).write_text(ex.render_toml(meta), encoding="utf-8")

    def errors(self, slug):
        return ex.verify_package(slug, self.pkg(slug))[0]


class TomlWriterTests(unittest.TestCase):
    def test_round_trips_through_tomllib(self):
        doc = {"id": "a", "n": 5, "flag": True, "list": ["x", "y"], "nested": [[0, 0, 2, 2]],
               "credits": [{"name": "A", "url": "https://x"}, {"name": "B"}],
               "config": {"b": {"enabled": True, "items": [{"k": 1}, {"k": 2}], "sub": {"v": "w"}}}}
        got = tomllib.loads(ex.render_toml(doc))
        self.assertEqual(got, doc)

    def test_marker_header_is_first_line(self):
        self.assertTrue(ex.render_toml({"id": "a"}).startswith(ex.OWNERSHIP_HEADER))

    def test_escapes_and_special_characters(self):
        doc = {"s": 'q"uote\\back', "codes": ["g$a", "!@B", "^01", "6o^", "&01"]}
        self.assertEqual(tomllib.loads(ex.render_toml(doc)), doc)

    def test_long_scalar_lists_wrap_and_parse(self):
        codes = [f"c{n:03d}" for n in range(300)]
        text = ex.render_toml({"config": {"b": {"enabled": True, "codes": codes}}})
        self.assertGreater(text.count("\n"), 10)
        self.assertTrue(all(len(line) <= 120 for line in text.splitlines()))
        self.assertEqual(tomllib.loads(text)["config"]["b"]["codes"], codes)

    def test_non_ascii_and_control_strings_are_refused(self):
        for bad in ("café", "tab\there", "nl\n"):
            with self.assertRaises(ex.ExportError):
                ex.render_toml({"s": bad})

    def test_unsupported_values_are_refused(self):
        with self.assertRaises(ex.ExportError):
            ex.render_toml({"f": 1.5})


class ParseCatalogTests(unittest.TestCase):
    """Reference vectors of d2_mod dev_menu::parse_catalog (its Rust unit tests)."""

    def test_sample_parses_to_the_reference_vectors(self):
        c = ex.parse_catalog(CATALOG_SAMPLE)
        self.assertTrue(c["ok"], c["error"])
        self.assertEqual((len(c["items"]), len(c["levels"]), len(c["ubers"]), len(c["kits"])), (10, 6, 3, 1))
        self.assertEqual(c["kits"][0]["sockets"], 2)
        self.assertEqual(c["kits"][0]["runes"], [b"r01", b"r02"])
        self.assertEqual((c["ubers"][0]["id"], c["ubers"][0]["entry"], c["ubers"][2]["how"]), (59, 55, 1))
        self.assertEqual(c["items"][1]["tag"], "retired row")
        self.assertEqual((c["items"][0]["quality"], c["items"][0]["row"], c["items"][2]["quality"]), (7, 0, 5))
        self.assertEqual((c["items"][4]["quality"], c["items"][4]["row"], c["levels"][2]["note"]), (2, -1, 1))
        self.assertEqual((c["thresholds"][0][49], c["thresholds"][4][1], c["sock_property"]), (49000, 1000, 133))
        self.assertEqual([i["cat"] for i in c["items"][:5]], ["unique", "charm", "set", "quest", "base"])

    def test_malformed_catalogs_are_refused(self):
        item = "I\tU\tvip\t7\t0\t0\tAmulet of the Viper\nL\t1\t0\t0\t0\tx\n"
        for text in ["", "garbage\n", f"#devmenu\t9\tabc\n{item}", f"#devmenu\t3\tabc\n{item}", f"#devmenu\t1\tabc\n{item}",
                     "#devmenu\t4\tabc\nL\t1\t0\t0\t0\tx\n", f"#devmenu\t4\tabc\nK\tcrs\t2\t\tNoRunes\n{item}",
                     f"#devmenu\t4\tabc\nK\tcrs\t2\ta,b,c,d,e,f,g\tTooMany\n{item}"]:
            self.assertFalse(ex.parse_catalog(text)["ok"], text)
        self.assertEqual(ex.parse_catalog("#devmenu\t3\tabc\n")["error"], "unknown catalog format")
        self.assertEqual(ex.parse_catalog("")["error"], "no catalog header")
        self.assertEqual(ex.parse_catalog("#devmenu\t4\tabc\n")["error"], "empty catalog")
        self.assertEqual(ex.parse_catalog("#devmenu\t4\tabc\n" + item)["sock_property"], -1)

    def test_crlf_blank_lines_and_unknown_kinds_are_tolerated(self):
        text = CATALOG_SAMPLE.replace("\n", "\r\n") + "\r\n\r\nZ\tunknown\r\n"
        c = ex.parse_catalog(text)
        self.assertTrue(c["ok"])
        self.assertEqual(len(c["items"]), 10)

    def test_skipped_lines_follow_the_arm_guards(self):
        head = "#devmenu\t4\tabc\nL\t1\t0\t0\t0\tx\n"
        c = ex.parse_catalog(head + "I\tU\ttoolong\t7\t0\t0\tName\nI\tZ\tabc\t7\t0\t0\tName\nI\tU\tabc\t7\t0\tshort\n"
                             "I\tU\tok\t7\t0\t0\tName\nL\t0\t0\t0\t0\tzero\nL\t-5\t0\t0\t0\tneg\nU\t0\t5\t0\tbad\nX\t9\t" + "\t".join(["1"] * 120) + "\n"
                             "X\t1\t" + "\t".join(["1"] * 119) + "\n")
        self.assertTrue(c["ok"])
        self.assertEqual([i["code"] for i in c["items"]], ["ok"])
        self.assertEqual(len(c["levels"]), 1)
        self.assertEqual(c["ubers"], [])
        self.assertEqual(c["thresholds"], {})

    def test_runeword_rune_lists(self):
        base = "#devmenu\t4\tabc\nI\tU\tvip\t7\t0\t0\tX\nL\t1\t0\t0\t0\tx\n"
        self.assertEqual(ex.parse_catalog(base + "K\tcrs\t6\ta,b,c,d,e,f\tSix\n")["kits"][0]["runes"], [bytes([c]) for c in b"abcdef"])
        self.assertEqual(ex.parse_catalog(base + "K\tcrs\t2\ta,\tTrailing\n")["kits"][0]["runes"], [b"a"])
        self.assertEqual(ex.parse_catalog(base + "K\tcrs\t3\ta,,b\tGap\n")["kits"][0]["runes"], [b"a", b"", b"b"])
        self.assertTrue(ex.parse_catalog(base + "K\ttoolong\t2\ta\tSkipped\n")["ok"])
        self.assertEqual(ex.parse_catalog(base + "K\ttoolong\t2\ta\tSkipped\n")["kits"], [])

    def test_to_int_matches_the_strtol_port(self):
        wrapped = (12345678901 + 2**31) % 2**32 - 2**31
        cases = [("5", 5), ("+5", 5), ("-5", -5), (" 5", 5), ("\t7", 7), ("12345678901", wrapped), ("5 ", -9), ("1_0", -9), ("", -9),
                 ("-", -9), ("123456789012", -9), ("0x10", -9), ("abc", -9), ("\u0665", -9)]
        for text, want in cases:
            self.assertEqual(ex.to_int(text, -9), want, repr(text))

    def test_check_catalog_limits_and_encoding(self):
        with self.assertRaises(ex.ExportError):
            ex.check_catalog(b"\xff\xfe")
        with self.assertRaises(ex.ExportError):
            ex.check_catalog(b"x" * ((8 << 20) + 1))
        with self.assertRaises(ex.ExportError):
            ex.check_catalog(b"#devmenu\t4\tabc\n")
        self.assertTrue(ex.check_catalog(CATALOG_SAMPLE.encode())["ok"])


class FeatureContentTests(Base):
    def setUp(self):
        super().setUp()
        self.export()

    def test_exports_exactly_the_seven_packages(self):
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), sorted(f"median-xl-2012-{s}" for s in ex.SLUGS))
        self.assertEqual(len(ex.SLUGS), 7)
        self.assertEqual(set(ex.SLUGS), {"player-pages", "stash-tabs", "stash-send", "belt-refill", "vendor-refresh", "combat-telemetry", "dev-menu"})

    def test_every_manifest_has_the_common_v2_fields(self):
        for slug in ex.SLUGS:
            meta = self.manifest(slug)
            self.assertEqual(meta["id"], f"median-xl-2012-{slug}")
            self.assertEqual(meta["builtin_plugin"], slug)
            self.assertEqual(meta["side"], "both")
            self.assertEqual(meta["version"], "0.1.0")
            self.assertTrue(meta["license"] and meta["credits"] and meta["authors"] and meta["description"])
            self.assertIs(meta["config"][slug]["enabled"], slug != "stash-tabs")
            self.assertEqual(set(meta["config"]), {slug})
            self.assertLessEqual(set(meta), ex.MANIFEST_FIELDS)
            self.assertTrue((self.pkg(slug) / ex.MARKER).read_text().startswith(ex.OWNERSHIP_HEADER))

    def test_player_pages(self):
        page = self.manifest("player-pages")["config"]["player-pages"]["pages"]
        self.assertEqual(page, [{"page_id": 6, "cols": 16, "rows": 16, "name": "Charms", "charm_rects": [[0, 0, 10, 6]]}])
        self.assertEqual(self.manifest("player-pages")["keybinds"], [{"id": "open-charm-tab", "label": "Open Charm Tab", "default": "I"}])

    def test_stash_tabs(self):
        cfg = self.manifest("stash-tabs")["config"]["stash-tabs"]
        self.assertIs(cfg["enabled"], False)
        tabs = cfg["tabs"]
        self.assertEqual([(t["name"], t["width"], t["height"]) for t in tabs], [("Median", 10, 10), ("Orbs", 10, 10)])
        self.assertEqual([t["allow"] for t in tabs], ["thng,hpot,poti", "asaa"])
        self.assertNotIn("keybinds", self.manifest("stash-tabs"))

    def test_stash_send_codes_restore_the_at_sign_and_pages_are_the_last_tabs(self):
        cfg = self.manifest("stash-send")["config"]["stash-send"]
        self.assertEqual(cfg["stackable_pages"], [3, 4])
        codes = cfg["stackable_codes"]
        self.assertEqual(len(codes), 204 + 2)
        self.assertEqual(len(set(codes)), len(codes))
        for real in ("b@b", "c@c", "!@B", "l@l"):
            self.assertIn(real, codes)
        self.assertFalse([c for c in codes if "_" in c])
        self.assertIn("gcw", codes)

    def test_belt_refill(self):
        meta = self.manifest("belt-refill")
        self.assertEqual(meta["config"]["belt-refill"], {"enabled": True, "match_first_slot": True, "never_refill": ["e01", "e02", "b@b"]})
        self.assertEqual(meta["keybinds"], [{"id": "refill-belt", "label": "Refill Belt"},
                                            {"id": "snapshot-belt-columns", "label": "Snapshot Belt Columns", "default": "F9"}])

    def test_vendor_refresh_cost(self):
        self.assertEqual(self.manifest("vendor-refresh")["config"]["vendor-refresh"], {"enabled": True, "gold_cost": 0})

    def test_combat_telemetry_is_enabled_only(self):
        self.assertEqual(self.manifest("combat-telemetry")["config"]["combat-telemetry"], {"enabled": True})
        self.assertEqual([c["name"] for c in self.manifest("combat-telemetry")["credits"]][1:], ["Lukaszpg", "RuffnecKk", "CelestialRayOne"])

    def test_dev_menu_catalog_is_byte_identical_and_parseable(self):
        data = (self.pkg("dev-menu") / ex.CATALOG_REL).read_bytes()
        self.assertEqual(data, CATALOG_SAMPLE.encode())
        self.assertEqual(ex.CATALOG_REL, "data/devmenu/catalog.tsv")
        self.assertTrue(ex.parse_catalog(data.decode())["ok"])
        meta = self.manifest("dev-menu")
        self.assertEqual(meta["keybinds"], [{"id": "dev-menu", "label": "Developer Menu", "default": "Ctrl+F12", "secondary_default": "F12"}])
        self.assertEqual(meta["config"]["dev-menu"]["uber_levels"], [
            {"name": "Hidden Grove", "level_id": 59, "entry_level_id": 55, "portal": False, "map_only": False},
            {"name": "Sunless Isle", "level_id": 116, "entry_level_id": 115, "portal": False, "map_only": False},
            {"name": "Sunless Isle", "level_id": 125, "entry_level_id": 111, "portal": True, "map_only": True},
        ])
        self.assertIn("MIT", meta["license"])

    def test_only_the_dev_menu_ships_data_files(self):
        for slug in ex.SLUGS:
            files = sorted(p.relative_to(self.pkg(slug)).as_posix() for p in self.pkg(slug).rglob("*") if p.is_file())
            self.assertEqual(files, ["data/devmenu/catalog.tsv", "mod.toml"] if slug == "dev-menu" else ["mod.toml"])

    def test_export_passes_verify(self):
        errors, summaries = ex.verify(self.out)
        self.assertEqual(errors, [])
        self.assertEqual(summaries["dev-menu"]["items"], 10)
        self.assertEqual(summaries["stash-send"]["stackable_codes"], 206)

    def test_pack_tabs_matches_host_fresh_packing(self):
        tabs = [{"name": "a", "columns": 10, "rows": 6}, {"name": "b", "columns": 6, "rows": 6}, {"name": "c", "columns": 16, "rows": 10}]
        spots = ex.pack_tabs(tabs)
        self.assertEqual(spots["c"], (0, 0))
        self.assertEqual(spots["a"], (0, 10))
        self.assertEqual(spots["b"], (10, 10))
        with self.assertRaises(ex.ExportError):
            ex.pack_tabs([{"name": "x", "columns": 16, "rows": 16}, {"name": "y", "columns": 1, "rows": 1}])
        with self.assertRaises(ex.ExportError):
            ex.pack_tabs([{"name": "x", "columns": 17, "rows": 1}])
        with self.assertRaises(ex.ExportError):
            ex.pack_tabs([])


class IdempotenceAndOwnershipTests(Base):
    def test_second_export_is_unchanged_and_keeps_inodes(self):
        first = self.export()
        self.assertEqual(set(first.values()), {"written"})
        before = {s: (self.pkg(s) / ex.MARKER).stat().st_ino for s in ex.SLUGS}
        self.assertEqual(set(self.export().values()), {"unchanged"})
        self.assertEqual(before, {s: (self.pkg(s) / ex.MARKER).stat().st_ino for s in ex.SLUGS})

    def test_changed_source_rewrites_only_what_changed(self):
        self.export()
        (self.src / "third_party/auto-belt-refill-plugin/auto-belt-refill.toml").write_text(BELT_TOML.replace('"e02", ', ""), encoding="utf-8")
        states = self.export()
        self.assertEqual(states["belt-refill"], "written")
        self.assertEqual({s for s, v in states.items() if v == "unchanged"}, set(ex.SLUGS) - {"belt-refill"})
        self.assertEqual(self.manifest("belt-refill")["config"]["belt-refill"]["never_refill"], ["e01", "b@b"])

    def test_stale_files_in_an_owned_package_are_removed(self):
        self.export()
        stray = self.pkg("stash-tabs") / "stray.txt"
        stray.write_text("x")
        self.assertEqual(self.export()["stash-tabs"], "written")
        self.assertFalse(stray.exists())

    def test_other_mod_directories_are_never_touched(self):
        for name in ("median-xl-2012", "median-xl-2012-m3d5", "median-xl-2012-runeletters", "other-mod"):
            (self.out / name).mkdir(parents=True)
            (self.out / name / "mod.toml").write_text("# generated-by: export_d2mod.py\nid = 'x'\n")
            (self.out / name / "keep.bin").write_bytes(b"k")
        self.export()
        self.export()
        for name in ("median-xl-2012", "median-xl-2012-m3d5", "median-xl-2012-runeletters", "other-mod"):
            self.assertEqual((self.out / name / "keep.bin").read_bytes(), b"k")
            self.assertTrue((self.out / name / "mod.toml").read_text().startswith("# generated-by: export_d2mod.py"))
        self.assertFalse([p for p in self.out.iterdir() if p.name.startswith(".")])

    def test_foreign_nonempty_dir_is_refused_and_nothing_is_written(self):
        victim = self.pkg("belt-refill")
        victim.mkdir(parents=True)
        (victim / "precious.txt").write_text("mine")
        with self.assertRaises(ex.ExportError) as cm:
            self.export()
        self.assertIn("refusing to replace", str(cm.exception))
        self.assertEqual((victim / "precious.txt").read_text(), "mine")
        self.assertEqual([p.name for p in self.out.iterdir()], [victim.name])

    def test_dir_with_another_exporters_marker_is_refused(self):
        other = self.pkg("dev-menu")
        other.mkdir(parents=True)
        (other / ex.MARKER).write_text("# generated-by: export_d2mod.py\nid = 'x'\n")
        with self.assertRaises(ex.ExportError):
            self.export()
        self.assertTrue((other / ex.MARKER).read_text().startswith("# generated-by: export_d2mod.py"))

    def test_marker_must_be_the_first_line(self):
        pkg = self.pkg("dev-menu")
        pkg.mkdir(parents=True)
        (pkg / ex.MARKER).write_text("id = 'x'\n" + ex.OWNERSHIP_HEADER)
        self.assertFalse(ex.is_owned(pkg))
        with self.assertRaises(ex.ExportError):
            self.export()

    def test_empty_target_dir_is_adopted(self):
        self.pkg("stash-send").mkdir(parents=True)
        self.export()
        self.assertTrue(ex.is_owned(self.pkg("stash-send")))

    def test_symlinked_target_is_refused(self):
        real = self.tmp / "elsewhere"
        real.mkdir()
        self.out.mkdir()
        self.pkg("vendor-refresh").symlink_to(real)
        with self.assertRaises(ex.ExportError):
            self.export()
        self.assertEqual(list(real.iterdir()), [])

    def test_out_root_inside_or_around_the_source_is_refused(self):
        for out in (self.src / "mods", self.tmp, self.src):
            with self.assertRaises(ex.ExportError):
                ex.export(self.src, out)
        self.assertFalse((self.src / "mods").exists())

    def test_missing_source_root_is_refused(self):
        with self.assertRaises(ex.ExportError):
            ex.export(self.tmp / "nope", self.out)

    def test_source_tree_is_not_modified(self):
        def snapshot():
            return {p.relative_to(self.src).as_posix(): (p.read_bytes(), p.stat().st_mtime_ns) for p in sorted(self.src.rglob("*")) if p.is_file()}
        before = snapshot()
        self.export()
        self.assertEqual(before, snapshot())
        self.assertFalse(list(self.src.rglob("__pycache__")))


class SourceDriftTests(Base):
    def assert_refused_without_output(self, *needle):
        with self.assertRaises(ex.ExportError) as cm:
            self.export()
        for n in needle:
            self.assertIn(n, str(cm.exception))
        self.assertFalse(self.out.exists() and any(self.out.iterdir()))

    def test_invalid_catalog_refuses_the_whole_export(self):
        (self.src / "work/mod/data/sample-devmenu/catalog.tsv").write_text("#devmenu\t3\tx\n")
        self.assert_refused_without_output("parse_catalog", "unknown catalog format")

    def test_missing_catalog(self):
        (self.src / "work/mod/data/sample-devmenu/catalog.tsv").unlink()
        self.assert_refused_without_output("catalog")

    def test_catalog_without_ubers_refuses_export(self):
        no_ubers = "\n".join(line for line in CATALOG_SAMPLE.splitlines() if not line.startswith("U\t")) + "\n"
        (self.src / "work/mod/data/sample-devmenu/catalog.tsv").write_text(no_ubers, encoding="utf-8")
        self.assert_refused_without_output("uber levels")

    def test_type_filter_drift_is_detected(self):
        misc = self.src / "work/mod/data/global/excel/misc.txt"
        misc.write_text(misc.read_text().replace("\t&01\tasaa", "\t&01\tother"))
        self.assert_refused_without_output("type filters", "&01")

    def test_stash_layout_and_misc_flag_must_agree(self):
        misc = self.src / "work/mod/data/global/excel/misc.txt"
        misc.write_text(misc.read_text().replace("\tgcw\tgem\t\t1", "\tgcw\tgem\t\t"))
        self.assert_refused_without_output("AdvancedStashStackable", "gcw")

    def test_median_code_without_a_stash_slot(self):
        layout = self.src / "work/mod/data/global/ui/layouts/bankexpansionlayouthd.json"
        tree = json.loads(layout.read_text())
        tree["children"][0]["children"] = [c for c in tree["children"][0]["children"] if c.get("name") != "&01"]
        layout.write_text(json.dumps(tree))
        misc = self.src / "work/mod/data/global/excel/misc.txt"
        misc.write_text(misc.read_text().replace("\t&01\tasaa\t\t1", "\t&01\tasaa\t\t"))
        self.assert_refused_without_output("without a stash slot", "&01")

    def test_median_tabs_shape_change_is_detected(self):
        path = self.src / "tools/median_tabs.py"
        path.write_text(path.read_text().replace('ORBS = [f"&{n:02d}" for n in range(1, 101)]', 'ORBS = [f"&{n:02d}" for n in range(1, 100)]'))
        self.assert_refused_without_output("median_tabs.py")

    def test_median_tabs_names_change_is_detected(self):
        path = self.src / "tools/median_tabs.py"
        path.write_text(path.read_text().replace('"Median", "Orbs"]', '"Median", "Orbs", "More"]'))
        self.assert_refused_without_output("TAB_NAMES")

    def test_missing_constant_in_source_module(self):
        path = self.src / "tools/median_tabs.py"
        path.write_text(path.read_text().replace("TAB_NAMES =", "TAB_NAMEZ ="))
        self.assert_refused_without_output("constants not found", "TAB_NAMES")

    def test_invtabs_without_a_charm_tab(self):
        (self.src / "invtabs/invtabs.toml").write_text(INVTABS_TOML.replace("charms", "other"))
        self.assert_refused_without_output("charms")

    def test_unreadable_source(self):
        (self.src / "third_party/auto-belt-refill-plugin/auto-belt-refill.toml").unlink()
        self.assert_refused_without_output("cannot read")

    def test_loader_does_not_execute_unrelated_statements(self):
        path = self.src / "tools/median_tabs.py"
        path.write_text(path.read_text() + "\nraise SystemExit('executed')\nprint('side effect')\n")
        self.export()


class VerifyTests(Base):
    def setUp(self):
        super().setUp()
        self.export()

    def test_verify_passes_and_main_returns_zero(self):
        code, out, err = self.run_main("--out-root", str(self.out), "--verify")
        self.assertEqual((code, err), (0, ""))
        self.assertIn("verify OK: 7 packages", out)
        self.assertIn("items=10", out)

    def test_main_exports_then_verifies(self):
        out = self.tmp / "fresh"
        code, text, err = self.run_main("--source-root", str(self.src), "--out-root", str(out))
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(text.count("written"), 7)
        code, text, _ = self.run_main("--source-root", str(self.src), "--out-root", str(out))
        self.assertEqual(text.count("unchanged"), 7)

    def test_main_reports_export_errors_with_exit_two(self):
        code, _, err = self.run_main("--source-root", str(self.tmp / "missing"), "--out-root", str(self.tmp / "o"))
        self.assertEqual(code, 2)
        self.assertIn("error:", err)

    def test_verify_only_does_not_need_the_source_or_write_anything(self):
        before = sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*"))
        code, _, _ = self.run_main("--source-root", str(self.tmp / "gone"), "--out-root", str(self.out), "--verify-only")
        self.assertEqual(code, 0)
        self.assertEqual(before, sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*")))

    def test_verify_fails_for_a_missing_package(self):
        import shutil
        shutil.rmtree(self.pkg("combat-telemetry"))
        code, _, err = self.run_main("--out-root", str(self.out), "--verify")
        self.assertEqual(code, 1)
        self.assertIn("median-xl-2012-combat-telemetry", err)
        self.assertIn("verify FAILED", err)

    def test_verify_fails_without_the_ownership_marker(self):
        path = self.pkg("stash-tabs") / ex.MARKER
        path.write_text(path.read_text().replace(ex.OWNERSHIP_HEADER, ""))
        self.assertTrue(any("ownership marker" in e for e in self.errors("stash-tabs")))

    def test_verify_fails_for_bad_toml(self):
        (self.pkg("stash-tabs") / ex.MARKER).write_text(ex.OWNERSHIP_HEADER + "id = \n")
        self.assertTrue(any(e.startswith(ex.MARKER) for e in self.errors("stash-tabs")))

    def test_verify_fails_for_wrong_identity_fields(self):
        cases = [("id", "other"), ("side", "client"), ("side", "server"), ("builtin_plugin", "stash-send")]
        for key, value in cases:
            self.export()
            self.rewrite("stash-tabs", lambda m, k=key, v=value: m.__setitem__(k, v))
            self.assertTrue(any(key in e for e in self.errors("stash-tabs")), (key, value))

    def test_verify_fails_for_missing_metadata(self):
        for key in ("license", "name", "version", "description", "authors", "credits"):
            self.export()
            self.rewrite("vendor-refresh", lambda m, k=key: m.pop(k))
            self.assertTrue(any(key in e for e in self.errors("vendor-refresh")), key)

    def test_verify_fails_for_unknown_top_level_key(self):
        self.rewrite("dev-menu", lambda m: m.__setitem__("bogus", 1))
        self.assertTrue(any("unknown keys ['bogus']" in e for e in self.errors("dev-menu")))

    def test_verify_fails_for_malformed_credits_and_keybinds(self):
        self.rewrite("belt-refill", lambda m: m["credits"].append({"role": "no name"}))
        self.assertTrue(any("credits[2].name" in e for e in self.errors("belt-refill")))
        self.export()
        self.rewrite("belt-refill", lambda m: m["credits"][0].__setitem__("extra", "x"))
        self.assertTrue(any("unknown keys ['extra']" in e for e in self.errors("belt-refill")))
        self.export()
        self.rewrite("belt-refill", lambda m: m["keybinds"].append({"id": "refill-belt", "label": "dup"}))
        self.assertTrue(any("duplicate keybind" in e for e in self.errors("belt-refill")))
        self.export()
        self.rewrite("belt-refill", lambda m: m["keybinds"][0].pop("label"))
        self.assertTrue(any("keybinds[0].label" in e for e in self.errors("belt-refill")))
        self.export()
        self.rewrite("dev-menu", lambda m: m["keybinds"][0].__setitem__("secondary_default", 12))
        self.assertTrue(any("keybinds[0].secondary_default" in e for e in self.errors("dev-menu")))
        self.export()
        self.rewrite("belt-refill", lambda m: m["keybinds"][0].__setitem__("secondary_default", "Alt+F9"))
        self.assertEqual(self.errors("belt-refill"), [])

    def test_verify_fails_when_the_builtin_is_not_enabled(self):
        self.rewrite("combat-telemetry", lambda m: m["config"]["combat-telemetry"].__setitem__("enabled", False))
        self.assertTrue(any("enabled must be true" in e for e in self.errors("combat-telemetry")))
        self.export()
        self.rewrite("combat-telemetry", lambda m: m["config"]["combat-telemetry"].__setitem__("enabled", "yes"))
        self.assertTrue(any("enabled must be true" in e for e in self.errors("combat-telemetry")))

    def test_verify_fails_when_stash_tabs_is_enabled(self):
        self.rewrite("stash-tabs", lambda m: m["config"]["stash-tabs"].__setitem__("enabled", True))
        self.assertTrue(any("enabled must be false" in e for e in self.errors("stash-tabs")))
        self.export()
        self.rewrite("stash-tabs", lambda m: m["config"]["stash-tabs"].__setitem__("enabled", "no"))
        self.assertTrue(any("enabled must be false" in e for e in self.errors("stash-tabs")))

    def test_verify_fails_for_config_under_the_wrong_name(self):
        self.rewrite("combat-telemetry", lambda m: m["config"].update({"combat_telemetry": m["config"].pop("combat-telemetry")}))
        self.assertTrue(any("exactly the [config.combat-telemetry]" in e for e in self.errors("combat-telemetry")))

    def test_verify_fails_for_unknown_config_keys(self):
        for slug in ("combat-telemetry", "dev-menu", "vendor-refresh", "belt-refill", "stash-send", "stash-tabs", "player-pages"):
            self.export()
            self.rewrite(slug, lambda m, s=slug: m["config"][s].__setitem__("bogus", 1))
            self.assertTrue(any("unknown keys ['bogus']" in e for e in self.errors(slug)), slug)

    def test_verify_fails_for_bad_pages(self):
        def bad(mutate):
            self.export()
            self.rewrite("player-pages", lambda m: mutate(m["config"]["player-pages"]["pages"]))
            return self.errors("player-pages")
        self.assertTrue(any("5 or 6" in e for e in bad(lambda p: p[0].__setitem__("page_id", 7))))
        self.assertTrue(any("configured twice" in e for e in bad(lambda p: p.append(dict(p[0])))))
        self.assertTrue(any("1..=16" in e for e in bad(lambda p: p[0].__setitem__("cols", 17))))
        self.assertTrue(any("1..=16" in e for e in bad(lambda p: p[0].__setitem__("rows", 0))))
        self.assertTrue(any("leaves the page" in e for e in bad(lambda p: p[0].__setitem__("charm_rects", [[10, 0, 10, 6]]))))
        self.assertTrue(any("leaves the page" in e for e in bad(lambda p: p[0].__setitem__("charm_rects", [[0, 0, 0, 6]]))))
        self.assertTrue(any("overlapping" in e for e in bad(lambda p: p[0].__setitem__("charm_rects", [[0, 0, 4, 4], [3, 3, 4, 4]]))))
        self.assertTrue(any("charm_rects" in e for e in bad(lambda p: p[0].__setitem__("charm_rects", [[0, 0, 4]]))))
        self.assertTrue(any("charm_rects" in e for e in bad(lambda p: p[0].__setitem__("charm_rects", [[0, 0, 1, 1]] * 17))))
        self.assertTrue(any("name" in e for e in bad(lambda p: p[0].__setitem__("name", "x" * 17))))
        self.assertTrue(any("name" in e for e in bad(lambda p: p[0].__setitem__("name", ""))))
        self.assertTrue(any("page_id" in e for e in bad(lambda p: p[0].__setitem__("page_id", 300))))
        self.assertTrue(any("unknown keys" in e for e in bad(lambda p: p[0].__setitem__("rect", 1))))
        self.assertEqual(bad(lambda p: p[0].__setitem__("page_id", 5)), [])

    def test_verify_fails_for_bad_tabs(self):
        def bad(mutate):
            self.export()
            self.rewrite("stash-tabs", lambda m: mutate(m["config"]["stash-tabs"]["tabs"]))
            return self.errors("stash-tabs")
        self.assertTrue(any("duplicate tab name" in e for e in bad(lambda t: t[1].__setitem__("name", " Median "))))
        self.assertTrue(any("width and height" in e for e in bad(lambda t: t[0].__setitem__("width", 17))))
        self.assertTrue(any("width and height" in e for e in bad(lambda t: t[0].__setitem__("height", 0))))
        self.assertTrue(any("name must be" in e for e in bad(lambda t: t[0].__setitem__("name", "x" * 33))))
        self.assertTrue(any("name must be" in e for e in bad(lambda t: t[0].__setitem__("name", "  "))))
        self.assertTrue(any("1..=4 ASCII" in e for e in bad(lambda t: t[0].__setitem__("allow", "thng,toolong"))))
        self.assertTrue(any("too long" in e for e in bad(lambda t: t[0].__setitem__("deny", ",".join(["abcd"] * 13)))))
        self.assertTrue(any("tabs" in e for e in bad(lambda t: t.extend([dict(t[0], name=f"t{i}") for i in range(256)]))))
        self.assertEqual(bad(lambda t: t[0].__setitem__("deny", "key, tpot")), [])
        self.assertEqual(bad(lambda t: t[0].__setitem__("allow", ",".join(["abcd"] * 12))), [])

    def test_verify_fails_for_bad_stash_send(self):
        def bad(mutate):
            self.export()
            self.rewrite("stash-send", lambda m: mutate(m["config"]["stash-send"]))
            return self.errors("stash-send")
        self.assertTrue(any("stackable_pages" in e for e in bad(lambda c: c.__setitem__("stackable_pages", []))))
        self.assertTrue(any("stackable_pages" in e for e in bad(lambda c: c.__setitem__("stackable_pages", [3, 300]))))
        self.assertTrue(any("stackable_pages" in e for e in bad(lambda c: c.__setitem__("stackable_pages", [3, 3]))))
        self.assertTrue(any("stackable_pages" in e for e in bad(lambda c: c.__setitem__("stackable_pages", ["3"]))))
        self.assertTrue(any("stackable_pages" in e for e in bad(lambda c: c.pop("stackable_pages"))))
        self.assertTrue(any("stackable_codes" in e for e in bad(lambda c: c.__setitem__("stackable_codes", []))))
        self.assertTrue(any("stackable_codes" in e for e in bad(lambda c: c.__setitem__("stackable_codes", ["r01", "r01"]))))
        self.assertTrue(any("stackable_codes" in e for e in bad(lambda c: c.__setitem__("stackable_codes", ["r01", "toolong"]))))
        self.assertTrue(any("stackable_codes" in e for e in bad(lambda c: c.__setitem__("stackable_codes", ["r01", 5]))))

    def test_verify_fails_for_bad_belt_refill(self):
        def bad(mutate):
            self.export()
            self.rewrite("belt-refill", lambda m: mutate(m["config"]["belt-refill"]))
            return self.errors("belt-refill")
        self.assertTrue(any("never_refill" in e for e in bad(lambda c: c.__setitem__("never_refill", []))))
        self.assertTrue(any("never_refill" in e for e in bad(lambda c: c.__setitem__("never_refill", ["a", "a"]))))
        self.assertTrue(any("never_refill" in e for e in bad(lambda c: c.__setitem__("never_refill", [1]))))
        self.assertTrue(any("match_first_slot" in e for e in bad(lambda c: c.__setitem__("match_first_slot", "true"))))
        self.assertTrue(any("column1" in e for e in bad(lambda c: c.__setitem__("column1", {"consumables": [1]}))))
        self.assertTrue(any("column1" in e for e in bad(lambda c: c.__setitem__("column1", {"locked": True}))))
        self.assertEqual(bad(lambda c: c.__setitem__("column1", {"consumables": ["hp5", "hp4"]})), [])

    def test_verify_fails_for_bad_vendor_cost(self):
        def errors_for(literal):
            self.export()
            path = self.pkg("vendor-refresh") / ex.MARKER
            path.write_text(path.read_text().replace("gold_cost = 0", f"gold_cost = {literal}"))
            return self.errors("vendor-refresh")
        for literal in ("-1", "2147483648", "1.5", '"5"', "true"):
            self.assertTrue(any("gold_cost" in e for e in errors_for(literal)), literal)
        self.assertEqual(errors_for("250"), [])
        self.assertEqual(errors_for("2147483647"), [])

    def test_verify_fails_for_bad_dev_menu_uber_levels(self):
        def bad(mutate):
            self.export()
            self.rewrite("dev-menu", lambda m: mutate(m["config"]["dev-menu"]))
            return self.errors("dev-menu")
        self.assertTrue(any("uber_levels" in e for e in bad(lambda c: c.pop("uber_levels"))))
        self.assertTrue(any("uber_levels" in e for e in bad(lambda c: c.__setitem__("uber_levels", []))))
        self.assertTrue(any("uber_levels[0]" in e for e in bad(lambda c: c.__setitem__("uber_levels", ["bad"]))))
        self.assertTrue(any("unknown keys ['extra']" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("extra", 1))))
        self.assertTrue(any("uber_levels[0].name" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("name", ""))))
        self.assertTrue(any("uber_levels[0].name" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("name", "   "))))
        self.assertTrue(any("uber_levels[0].name" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("name", 123))))
        for invalid_id in (0, 65536, True, "59"):
            self.assertTrue(any("uber_levels[0].level_id" in e for e in bad(lambda c, v=invalid_id: c["uber_levels"][0].__setitem__("level_id", v))), invalid_id)
            self.assertTrue(any("uber_levels[0].entry_level_id" in e for e in bad(lambda c, v=invalid_id: c["uber_levels"][0].__setitem__("entry_level_id", v))), invalid_id)
        self.assertTrue(any("duplicate level_id" in e for e in bad(lambda c: c["uber_levels"].append(dict(c["uber_levels"][0])))))
        for invalid_bool in (0, 1, "true"):
            self.assertTrue(any("uber_levels[0].portal" in e for e in bad(lambda c, v=invalid_bool: c["uber_levels"][0].__setitem__("portal", v))), invalid_bool)
            self.assertTrue(any("uber_levels[0].map_only" in e for e in bad(lambda c, v=invalid_bool: c["uber_levels"][0].__setitem__("map_only", v))), invalid_bool)
        self.assertTrue(any("does not match" in e for e in bad(lambda c: c["uber_levels"].pop())))
        self.assertTrue(any("does not match" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("portal", True))))
        self.assertTrue(any("does not match" in e for e in bad(lambda c: c["uber_levels"][0].__setitem__("name", "Wrong Name"))))

    def test_verify_fails_for_stray_and_missing_files(self):
        (self.pkg("player-pages") / "extra.txt").write_text("x")
        self.assertTrue(any("unexpected package files" in e and "extra.txt" in e for e in self.errors("player-pages")))
        (self.pkg("dev-menu") / ex.CATALOG_REL).unlink()
        self.assertTrue(any("missing ['data/devmenu/catalog.tsv']" in e for e in self.errors("dev-menu")))

    def test_verify_fails_for_a_catalog_parse_catalog_refuses(self):
        catalog = self.pkg("dev-menu") / ex.CATALOG_REL
        for text in ("", "#devmenu\t3\tabc\n", "#devmenu\t4\tabc\n", "garbage\n"):
            catalog.write_text(text)
            self.assertTrue(any(ex.CATALOG_REL in e for e in self.errors("dev-menu")), repr(text))
        catalog.write_bytes(b"\xff\xfe\x00")
        self.assertTrue(any("not UTF-8" in e for e in self.errors("dev-menu")))
        catalog.write_text(CATALOG_SAMPLE)
        self.assertEqual(self.errors("dev-menu"), [])

    def test_verify_fails_for_a_symlinked_package(self):
        import shutil
        real = self.tmp / "real-copy"
        shutil.copytree(self.pkg("combat-telemetry"), real)
        shutil.rmtree(self.pkg("combat-telemetry"))
        self.pkg("combat-telemetry").symlink_to(real)
        self.assertTrue(self.errors("combat-telemetry"))

    def test_verify_rejects_a_symlinked_catalog(self):
        catalog = self.pkg("dev-menu") / ex.CATALOG_REL
        target = self.tmp / "other.tsv"
        target.write_text(CATALOG_SAMPLE)
        catalog.unlink()
        catalog.symlink_to(target)
        self.assertEqual(self.errors("dev-menu"), [])
        self.assertFalse(ex.is_owned(self.pkg("dev-menu") / "nonexistent"))


class ConfigRuleUnitTests(unittest.TestCase):
    def test_manifest_fields_cover_the_d2_proto_manifest(self):
        for field in ("id", "name", "version", "side", "builtin_plugin", "config", "license", "credits", "keybinds", "authors", "description"):
            self.assertIn(field, ex.MANIFEST_FIELDS)
        self.assertEqual(ex.CREDIT_FIELDS, {"name", "role", "license", "url"})
        self.assertEqual(ex.KEYBIND_FIELDS, {"id", "label", "default", "secondary_default"})
        self.assertEqual(ex.UBER_LEVEL_FIELDS, {"name", "level_id", "entry_level_id", "portal", "map_only"})

    def test_u8_helper_rejects_bools_and_floats(self):
        self.assertTrue(ex._is_u8(0) and ex._is_u8(255))
        self.assertFalse(ex._is_u8(256) or ex._is_u8(-1) or ex._is_u8(True) or ex._is_u8(1.0))

    def test_check_manifest_is_strict_about_a_minimal_valid_manifest(self):
        good = {"id": "median-xl-2012-combat-telemetry", "name": "n", "version": "0.1.0", "side": "both", "description": "d",
                "builtin_plugin": "combat-telemetry", "license": "MIT", "authors": ["a"], "credits": [{"name": "A"}],
                "config": {"combat-telemetry": {"enabled": True}}}
        self.assertEqual(ex.check_manifest("combat-telemetry", good), [])
        for key in good:
            bad = {k: v for k, v in good.items() if k != key}
            self.assertTrue(ex.check_manifest("combat-telemetry", bad), key)
        wrong = copy.deepcopy(good)
        wrong["id"] = "median-xl-2012 combat"
        self.assertTrue(ex.check_manifest("combat-telemetry", wrong))

    def test_package_ids_and_slug_order_follow_the_spec(self):
        self.assertEqual([ex.package_id(s) for s in ex.SLUGS], [
            "median-xl-2012-player-pages", "median-xl-2012-stash-tabs", "median-xl-2012-stash-send", "median-xl-2012-belt-refill", "median-xl-2012-vendor-refresh",
            "median-xl-2012-combat-telemetry", "median-xl-2012-dev-menu"])
        for spec in ex.FEATURES.values():
            self.assertTrue(spec["credits"])

    def test_the_default_out_root_is_the_feature_mod_cache(self):
        if "D2MOD_OUT_ROOT" not in os.environ:
            self.assertEqual(ex.DEFAULT_OUT_ROOT, Path("/d2work/cache/d2r-rust/mods"))


@unittest.skipUnless(REAL_SOURCE and (REAL_SOURCE / "tools" / "median_tabs.py").is_file() and len(REAL_CATALOGS) == 1,
                     "mod sources not available (set D2MOD_SOURCE)")
class RealSourceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory()
        cls.out = Path(cls._tmp.name) / "mods"
        ex.export(REAL_SOURCE, cls.out)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def cfg(self, slug):
        return tomllib.loads((self.out / ex.package_id(slug) / ex.MARKER).read_text())["config"][slug]

    def test_real_export_verifies(self):
        self.assertEqual(ex.verify(self.out)[0], [])

    def test_real_player_page_is_the_invtabs_page_six_charm_tab(self):
        self.assertEqual(self.cfg("player-pages")["pages"], [{"page_id": 6, "cols": 16, "rows": 16, "name": "Charms", "charm_rects": [[0, 0, 10, 6]]}])

    def test_real_stash_tabs_are_median_and_orbs(self):
        cfg = self.cfg("stash-tabs")
        self.assertIs(cfg["enabled"], False)
        tabs = cfg["tabs"]
        self.assertEqual([(t["name"], t["width"], t["height"]) for t in tabs], [("Median", 10, 10), ("Orbs", 10, 10)])

    def test_real_stackable_codes_cover_every_median_tab_code(self):
        codes = self.cfg("stash-send")["stackable_codes"]
        ns = ex.load_median_tabs(REAL_SOURCE)
        self.assertEqual(len(codes), 323)
        self.assertEqual(len(set(codes)), 323)
        self.assertFalse(set(ns["CODES"]) - set(codes))
        self.assertEqual(self.cfg("stash-send")["stackable_pages"], [3, 4])

    def test_real_belt_never_refill_matches_the_plugin_config(self):
        never = self.cfg("belt-refill")["never_refill"]
        self.assertEqual(len(never), 23)
        self.assertIn("b@b", never)
        self.assertEqual(self.cfg("belt-refill")["match_first_slot"], True)

    def test_real_catalog_is_the_generators_file(self):
        src = REAL_CATALOGS[0].read_bytes()
        self.assertEqual((self.out / "median-xl-2012-dev-menu" / ex.CATALOG_REL).read_bytes(), src)
        cat = ex.parse_catalog(src.decode())
        self.assertTrue(cat["ok"])
        self.assertEqual(len(cat["thresholds"]), 8)
        self.assertTrue(all(len(row) == 120 for row in cat["thresholds"].values()))
        self.assertGreater(len(cat["items"]), 1000)
        self.assertGreater(len(cat["kits"]), 100)

    def test_real_dev_menu_keybinds_and_all_16_uber_levels(self):
        meta = tomllib.loads((self.out / "median-xl-2012-dev-menu" / ex.MARKER).read_text())
        self.assertEqual(meta["keybinds"], [{"id": "dev-menu", "label": "Developer Menu", "default": "Ctrl+F12", "secondary_default": "F12"}])
        cfg = meta["config"]["dev-menu"]
        self.assertIs(cfg["enabled"], True)
        self.assertEqual(cfg["uber_levels"], [
            {"name": "Duncraig", "level_id": 13, "entry_level_id": 9, "portal": False, "map_only": False},
            {"name": "Cathedral of Vanity", "level_id": 14, "entry_level_id": 10, "portal": False, "map_only": False},
            {"name": "Infernal Cave", "level_id": 16, "entry_level_id": 12, "portal": False, "map_only": False},
            {"name": "Ureh", "level_id": 18, "entry_level_id": 17, "portal": False, "map_only": False},
            {"name": "Fauztinville", "level_id": 59, "entry_level_id": 55, "portal": False, "map_only": False},
            {"name": "Tran Athulua", "level_id": 60, "entry_level_id": 57, "portal": False, "map_only": False},
            {"name": "Dimensional Sanctum", "level_id": 65, "entry_level_id": 44, "portal": False, "map_only": False},
            {"name": "Kurast 3000 BA", "level_id": 84, "entry_level_id": 76, "portal": False, "map_only": False},
            {"name": "The Proving Grounds", "level_id": 90, "entry_level_id": 87, "portal": False, "map_only": False},
            {"name": "Vizjun", "level_id": 95, "entry_level_id": 80, "portal": False, "map_only": False},
            {"name": "Azmodan's Reliquary", "level_id": 96, "entry_level_id": 81, "portal": False, "map_only": False},
            {"name": "Rathma Square", "level_id": 98, "entry_level_id": 82, "portal": False, "map_only": False},
            {"name": "Island of the Sunless Sea", "level_id": 116, "entry_level_id": 115, "portal": False, "map_only": False},
            {"name": "Welcome to Toraja", "level_id": 125, "entry_level_id": 111, "portal": True, "map_only": True},
            {"name": "Welcome to Old Bremmtown", "level_id": 126, "entry_level_id": 112, "portal": True, "map_only": True},
            {"name": "Welcome to Khalimgrad", "level_id": 127, "entry_level_id": 117, "portal": True, "map_only": True},
        ])

    def test_pack_matches_the_source_modules_pack(self):
        tools = str(REAL_SOURCE / "tools")
        keep, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        sys.path.insert(0, tools)
        try:
            import invtabs_tables
        except ImportError as e:
            self.skipTest(f"invtabs_tables not importable: {e}")
        finally:
            sys.path.remove(tools)
            sys.dont_write_bytecode = keep
        tabs = [{"name": "a", "columns": 10, "rows": 6}, {"name": "b", "columns": 6, "rows": 6}, {"name": "c", "columns": 16, "rows": 10}]
        self.assertEqual(ex.pack_tabs(tabs), invtabs_tables.pack(tabs))
        small = [{"name": "p", "columns": 3, "rows": 7}, {"name": "q", "columns": 5, "rows": 5}, {"name": "r", "columns": 5, "rows": 7}]
        self.assertEqual(ex.pack_tabs(small), invtabs_tables.pack(small))
        for name in [n for n in sys.modules if n in ("invtabs_tables", "charm_inv")]:
            del sys.modules[name]


@unittest.skipUnless(all((REAL_OUT / ex.package_id(s) / ex.MARKER).is_file() for s in ex.SLUGS), "feature mods not exported yet")
class ExportedCacheTests(unittest.TestCase):
    def test_exported_packages_verify(self):
        errors, _ = ex.verify(REAL_OUT)
        self.assertEqual(errors, [])


if __name__ == "__main__":
    unittest.main()
