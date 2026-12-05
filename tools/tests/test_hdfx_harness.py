"""lane hdfx-r3-harness: the dev plugin's effect verbs (setstate, setskill/cast force, mcast give) are registered, documented
and named in the help; the bench's --plugin hook lays a DLL over the slot's copy and records both hashes. No game needed
(the parser itself is tested in plugin/tests/harness_cmds_test.cpp)."""
import hashlib
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
REPO = TOOLS.parent
SRC = REPO / "plugin" / "src" / "harness_cmds.cpp"
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)


class VerbTable(unittest.TestCase):
    def setUp(self):
        self.src = SRC.read_text(encoding="utf-8")

    def test_setstate_is_a_server_verb(self):
        self.assertRegex(self.src, r'\{"setstate", CmdSetState, false\}')

    def test_force_and_give_words(self):
        self.assertIn('TakeTrailingWord(&t, "force")', self.src)
        self.assertIn('"give"', self.src)
        # the forced paths use the game's own functions named in docs/testing.md
        for rva in ("0x33a010", "0x47f330", "0x42bfb0", "0x34f430", "0x1d18fb0", "0x2f7300", "0x436240", "0x48b720"):
            self.assertIn(rva, self.src, rva)

    def test_help_names_the_verbs(self):
        helps = " ".join(re.findall(r'Out\("verbs[^"]*"', self.src))
        for word in ("setstate player|mon:<id>", "setskill <id> <level> [force]", "[force]", "[give <level>]"):
            self.assertIn(word, helps)

    def test_release_build_has_no_harness(self):
        cm = (REPO / "plugin" / "CMakeLists.txt").read_text(encoding="utf-8")
        self.assertRegex(cm, r"if\s*\(MXL_RELEASE\)[\s\S]*testharness_release\.cpp[\s\S]*else\(\)[\s\S]*harness_cmds\.cpp")

    def test_docs_list_the_verbs(self):
        doc = (REPO / "docs" / "testing.md").read_text(encoding="utf-8")
        self.assertIn("| `setstate player\\|mon:<id> <state>", doc)
        self.assertIn("| `setskill <id> <level> force` |", doc)
        self.assertIn("[give <level>]` |", doc)
        self.assertIn("\\|self] [item <id>] force` |", doc)


class BenchPlugin(unittest.TestCase):
    def test_lay_plugin_over_the_slot_copy(self):
        from hdfx_calib.slotfiles import lay_plugin_file
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            plugins = tmp / "slot" / "mods" / "testmod" / "d2rloader" / "plugins"
            plugins.mkdir(parents=True)
            (plugins / "mxl2012-core.dll").write_bytes(b"slot copy")
            new = tmp / "build" / "mxl2012-core.dll"
            new.parent.mkdir()
            new.write_bytes(b"dev build")
            rec = lay_plugin_file(new, tmp / "slot", "testmod", tmp / "out")
            self.assertEqual((plugins / "mxl2012-core.dll").read_bytes(), b"dev build")
            self.assertEqual(json.loads((tmp / "out" / "plugin.json").read_text()), rec)
            self.assertEqual(rec["slot_sha256"], hashlib.sha256(b"slot copy").hexdigest())
            self.assertEqual(rec["run_sha256"], hashlib.sha256(b"dev build").hexdigest())

    def test_lay_plugin_needs_a_slot_copy(self):
        from hdfx_calib.slotfiles import lay_plugin_file
        with tempfile.TemporaryDirectory() as tmp:
            new = Path(tmp) / "mxl2012-core.dll"
            new.write_bytes(b"dev build")
            with self.assertRaises(RuntimeError):
                lay_plugin_file(new, Path(tmp) / "empty", "testmod", Path(tmp) / "out")

    def test_gamecheck_hooks_the_plugin(self):
        src = (TOOLS / "hdfx_calib" / "gamecheck.py").read_text(encoding="utf-8")
        self.assertIn("g.PRE_LAUNCH.append(lay_plugin)", src)
        main = (TOOLS / "hdfx_calib" / "__main__.py").read_text(encoding="utf-8")
        self.assertIn('env["HDFX_CALIB_PLUGIN"]', main)


if __name__ == "__main__":
    unittest.main()
