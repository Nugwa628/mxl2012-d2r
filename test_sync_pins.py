import unittest
from unittest.mock import patch

from sync_pins import HOSTS, ROOT, rewrite, sync

PINS = {"d2-proto": "a" * 40, "d2r-engine": "b" * 40}
ENTRY = 'foo = { rev = "abc", git = "https://github.com/5andr0/d2-proto", features = ["x"] } # keep\n'


class PinTests(unittest.TestCase):
    def test_roundtrip(self):
        for section in ("dependencies", "dev-dependencies", "workspace.dependencies",
                        "target.'cfg(windows)'.build-dependencies"):
            before = f"[{section}]\n" + ENTRY
            after = rewrite(before, PINS, "github")
            self.assertEqual(after, before.replace("5andr0/d2-proto", "Nugwa628/d2-proto.git")
                             .replace("abc", PINS["d2-proto"]))
            self.assertEqual(after, rewrite(after, PINS, "github"))
            self.assertIn(HOSTS["forgejo"], rewrite(after, PINS, "forgejo"))

    def test_other_sources(self):
        text = "[dependencies]\n" + ENTRY.replace("d2-proto", "wgpu") + "[patch.crates-io]\n" + ENTRY
        self.assertEqual(text, rewrite(text, PINS, "github"))

    def test_missing_revision(self):
        with self.assertRaises(ValueError):
            rewrite("[dependencies]\n" + ENTRY.replace('rev = "abc", ', ""), PINS, "github")

    def test_check_then_apply(self):
        with patch("sync_pins.git", side_effect=lambda repo, op, *args:
                   PINS[repo.name] if op == "rev-parse" else "nested/Cargo.toml"), \
                patch("pathlib.Path.read_bytes", return_value=("[dependencies]\n" + ENTRY).encode()), \
                patch("pathlib.Path.write_bytes") as write, patch("builtins.print"):
            self.assertEqual(sync(ROOT, "github", False), 1)
            write.assert_not_called()
            self.assertEqual(sync(ROOT, "github", True), 0)
            self.assertEqual(write.call_count, 3)

    def test_engine(self):
        text = "[dependencies]\n" + ENTRY.replace("d2-proto", "d2r-engine")
        self.assertIn(PINS["d2r-engine"], rewrite(text, PINS, "forgejo"))
