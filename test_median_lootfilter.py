import contextlib
import io
import json
import os
import tempfile
import tomllib
import unittest
from pathlib import Path

import median_lootfilter as lf

HERE = Path(__file__).resolve().parent
ITEMTYPES = [
    ("Any", ""), ("Rune", "rune", "sock"), ("Gem", "gem", "sock"), ("Amethyst", "gema", "gem"),
    ("Topaz", "gemt", "gem"), ("Jewel", "jewl", "sock"), ("Charm", "char", "misc"),
    ("Reward Charm", "grtz", "char"), ("Potion", "poti", "misc"), ("Healing Potion", "hpot", "poti"),
    ("Mana Potion", "mpot", "poti"), ("Thingy", "thng", ""), ("Affix Crystal", "asaa", ""),
    ("Belt Potion", "zkw", "poti"), ("Gold", "gold", "misc"), ("Armor", "tors", "armo"),
    ("Armor (Sacred)", "qtor", "tors"), ("Sword", "swor", ""), ("Sword (Sacred)", "qswd", "swor"),
]


def tsv(path: Path, header, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = ["\t".join(header)] + ["\t".join(str(c) for c in row) for row in rows]
    path.write_text("\r\n".join(lines) + "\r\n", encoding="utf-8")


def misc_row(code, name, type_, cost="0", spawnable="1"):
    return (name, code, type_, cost, spawnable)


def build_fixture(root: Path, runes=36, extra_misc=(), extra_weapons=(), extra_armor=()):
    excel = root / "data" / "global" / "excel"
    types = []
    for entry in ITEMTYPES:
        name, code = entry[0], entry[1]
        eq1 = entry[2] if len(entry) > 2 else ""
        sockets = "6" if code in ("tors", "qtor", "swor", "qswd") else ""
        types.append((name, code, eq1, "", sockets, "", "", ""))
    tsv(excel / "itemtypes.txt", ["ItemType", "Code", "Equiv1", "Equiv2", "MaxSockets1", "MaxSockets2",
                                  "MaxSockets3", "UICategory"], types)
    misc = [misc_row(f"r{i:02d}", f"Rune {i}", "rune") for i in range(1, runes + 1)]
    for gtype, letter in (("gema", "v"), ("gemt", "y")):
        for grade, label in zip("cfsl p".replace(" ", ""), ("Chipped", "Flawed", "Plain", "Flawless", "Perfect")):
            misc.append(misc_row(f"g{grade}{letter}", f"{label} {gtype}", gtype))
    misc += [
        misc_row("jew", "Jewel", "jewl"), misc_row("cm1", "Small Charm", "char"),
        misc_row("rwc", "Reward Thing", "grtz"), misc_row("cm9", "Charm Large", "hpot", "100"),
        misc_row("zkw", "Signet of Gold", "zkw"), misc_row("zkq", "Greater Signet of Gold", "zkw"),
        misc_row("&73", "Zayl's Soul Orb", "asaa"), misc_row("&99", "Some Crystal", "asaa"),
        misc_row("A0+", "Creepy Shrine (10 Charges)", "thng"), misc_row("A9+", "Creepy Shrine (1 Charge)", "thng"),
        misc_row("B5+", "Quiet Shrine (5 Charges)", "thng"), misc_row("B9+", "Quiet Shrine (3 Charges)", "thng"),
        misc_row("gld", "gold", "gold"),
        misc_row("hpo", "Healing Potion", "hpot", "30", "0"), misc_row("hp1", "Lesser Healing Potion", "hpot", "25"),
        misc_row("hp5", "Greater Healing Potion", "hpot", "400"), misc_row("mp2", "Light Mana Potion", "mpot", "50"),
        misc_row("mp3", "Mana Potion", "mpot", "51"),
    ]
    misc += list(extra_misc)
    tsv(excel / "misc.txt", ["name", "code", "type", "cost", "spawnable"], misc)
    gems = [("Gem", c) for c in sorted({r[1] for r in misc if r[1].startswith("g") and len(r[1]) == 3 and r[2].startswith("gem")})]
    gems += [(f"Rune {i}", f"r{i:02d}") for i in range(1, runes + 1)]
    tsv(excel / "gems.txt", ["name", "code"], gems)
    weapons = [
        ("Sword (Grade 1)", "sw1", "swor", "10", "4", "1"), ("Sword (Sacred)", "sw7", "qswd", "80", "4", "1"),
        ("Long Sword (Sacred)", "sw8", "qswd", "85", "6", "1"), ("Hidden Sword (Sacred)", "sw9", "qswd", "99", "6", "0"),
    ] + list(extra_weapons)
    tsv(excel / "weapons.txt", ["name", "code", "type", "level", "gemsockets", "spawnable"], weapons)
    armor = [
        ("Plate (Grade 2)", "pl2", "tors", "20", "4", "1"), ("Plate (Sacred)", "pl7", "qtor", "90", "6", "1"),
        ("Cap (Sacred)", "cp7", "qtor", "70", "2", "1"),
    ] + list(extra_armor)
    tsv(excel / "armor.txt", ["name", "code", "type", "level", "gemsockets", "spawnable"], armor)
    return root


class Base(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)
        self.src = build_fixture(self.tmp / "src")
        self.out = self.tmp / "out" / "pkg"

    def rules(self, **kw):
        return lf.build_rules(lf.Tables(self.src), **kw)

    def by_code(self, rules, quality=None):
        return {r["when"]["code"]: r for r in rules if "code" in r["when"] and r["when"].get("quality") == quality}

    def run_main(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = lf.main(list(argv))
        return rc, out.getvalue(), err.getvalue()

    def generate(self):
        rc, _, err = self.run_main("--tables", str(self.src), "--out", str(self.out))
        self.assertEqual(rc, 0, err)


class RuleTableTests(Base):
    def test_runes_follow_bands_by_table_order(self):
        by = self.by_code(self.rules())
        self.assertEqual(by["r01"]["color"], "white")
        self.assertNotIn("sound", by["r01"])
        self.assertEqual((by["r17"]["color"], by["r17"]["sound"]), ("orange", "item_rune"))
        self.assertEqual((by["r27"]["color"], by["r27"]["glow"]), ("red", True))
        self.assertEqual((by["r33"]["color"], by["r33"]["glow"]), ("red", True))
        self.assertEqual((by["r34"]["color"], by["r34"]["sound"]), ("purple", "cursor_questdone"))
        self.assertTrue(all(by[f"r{i:02d}"]["show"] is True for i in range(1, 37)))

    def test_only_top_two_grades_of_each_gem_type_get_rules(self):
        by = self.by_code(self.rules())
        for letter in "vy":
            self.assertEqual(by[f"gp{letter}"]["glow"], True)
            self.assertEqual(by[f"gl{letter}"].get("glow"), None)
            for grade in "cfs":
                self.assertNotIn(f"g{grade}{letter}", by)

    def test_charms_signets_orbs_jewels(self):
        by = self.by_code(self.rules())
        self.assertEqual(by["rwc"]["glow"], True)
        self.assertEqual(by["cm1"]["sound"], "item_charm")
        self.assertIn("cm9", by, "an item named Charm counts even under another type")
        self.assertEqual(by["zkw"]["color"], "gold")
        self.assertEqual(by["zkq"]["color"], "gold")
        self.assertEqual(by["&73"]["color"], "purple")
        self.assertNotIn("&99", by)
        self.assertEqual(by["jew"], {"when": {"code": "jew"}, "color": "blue"})

    def test_shrines_keep_only_the_full_charge_variant_of_each_family(self):
        by = self.by_code(self.rules())
        self.assertIn("A0+", by)
        self.assertNotIn("A9+", by)
        self.assertIn("B5+", by)
        self.assertNotIn("B9+", by)

    def test_unique_and_set_come_first_and_show_overrides_native_hide(self):
        rules = self.rules()
        self.assertEqual([r["when"] for r in rules[:2]], [{"quality": "unique"}, {"quality": "set"}])
        self.assertTrue(rules[0]["show"] and rules[1]["show"])
        self.assertEqual(rules[-1]["when"], {"quality": "rare"})

    def test_hide_rules_use_spawnable_cheap_potions_and_small_gold_only(self):
        rules = self.rules()
        hidden = [r for r in rules if r.get("show") is False]
        self.assertEqual(sorted(json.dumps(r["when"], sort_keys=True) for r in hidden),
                         sorted(json.dumps(w, sort_keys=True) for w in (
                             {"code": "gld", "gold": {"lt": 500}}, {"code": "hp1"}, {"code": "mp2"})))
        self.assertTrue(any(r["when"] == {"code": "gld", "gold": {"gte": 25000}} for r in rules))

    def test_hide_thresholds_and_no_hide(self):
        rules = self.rules(gold_below=1234, gold_big=99999)
        self.assertTrue(any(r["when"] == {"code": "gld", "gold": {"lt": 1234}} for r in rules))
        self.assertTrue(any(r["when"] == {"code": "gld", "gold": {"gte": 99999}} for r in rules))
        self.assertFalse(any(r.get("show") is False for r in self.rules(hide=False)))
        self.assertFalse(any(r["when"].get("code") == "gld" for r in self.rules(hide=False)))

    def test_sacred_bases_rank_by_sockets_then_level_and_skip_unspawnable(self):
        rules = self.rules()
        bases = [r["when"]["code"] for r in rules if r["when"].get("quality") == "normal"]
        self.assertEqual(bases, ["pl7", "sw8", "sw7", "cp7"])
        self.assertTrue(all(r["name"] == "%name [%sockets]" for r in rules if r["when"].get("quality") == "normal"))
        self.assertEqual(len([r for r in self.rules(max_bases=2) if r["when"].get("quality") == "normal"]), 2)
        self.assertEqual(len([r for r in self.rules(max_bases=0) if r["when"].get("quality") == "normal"]), 0)

    def test_sacred_found_through_the_item_type_name(self):
        build_fixture(self.src, extra_armor=[("Odd Plate", "od7", "qtor", "95", "6", "1")])
        bases = [r["when"]["code"] for r in self.rules() if r["when"].get("quality") == "normal"]
        self.assertEqual(bases[0], "od7")

    def test_sacred_base_budget_never_exceeds_the_rule_cap(self):
        many = [(f"Blade {i} (Sacred)", f"b{i:03d}", "qswd", "80", "6", "1") for i in range(400)]
        build_fixture(self.src, extra_weapons=many)
        rules = self.rules(max_bases=1000)
        self.assertEqual(len(rules), lf.MAX_RULES)
        self.assertEqual(lf.validate_script({"rules": rules}), [])

    def test_too_many_table_rules_is_a_hard_error(self):
        build_fixture(self.src, runes=60, extra_misc=[misc_row(f"x{i:03d}", f"Big Charm {i}", "char") for i in range(260)])
        with self.assertRaisesRegex(lf.GenError, "exceed the client cap"):
            self.rules()

    def test_two_rules_for_one_code_is_a_hard_error(self):
        build_fixture(self.src, extra_misc=[misc_row("R01", "Rune Clone", "rune")])
        with self.assertRaisesRegex(lf.GenError, "claimed by two rules"):
            self.rules()

    def test_every_generated_rule_validates_and_names_a_table_code(self):
        rules = self.rules()
        self.assertEqual(lf.validate_script({"rules": rules}), [])
        known = lf.table_codes(lf.Tables(self.src))
        self.assertTrue(all(r["when"]["code"].lower() in known for r in rules if "code" in r["when"]))

    def test_missing_table_is_a_clear_error(self):
        (self.src / "data" / "global" / "excel" / "gems.txt").unlink()
        with self.assertRaisesRegex(lf.GenError, "cannot read table"):
            lf.Tables(self.src)

    def test_tables_accept_the_excel_dir_itself(self):
        excel = self.src / "data" / "global" / "excel"
        a = lf.render_script(lf.build_rules(lf.Tables(excel)))
        b = lf.render_script(lf.build_rules(lf.Tables(self.src)))
        self.assertEqual(a, b)

    def test_output_is_deterministic_ascii_json_with_only_the_rules_key(self):
        rules = self.rules()
        a, b = lf.render_script(rules), lf.render_script(self.rules())
        self.assertEqual(a, b)
        self.assertTrue(a.decode("ascii").endswith("]}\n"))
        self.assertEqual(list(json.loads(a)), ["rules"])
        self.assertLess(len(a), lf.MAX_SCRIPT_BYTES)


class ValidatorTests(unittest.TestCase):
    def errors(self, *rules):
        return lf.validate_script({"rules": list(rules)})

    def test_accepts_documented_shapes(self):
        ok = [
            {"when": {"sockets": {"gte": 4}, "quality": "normal"}, "name": "%name [%sockets]",
             "alert": "Dropped %name with %sockets sockets", "show": True},
            {"when": {"ethereal": True, "stats": {"39": {"gte": 20}}}, "name": "%name (%code) [39 = %stat:39]"},
            {"when": {"code": "gld", "gold": {"lt": 500}}, "show": False},
            {"when": {}, "glow": True},
            {"when": {"level": 5}, "color": "Dark_Green", "sound": "high_rune.wav"},
            {"when": {}, "name": "%blue[Stack] %color:gold%gold %%"},
        ]
        for rule in ok:
            self.assertEqual(self.errors(rule), [], rule)

    def test_rejects_bad_documents(self):
        self.assertTrue(lf.validate_script([]))
        self.assertTrue(lf.validate_script({"rules": [], "extra": 1}))
        self.assertTrue(lf.validate_script({}))
        self.assertTrue(lf.validate_script({"rules": [{"when": {}, "show": True}] * 257}))

    def test_rejects_bad_rules(self):
        bad = [
            {"when": {}},
            {"show": True},
            {"when": {}, "show": 1},
            {"when": {}, "glow": "yes"},
            {"when": {}, "show": None},
            {"when": {}, "show": True, "bogus": 1},
            {"when": {"bogus": 1}, "show": True},
            {"when": {"quality": "legendary"}, "show": True},
            {"when": {"tier": "sacred"}, "show": True},
            {"when": {"code": ""}, "show": True},
            {"when": {"code": "a\nb"}, "show": True},
            {"when": {"ethereal": "true"}, "show": True},
            {"when": {"sockets": {}}, "show": True},
            {"when": {"sockets": {"gt": 1.5}}, "show": True},
            {"when": {"sockets": {"approx": 1}}, "show": True},
            {"when": {"sockets": True}, "show": True},
            {"when": {"stats": {"70000": 1}}, "show": True},
            {"when": {"stats": {"x": 1}}, "show": True},
            {"when": {"stats": {str(i): 1 for i in range(33)}}, "show": True},
            {"when": {}, "color": "pink"},
            {"when": {}, "sound": "not_a_listed_key"},
            {"when": {}, "sound": "../x.wav"},
            {"when": {}, "sound": ".hidden.wav"},
            {"when": {}, "sound": "a..b.flac"},
            {"when": {}, "sound": "x.mp3"},
            {"when": {}, "name": "%bogus"},
            {"when": {}, "name": "%stat:abc"},
            {"when": {}, "alert": "%color:gold%name"},
            {"when": {}, "alert": "%red"},
            {"when": {}, "name": " "},
            {"when": {}, "name": "x" * 513},
        ]
        for rule in bad:
            self.assertTrue(self.errors(rule), rule)

    def test_detects_unreachable_rules(self):
        shadow = self.errors({"when": {"code": "r01"}, "show": True}, {"when": {"code": "R01", "quality": "unique"},
                                                                          "show": True})
        self.assertTrue(any("unreachable" in e for e in shadow))
        catch_all = self.errors({"when": {}, "glow": True}, {"when": {"code": "x"}, "show": False})
        self.assertTrue(any("unreachable" in e for e in catch_all))
        self.assertEqual(self.errors({"when": {"code": "x", "quality": "normal"}, "show": True},
                                     {"when": {"code": "x"}, "show": True}), [])

    def test_duplicate_keys_and_constants_are_rejected_on_load(self):
        with self.assertRaises(ValueError):
            lf.load_script(b'{"rules":[{"when":{},"show":true,"show":false}]}')
        with self.assertRaises(ValueError):
            lf.load_script(b'{"rules":[{"when":{"level":NaN},"show":true}]}')


class PackageTests(Base):
    def test_generate_writes_marker_manifest_and_filter(self):
        self.generate()
        meta = tomllib.loads((self.out / "mod.toml").read_text(encoding="utf-8"))
        self.assertTrue((self.out / "mod.toml").read_text(encoding="utf-8").startswith(lf.OWNERSHIP_HEADER))
        self.assertEqual(meta["id"], "median-xl-2012-lootfilter")
        self.assertEqual((meta["side"], meta["client_only"], meta["required"]), ("client", True, False))
        self.assertEqual(meta["loot_filters"], [{"format": "advanced", "path": "data/loot-filters/median_advanced.json"}])
        self.assertEqual(sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*") if p.is_file()),
                         ["data/loot-filters/median_advanced.json", "mod.toml"])
        self.assertLess((self.out / lf.FILTER_REL).stat().st_size, lf.MAX_FILE_BYTES)

    def test_manifest_loot_filter_path_is_relative_and_inside_the_package(self):
        self.generate()
        rel = tomllib.loads((self.out / "mod.toml").read_text(encoding="utf-8"))["loot_filters"][0]["path"]
        self.assertFalse(rel.startswith("/"))
        self.assertNotIn("..", Path(rel).parts)
        self.assertTrue((self.out / rel).is_file())

    def test_verify_ok_alone_and_with_tables(self):
        self.generate()
        rc, out, err = self.run_main("--verify", "--out", str(self.out))
        self.assertEqual(rc, 0, err)
        self.assertIn("verify OK", out)
        rc, _, err = self.run_main("--verify", "--out", str(self.out), "--tables", str(self.src))
        self.assertEqual(rc, 0, err)

    def test_regeneration_replaces_an_owned_package_and_leaves_no_temp(self):
        self.generate()
        first = (self.out / lf.FILTER_REL).read_bytes()
        (self.out / "stale.txt").write_text("x")
        self.generate()
        self.assertEqual((self.out / lf.FILTER_REL).read_bytes(), first)
        self.assertFalse((self.out / "stale.txt").exists())
        self.assertEqual([p.name for p in self.out.parent.iterdir()], ["pkg"])

    def test_refuses_to_replace_a_foreign_directory_and_accepts_an_empty_one(self):
        self.out.mkdir(parents=True)
        (self.out / "keep.txt").write_text("mine")
        rc, _, err = self.run_main("--tables", str(self.src), "--out", str(self.out))
        self.assertEqual(rc, 2)
        self.assertIn("refusing to replace", err)
        self.assertEqual((self.out / "keep.txt").read_text(), "mine")
        (self.out / "keep.txt").unlink()
        self.generate()

    def test_generate_without_tables_is_a_clear_error(self):
        saved = lf.DEFAULT_TABLES
        lf.DEFAULT_TABLES = None
        self.addCleanup(setattr, lf, "DEFAULT_TABLES", saved)
        rc, _, err = self.run_main("--out", str(self.out))
        self.assertEqual(rc, 2)
        self.assertIn("--tables", err)

    def test_no_hide_flag_reaches_the_package(self):
        rc, _, err = self.run_main("--tables", str(self.src), "--out", str(self.out), "--no-hide")
        self.assertEqual(rc, 0, err)
        self.assertNotIn(b'"show":false', (self.out / lf.FILTER_REL).read_bytes())

    def test_verify_flags_missing_package(self):
        rc, _, err = self.run_main("--verify", "--out", str(self.tmp / "nope"))
        self.assertEqual(rc, 1)
        self.assertIn("mod.toml", err)

    def test_verify_flags_tampered_manifest(self):
        self.generate()
        toml = self.out / "mod.toml"
        original = toml.read_text(encoding="utf-8")
        for old, new in (('side = "client"', 'side = "both"'), ("client_only = true", "client_only = false"),
                         ('format = "advanced"', 'format = "bh"'), ('id = "median-xl-2012-lootfilter"', 'id = "x"'),
                         ("# generated-by: median_lootfilter.py\n", "")):
            toml.write_text(original.replace(old, new), encoding="utf-8")
            errors, _ = lf.verify(self.out)
            self.assertTrue(errors, new)
        toml.write_text(original.replace("data/loot-filters/median_advanced.json", "../x.json"), encoding="utf-8")
        self.assertTrue(lf.verify(self.out)[0])
        toml.write_text(original, encoding="utf-8")
        self.assertEqual(lf.verify(self.out)[0], [])

    def test_verify_flags_bad_filter_content(self):
        self.generate()
        target = self.out / lf.FILTER_REL
        original = target.read_bytes()
        cases = {
            "invalid json": b"{",
            "bom": b"\xef\xbb\xbf" + original,
            "bad color": original.replace(b'"purple"', b'"pink"', 1),
            "oversize": original + b" " * lf.MAX_SCRIPT_BYTES,
            "extra key": b'{"rules":[],"x":1}',
        }
        for label, data in cases.items():
            target.write_bytes(data)
            self.assertTrue(lf.verify(self.out)[0], label)
        target.write_bytes(original)
        self.assertEqual(lf.verify(self.out)[0], [])

    def test_verify_flags_strays_missing_filter_and_symlinks(self):
        self.generate()
        (self.out / "extra.txt").write_text("x")
        self.assertTrue(any("unexpected entries" in e for e in lf.verify(self.out)[0]))
        (self.out / "extra.txt").unlink()
        (self.out / "data" / "loot-filters" / "other.json").write_text("{}")
        self.assertTrue(any("data/ must hold" in e for e in lf.verify(self.out)[0]))
        (self.out / "data" / "loot-filters" / "other.json").unlink()
        target = self.out / lf.FILTER_REL
        real = self.tmp / "real.json"
        real.write_bytes(target.read_bytes())
        target.unlink()
        target.symlink_to(real)
        self.assertTrue(lf.verify(self.out)[0])
        target.unlink()
        self.assertTrue(any("missing" in e for e in lf.verify(self.out)[0]))

    def test_verify_with_tables_flags_unknown_codes_and_stale_output(self):
        self.generate()
        tables = lf.Tables(self.src)
        target = self.out / lf.FILTER_REL
        original = target.read_bytes()
        target.write_bytes(original.replace(b'"r01"', b'"zzz"', 1))
        self.assertTrue(any("not in the tables" in e for e in lf.verify(self.out, tables)[0]))
        target.write_bytes(original)
        expected = lf.render_script(lf.build_rules(tables, gold_below=1))
        self.assertTrue(any("stale" in e for e in lf.verify(self.out, tables, expected)[0]))
        self.assertEqual(lf.verify(self.out, tables, original)[0], [])


class HygieneTests(unittest.TestCase):
    def test_sources_hold_no_forbidden_tokens(self):
        abbreviation = "".join(["m", "x", "l"])
        home = "/" + "home" + "/"
        for name in ("median_lootfilter.py", "test_median_lootfilter.py"):
            text = (HERE / name).read_text(encoding="utf-8").lower()
            self.assertNotIn(abbreviation, text, name)
            self.assertNotIn(home, text, name)

    def test_env_driven_defaults(self):
        self.assertEqual(lf.PACKAGE_ID, "median-xl-2012-lootfilter")
        self.assertTrue(str(lf.DEFAULT_OUT).endswith("median-xl-2012-lootfilter") or os.environ.get("D2MOD_OUT_ROOT"))


if __name__ == "__main__":
    unittest.main()
