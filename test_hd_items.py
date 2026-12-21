import hashlib
import io
import json
import os
import sys
import tempfile
import unittest
import unittest.mock
import warnings
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # python -I leaves the script folder off sys.path

import hd_items  # noqa: E402
import spa1  # noqa: E402
from hd_items import HdItemsError  # noqa: E402

COMMON = hd_items.common
EXPECTED = {"visuals": 7, "selected": 3, "native": 4, "shrines": 2}


def _png(width, height, mode="RGBA", seed=1):
    Image = spa1.require_pillow()
    img = Image.new(mode, (width, height))
    img.putdata([tuple((seed * 37 + i * 11 + c * 53) % 256 for c in range(len(mode))) for i in range(width * height)])
    buf = io.BytesIO()
    img.save(buf, "PNG")
    return buf.getvalue()


def _sha(data):
    return hashlib.sha256(data).hexdigest()


def synthetic():
    """A valid manifest and its member files: sprites a (neon) b (astra) c (unwired) and two shrines."""
    files = {
        "remaining/g/a.png": _png(6, 5, seed=1),
        "remaining/g/b.png": _png(4, 4, seed=2),
        "remaining/g/c.png": _png(3, 1, seed=3),
        "shrines/s0.png": _png(5, 3, seed=4),
        "shrines/s1.png": _png(1, 1, seed=5),
    }

    def sprite(sid, member, size, source, wired):
        return {"id": sid, "subgroup": "g", "source": source, "size": size, "sha256": _sha(files[member]),
                "png": member, "wired_sprites": wired}

    def shrine(index, member, sprite_stem):
        return {"index": index, "name": f"Shrine {index}", "colour_name": "Red", "grey_dat_id": 8 + index,
                "sprite": sprite_stem, "png": member, "sha256": _sha(files[member])}

    manifest = {
        "policy": "synthetic",
        "native_excluded_count": 4,
        "remaining_count": 3,
        "astra_overrides": ["b"],
        "sprites": [
            sprite("a", "remaining/g/a.png", [6, 5], "neon", ["misc/test/a"]),
            sprite("b", "remaining/g/b.png", [4, 4], "astra", ["misc/test/b", "misc/test/b2"]),
            sprite("c", "remaining/g/c.png", [3, 1], "neon", []),
        ],
        "shrines": [shrine(0, "shrines/s0.png", "misc/test/shrine00"), shrine(1, "shrines/s1.png", "misc/test/shrine01")],
    }
    return manifest, files


def write_selection(root, manifest, files, kind):
    """Write a directory (kind 'dir') or a zip (kind 'zip') selection under `root` and return its path."""
    payload = {hd_items.MANIFEST_NAME: json.dumps(manifest).encode(), **files}
    if kind == "dir":
        base = Path(root) / "selection"
        for name, data in payload.items():
            target = base / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        return base
    path = Path(root) / "selection.zip"
    with zipfile.ZipFile(path, "w") as zf:
        for name, data in payload.items():
            zf.writestr(name, data)
    return path


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def load(self, manifest=None, files=None, kind="dir", expected=EXPECTED):
        base_manifest, base_files = synthetic()
        home = Path(tempfile.mkdtemp(dir=self.root))
        path = write_selection(home, manifest or base_manifest, files or base_files, kind)
        return hd_items.load_selection(path, expected=expected)

    def refuse(self, manifest, files=None, kind="dir", needle=""):
        with self.assertRaises(HdItemsError) as ctx:
            self.load(manifest, files, kind)
        self.assertIn(needle, str(ctx.exception))


class LoadAndBuild(Base):
    def test_clean_load_both_forms(self):
        for kind in ("dir", "zip"):
            with self.subTest(kind=kind):
                sel = self.load(kind=kind)
                self.assertEqual([s.id for s in sel.sprites], ["a", "b", "c"])
                self.assertEqual(sel.sprites[0].size, (6, 5))
                self.assertEqual(len(sel.sprites[0].rgba), 6 * 5 * 4)
                self.assertEqual([sh.index for sh in sel.shrines], [0, 1])
                self.assertEqual(sel.astra_overrides, ("b",))
                self.assertEqual(sel.visuals_count, 7)

    def test_build_files(self):
        sel = self.load()
        files = hd_items.build_files(sel)
        stems = ["misc/test/a", "misc/test/b", "misc/test/b2", "misc/test/shrine00", "misc/test/shrine01"]
        want = {f"{hd_items.ITEMS_PREFIX}{s}{suffix}" for s in stems for suffix in (".sprite", ".lowend.sprite")}
        self.assertEqual(set(files), want)
        self.assertFalse(any("/c" in p for p in files))
        a = files[f"{hd_items.ITEMS_PREFIX}misc/test/a.sprite"]
        self.assertEqual(spa1.header(a)[2:5], (6, 5, 1))
        self.assertEqual(a[40:], sel.sprites[0].rgba)
        low = spa1.header(files[f"{hd_items.ITEMS_PREFIX}misc/test/shrine01.lowend.sprite"])
        self.assertEqual((low.width, low.height), (1, 1))
        low = spa1.header(files[f"{hd_items.ITEMS_PREFIX}misc/test/a.lowend.sprite"])
        self.assertEqual((low.width, low.height), (3, 2))

    def test_lock_for(self):
        sel = self.load()
        files = hd_items.build_files(sel)
        lock = hd_items.lock_for(sel, files)
        self.assertEqual(COMMON.asset_lock_problems(lock), [])
        self.assertEqual(lock["set"], hd_items.SET_NAME)
        self.assertEqual(lock["counts"], {"visuals": 7, "selected": 3, "native": 4, "shrines": 2,
                                          "wired": 5, "unwired": 1, "files": 10})
        self.assertEqual([e["path"] for e in lock["files"]], sorted(files))
        first = lock["files"][0]
        self.assertEqual((first["sha256"], first["size"]), (_sha(files[first["path"]]), len(files[first["path"]])))

    def test_production_counts_reject_synthetic(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        with self.assertRaisesRegex(HdItemsError, "expected 96"):
            hd_items.load_selection(path)

    def test_expected_shape_is_checked(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        with self.assertRaises(HdItemsError):
            hd_items.load_selection(path, expected={"visuals": 7})

    def test_not_a_selection(self):
        with self.assertRaises(HdItemsError):
            hd_items.load_selection(self.root / "nothing")
        bad = self.root / "bad.zip"
        bad.write_bytes(b"not a zip")
        with self.assertRaises(HdItemsError):
            hd_items.load_selection(bad)


class LoadRefusals(Base):
    def each_kind(self, mutate, needle, files_mutate=None):
        for kind in ("dir", "zip"):
            with self.subTest(kind=kind):
                manifest, files = synthetic()
                mutate(manifest)
                if files_mutate:
                    files_mutate(files, manifest)
                self.refuse(manifest, files, kind, needle)

    def test_wrong_counts(self):
        def native(m):
            m["native_excluded_count"] = 5
        self.each_kind(native, "native_excluded_count is 5")

        def remaining(m):
            m["remaining_count"] = 2
        self.each_kind(remaining, "remaining_count is 2")

        def sprites(m):
            m["sprites"].pop()
        self.each_kind(sprites, "holds 2 sprites")

        def shrines(m):
            m["shrines"].pop()
        self.each_kind(shrines, "holds 1 shrines")

    def test_visual_total(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        with self.assertRaisesRegex(HdItemsError, "selected plus native is 7, expected 8"):
            hd_items.load_selection(path, expected={**EXPECTED, "visuals": 8})

    def test_bad_sha(self):
        def mutate(m):
            m["sprites"][0]["sha256"] = "0" * 64
        self.each_kind(mutate, "sha256 does not match")

        def upper(m):
            m["shrines"][0]["sha256"] = m["shrines"][0]["sha256"].upper()
        self.each_kind(upper, "lower-case hex")

    def test_wrong_mode(self):
        def swap(files, m):
            files["remaining/g/a.png"] = _png(6, 5, mode="RGB")
            m["sprites"][0]["sha256"] = _sha(files["remaining/g/a.png"])
        self.each_kind(lambda m: None, "expected RGBA PNG, got RGB", swap)

    def test_garbage_png(self):
        def swap(files, m):
            files["shrines/s0.png"] = b"not a png"
            m["shrines"][0]["sha256"] = _sha(files["shrines/s0.png"])
        self.each_kind(lambda m: None, "shrine 0", swap)

    def test_wrong_dimensions(self):
        def mutate(m):
            m["sprites"][0]["size"] = [5, 6]
        self.each_kind(mutate, "PNG is 6x5 but the manifest says 5x6")

        def shape(m):
            m["sprites"][0]["size"] = 6
        self.each_kind(shape, "size must be [width, height]")

    def test_bad_source_and_overrides(self):
        def source(m):
            m["sprites"][0]["source"] = "other"
        self.each_kind(source, "source must be one of")

        def missing(m):
            m["astra_overrides"] = []
        self.each_kind(missing, "astra_overrides does not match")

        def extra(m):
            m["astra_overrides"] = ["b", "a"]
        self.each_kind(extra, "astra_overrides does not match")

        def dup(m):
            m["astra_overrides"] = ["b", "b"]
        self.each_kind(dup, "astra_overrides must hold unique")

    def test_duplicate_ids(self):
        def mutate(m):
            m["sprites"][1]["id"] = "a"
            m["astra_overrides"] = ["a"]
        self.each_kind(mutate, "sprite ids are not unique")

    def test_duplicate_wired_targets(self):
        def across_sprites(m):
            m["sprites"][1]["wired_sprites"] = ["misc/test/a"]
        self.each_kind(across_sprites, "of sprite 'b' collides with sprite 'a'")

        def sprite_vs_shrine(m):
            m["shrines"][1]["sprite"] = "misc/test/b2"
        self.each_kind(sprite_vs_shrine, "of shrine 1 collides with sprite 'b'")

        def case_only(m):
            m["shrines"][1]["sprite"] = "misc/test/A"
        self.each_kind(case_only, "of shrine 1 collides with sprite 'a'")

        def within(m):
            m["sprites"][1]["wired_sprites"] = ["misc/test/b", "misc/test/b"]
        self.each_kind(within, "repeats a target")

    def test_unsafe_wired_paths(self):
        for bad in ("../x", "/abs/x", "misc\\x", "misc//x", f"{hd_items.ITEMS_PREFIX}misc/x", "misc/x.sprite", ""):
            with self.subTest(bad=bad):
                def mutate(m, bad=bad):
                    m["sprites"][0]["wired_sprites"] = [bad]
                self.each_kind(mutate, "wired target")

    def test_unsafe_member_paths(self):
        for bad in ("../a.png", "/a.png", "remaining\\a.png", "remaining/./a.png", "a\0.png", "C:/a.png"):
            with self.subTest(bad=bad):
                def mutate(m, bad=bad):
                    m["sprites"][0]["png"] = bad
                self.each_kind(mutate, "member path")

    def test_missing_member(self):
        def mutate(m):
            m["sprites"][0]["png"] = "remaining/g/nope.png"
        self.each_kind(mutate, "missing")

    def test_duplicate_member(self):
        def mutate(m):
            m["sprites"][1]["png"] = m["sprites"][0]["png"]
            m["sprites"][1]["sha256"] = m["sprites"][0]["sha256"]
            m["sprites"][1]["size"] = m["sprites"][0]["size"]
        self.each_kind(mutate, "same PNG member")

    def test_shrine_indices(self):
        def gap(m):
            m["shrines"][1]["index"] = 2
        self.each_kind(gap, "shrine indices must run 0..1")

        def dup(m):
            m["shrines"][1]["index"] = 0
        self.each_kind(dup, "shrine indices must run 0..1")

    def test_manifest_shape(self):
        def extra_top(m):
            m["extra"] = 1
        self.each_kind(extra_top, "exactly the keys")

        def extra_sprite(m):
            m["sprites"][0]["extra"] = 1
        self.each_kind(extra_sprite, "exactly the keys")

        def missing_shrine(m):
            del m["shrines"][0]["name"]
        self.each_kind(missing_shrine, "exactly the keys")

        def bool_count(m):
            m["native_excluded_count"] = True
        self.each_kind(bool_count, "native_excluded_count must be")

    def test_manifest_json(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        (path / hd_items.MANIFEST_NAME).write_text("{")
        with self.assertRaisesRegex(HdItemsError, "not valid JSON"):
            hd_items.load_selection(path, expected=EXPECTED)
        (path / hd_items.MANIFEST_NAME).write_text('{"policy": "a", "policy": "b"}')
        with self.assertRaisesRegex(HdItemsError, "repeats the key"):
            hd_items.load_selection(path, expected=EXPECTED)
        (path / hd_items.MANIFEST_NAME).unlink()
        with self.assertRaisesRegex(HdItemsError, "missing"):
            hd_items.load_selection(path, expected=EXPECTED)

    def test_symlinked_member_is_refused(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        outside = self.root / "outside.png"
        outside.write_bytes(files["remaining/g/a.png"])
        victim = path / "remaining/g/a.png"
        victim.unlink()
        victim.symlink_to(outside)
        with self.assertRaisesRegex(HdItemsError, "symlink"):
            hd_items.load_selection(path, expected=EXPECTED)

    def test_symlinked_directory_is_refused(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "dir")
        real = self.root / "real-shrines"
        (path / "shrines").rename(real)
        (path / "shrines").symlink_to(real, target_is_directory=True)
        with self.assertRaisesRegex(HdItemsError, "symlink"):
            hd_items.load_selection(path, expected=EXPECTED)

    def test_unnamed_members_are_never_opened(self):
        manifest, files = synthetic()
        files["remaining/g/unlisted.png"] = b"garbage"
        for kind in ("dir", "zip"):
            with self.subTest(kind=kind):
                self.assertEqual(len(self.load(manifest, files, kind).sprites), 3)

    def test_zip_duplicate_member_name(self):
        manifest, files = synthetic()
        path = self.root / "dup.zip"
        with warnings.catch_warnings(), zipfile.ZipFile(path, "w") as zf:
            warnings.simplefilter("ignore", UserWarning)
            zf.writestr(hd_items.MANIFEST_NAME, json.dumps(manifest))
            zf.writestr(hd_items.MANIFEST_NAME, json.dumps(manifest))
        with self.assertRaisesRegex(HdItemsError, "twice"):
            hd_items.load_selection(path, expected=EXPECTED)


class LoadHardening(Base):
    def test_symlinked_selection_directory(self):
        manifest, files = synthetic()
        real = write_selection(self.root, manifest, files, "dir")
        link = self.root / "link"
        link.symlink_to(real, target_is_directory=True)
        with self.assertRaisesRegex(HdItemsError, "is a symlink"):
            hd_items.load_selection(link, expected=EXPECTED)

    def test_symlinked_selection_zip(self):
        manifest, files = synthetic()
        real = write_selection(self.root, manifest, files, "zip")
        link = self.root / "link.zip"
        link.symlink_to(real)
        with self.assertRaisesRegex(HdItemsError, "is a symlink"):
            hd_items.load_selection(link, expected=EXPECTED)

    def test_lowend_stem_cannot_collide(self):
        for bad in ("misc/test/a.lowend", "misc/test/a.LOWEND", "misc/test/a.Sprite"):
            with self.subTest(bad=bad):
                def mutate(m, bad=bad):
                    m["sprites"][1]["wired_sprites"] = ["misc/test/a", bad]
                for kind in ("dir", "zip"):
                    manifest, files = synthetic()
                    mutate(manifest)
                    self.refuse(manifest, files, kind, "wired target")

    def test_case_variants_collide(self):
        manifest, files = synthetic()
        manifest["sprites"][1]["wired_sprites"] = ["misc/test/A", "misc/test/b"]
        self.refuse(manifest, files, "dir", "collides with sprite 'a'")

    def test_unsupported_zip_compression(self):
        for method in (zipfile.ZIP_BZIP2, zipfile.ZIP_LZMA):
            for target in ("remaining/g/a.png", hd_items.MANIFEST_NAME):
                with self.subTest(method=method, target=target):
                    manifest, files = synthetic()
                    payload = {hd_items.MANIFEST_NAME: json.dumps(manifest).encode(), **files}
                    path = Path(tempfile.mkdtemp(dir=self.root)) / "s.zip"
                    with zipfile.ZipFile(path, "w") as zf:
                        for name, data in payload.items():
                            zf.writestr(name, data, compress_type=method if name == target else zipfile.ZIP_DEFLATED)
                    with self.assertRaisesRegex(HdItemsError, "only stored and deflate"):
                        hd_items.load_selection(path, expected=EXPECTED)

    def test_stored_and_deflated_members_load(self):
        manifest, files = synthetic()
        payload = {hd_items.MANIFEST_NAME: json.dumps(manifest).encode(), **files}
        path = Path(tempfile.mkdtemp(dir=self.root)) / "s.zip"
        with zipfile.ZipFile(path, "w") as zf:
            for i, (name, data) in enumerate(payload.items()):
                zf.writestr(name, data, compress_type=zipfile.ZIP_STORED if i % 2 else zipfile.ZIP_DEFLATED)
        self.assertEqual(len(hd_items.load_selection(path, expected=EXPECTED).sprites), 3)

    def test_oversized_png_header_refused_before_decoding(self):
        manifest, files = synthetic()
        files["remaining/g/a.png"] = _png(hd_items.MAX_PNG_DIM + 1, 1)
        manifest["sprites"][0]["sha256"] = _sha(files["remaining/g/a.png"])
        manifest["sprites"][0]["size"] = [hd_items.MAX_PNG_DIM + 1, 1]
        Image = spa1.require_pillow()
        with unittest.mock.patch.object(Image.Image, "tobytes", side_effect=AssertionError("decoded")):
            self.refuse(manifest, files, "zip", "larger than 4096")

    def test_size_mismatch_refused_before_decoding(self):
        manifest, files = synthetic()
        manifest["sprites"][0]["size"] = [5, 6]
        Image = spa1.require_pillow()
        with unittest.mock.patch.object(Image.Image, "tobytes", side_effect=AssertionError("decoded")):
            self.refuse(manifest, files, "dir", "manifest says 5x6")

    def test_decoded_pixel_budget(self):
        with unittest.mock.patch.object(hd_items, "MAX_TOTAL_RGBA_BYTES", 6 * 5 * 4 + 4 * 4 * 4):
            manifest, files = synthetic()
            self.refuse(manifest, files, "dir", "selection budget")

    def test_truncated_png(self):
        manifest, files = synthetic()
        files["remaining/g/a.png"] = files["remaining/g/a.png"][:70]
        manifest["sprites"][0]["sha256"] = _sha(files["remaining/g/a.png"])
        self.refuse(manifest, files, "dir", "unreadable PNG")

    def test_non_png_image(self):
        Image = spa1.require_pillow()
        buf = io.BytesIO()
        Image.new("RGBA", (6, 5)).save(buf, "BMP")
        manifest, files = synthetic()
        files["remaining/g/a.png"] = buf.getvalue()
        manifest["sprites"][0]["sha256"] = _sha(files["remaining/g/a.png"])
        self.refuse(manifest, files, "dir", "not a PNG")

    def test_corrupt_and_truncated_zip(self):
        manifest, files = synthetic()
        path = write_selection(self.root, manifest, files, "zip")
        raw = path.read_bytes()
        with zipfile.ZipFile(path) as zf:
            info = zf.getinfo("remaining/g/a.png")
        start = info.header_offset + 30 + len(info.filename.encode())
        damaged = bytearray(raw)
        damaged[start + 10] ^= 0xFF
        bad = self.root / "damaged.zip"
        bad.write_bytes(bytes(damaged))
        with self.assertRaisesRegex(HdItemsError, "cannot be read from the zip"):
            hd_items.load_selection(bad, expected=EXPECTED)
        cut = self.root / "cut.zip"
        cut.write_bytes(raw[:len(raw) // 2])
        with self.assertRaisesRegex(HdItemsError, "cannot open zip"):
            hd_items.load_selection(cut, expected=EXPECTED)

    def test_strict_manifest_json(self):
        cases = {
            "nested duplicate key": (b'{"policy": "x", "sprites": [{"id": 1, "id": 2}]}', "repeats the key 'id'"),
            "NaN": (b'{"policy": NaN}', "non-JSON constant NaN"),
            "Infinity": (b'{"policy": Infinity}', "non-JSON constant Infinity"),
            "deep nesting": (b"[" * 200000, "not valid JSON"),
            "bad utf-8": (b'{"policy": "\xff"}', "not valid JSON"),
            "over 1 MiB cap": (b"[" + b" " * hd_items.MAX_MANIFEST_BYTES + b"]", "larger than"),
        }
        for label, (blob, needle) in cases.items():
            with self.subTest(label):
                manifest, files = synthetic()
                path = write_selection(Path(tempfile.mkdtemp(dir=self.root)), manifest, files, "dir")
                (path / hd_items.MANIFEST_NAME).write_bytes(blob)
                with self.assertRaisesRegex(HdItemsError, needle):
                    hd_items.load_selection(path, expected=EXPECTED)


class CheckPackage(Base):
    def package(self):
        sel = self.load()
        files = hd_items.build_files(sel)
        mod = self.root / "mod"
        for rel, data in files.items():
            target = mod / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        lock = hd_items.lock_for(sel, files)
        self.write_lock(mod, lock)
        return sel, mod, files, lock

    @staticmethod
    def write_lock(mod, lock):
        (mod / COMMON.ASSET_LOCK).write_text(json.dumps(lock))

    def replace_file(self, mod, lock, rel, data):
        (mod / rel).write_bytes(data)
        for entry in lock["files"]:
            if entry["path"] == rel:
                entry["sha256"], entry["size"] = _sha(data), len(data)
        self.write_lock(mod, lock)

    def test_clean(self):
        sel, mod, _files, _lock = self.package()
        self.assertEqual(hd_items.check_package(sel, mod), [])

    def test_missing_lock(self):
        sel, mod, _files, _lock = self.package()
        (mod / COMMON.ASSET_LOCK).unlink()
        self.assertIn("missing", hd_items.check_package(sel, mod)[0])

    def test_bad_lock_json_and_shape(self):
        sel, mod, _files, lock = self.package()
        (mod / COMMON.ASSET_LOCK).write_text("{")
        self.assertIn("not valid JSON", hd_items.check_package(sel, mod)[0])
        lock["files"][0]["sha256"] = "XYZ"
        self.write_lock(mod, lock)
        self.assertTrue(any("sha256" in p for p in hd_items.check_package(sel, mod)))

    def test_wrong_set(self):
        sel, mod, _files, lock = self.package()
        lock["set"] = "other-set"
        self.write_lock(mod, lock)
        self.assertTrue(any("expected 'hd-items-v005'" in p for p in hd_items.check_package(sel, mod)))

    def test_lock_file_list_differs(self):
        sel, mod, _files, lock = self.package()
        dropped = lock["files"].pop()
        lock["files"].append({"path": f"{hd_items.ITEMS_PREFIX}zzz.sprite", "sha256": "0" * 64, "size": 1})
        self.write_lock(mod, lock)
        problems = hd_items.check_package(sel, mod)
        self.assertTrue(any(f"lacks {dropped['path']}" in p for p in problems))
        self.assertTrue(any("lists unexpected" in p and "zzz.sprite" in p for p in problems))

    def test_wrong_lock_counts(self):
        sel, mod, _files, lock = self.package()
        lock["counts"]["unwired"] = 0
        self.write_lock(mod, lock)
        self.assertTrue(any("counts differ" in p for p in hd_items.check_package(sel, mod)))

    def test_missing_file(self):
        sel, mod, files, _lock = self.package()
        victim = sorted(files)[0]
        (mod / victim).unlink()
        self.assertTrue(any(victim in p and "missing" in p for p in hd_items.check_package(sel, mod)))

    def test_hash_mismatch_with_lock(self):
        sel, mod, files, _lock = self.package()
        victim = sorted(files)[0]
        (mod / victim).write_bytes(files[victim] + b"\0")
        self.assertTrue(any(victim in p and "differs from" in p for p in hd_items.check_package(sel, mod)))

    def test_tampered_hd_pixels(self):
        sel, mod, files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.sprite"
        data = bytearray(files[rel])
        data[-1] ^= 0xFF
        self.replace_file(mod, lock, rel, bytes(data))
        problems = hd_items.check_package(sel, mod)
        self.assertEqual(problems, [f"{rel}: pixels differ from the canonical sprite"])

    def test_bad_hd_dimensions(self):
        sel, mod, _files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.sprite"
        self.replace_file(mod, lock, rel, spa1.encode(3, 10, bytes(3 * 10 * 4)))
        self.assertTrue(any("size is 3x10, expected 6x5" in p for p in hd_items.check_package(sel, mod)))

    def test_bad_lowend_dimensions(self):
        sel, mod, _files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.lowend.sprite"
        self.replace_file(mod, lock, rel, spa1.encode(6, 5, bytes(6 * 5 * 4)))
        self.assertTrue(any("size is 6x5, expected 3x2" in p for p in hd_items.check_package(sel, mod)))

    def test_lowend_single_frame(self):
        sel, mod, _files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.lowend.sprite"
        self.replace_file(mod, lock, rel, spa1.encode(3, 2, bytes(3 * 2 * 4), frames=1, frame_width=2))
        self.assertTrue(any("single full-width" in p for p in hd_items.check_package(sel, mod)))

    def test_not_a_sprite(self):
        sel, mod, _files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.sprite"
        self.replace_file(mod, lock, rel, b"nope")
        self.assertTrue(any(rel in p and "header needs" in p for p in hd_items.check_package(sel, mod)))

    def test_symlinked_package_file_is_unreadable(self):
        sel, mod, files, _lock = self.package()
        rel = sorted(files)[0]
        (mod / rel).unlink()
        (mod / rel).symlink_to(mod / sorted(files)[1])
        self.assertTrue(any(rel in p and "missing or unreadable" in p for p in hd_items.check_package(sel, mod)))

    def test_altered_lowend_pixels_with_regenerated_lock(self):
        sel, mod, files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.lowend.sprite"
        data = bytearray(files[rel])
        data[-1] ^= 0xFF
        self.replace_file(mod, lock, rel, bytes(data))
        self.assertEqual(hd_items.check_package(sel, mod), [f"{rel}: pixels differ from the canonical sprite"])

    def test_altered_header_tail_with_regenerated_lock(self):
        sel, mod, files, lock = self.package()
        rel = f"{hd_items.ITEMS_PREFIX}misc/test/a.sprite"
        data = bytearray(files[rel])
        data[36] ^= 0x01
        self.replace_file(mod, lock, rel, bytes(data))
        self.assertEqual(hd_items.check_package(sel, mod), [f"{rel}: bytes differ from the canonical sprite"])

    def test_counts_files_must_match_list(self):
        sel, mod, _files, lock = self.package()
        lock["counts"]["files"] += 1
        self.write_lock(mod, lock)
        self.assertTrue(any("counts.files" in p for p in hd_items.check_package(sel, mod)))

    def test_strict_lock_json(self):
        sel, mod, _files, lock = self.package()
        text = json.dumps(lock)
        cases = {
            "duplicate key": (text.replace('"set"', '"set": "x", "set"', 1).encode(), "repeats the key 'set'"),
            "NaN": (text.replace('"schemaVersion": 1', '"schemaVersion": NaN', 1).encode(), "non-JSON constant"),
            "deep nesting": (b"[" * 200000, "not valid JSON"),
            "over 1 MiB": (b"[" + b" " * hd_items.MAX_LOCK_BYTES + b"]", "larger than"),
        }
        for label, (blob, needle) in cases.items():
            with self.subTest(label):
                (mod / COMMON.ASSET_LOCK).write_bytes(blob)
                problems = hd_items.check_package(sel, mod)
                self.assertEqual(len(problems), 1)
                self.assertIn(needle, problems[0])

    def test_symlinked_ancestor_refused(self):
        manifest, files = synthetic()
        real_dir = self.root / "real-parent"
        real_dir.mkdir()
        sel_dir = write_selection(real_dir, manifest, files, "dir")
        sel_zip = write_selection(real_dir, manifest, files, "zip")
        linked = self.root / "linked-parent"
        linked.symlink_to(real_dir, target_is_directory=True)
        with self.assertRaisesRegex(HdItemsError, "traverses a symlink"):
            hd_items.load_selection(linked / sel_dir.name, expected=EXPECTED)
        with self.assertRaisesRegex(HdItemsError, "traverses a symlink"):
            hd_items.load_selection(linked / sel_zip.name, expected=EXPECTED)


@unittest.skipUnless(os.environ.get("D2MOD_HD_ITEMS"), "set D2MOD_HD_ITEMS to a real selection directory or zip")
class RealData(unittest.TestCase):
    def test_real_selection(self):
        sel = hd_items.load_selection(Path(os.environ["D2MOD_HD_ITEMS"]))
        files = hd_items.build_files(sel)
        lock = hd_items.lock_for(sel, files)
        self.assertEqual(COMMON.asset_lock_problems(lock), [])
        self.assertEqual(lock["counts"], {"visuals": 494, "selected": 96, "native": 398, "shrines": 20,
                                          "wired": 110, "unwired": 6, "files": 220})
        self.assertEqual(len(files), 220)
        cache = os.environ.get("D2MOD_HD_CACHE")
        if cache:
            for rel, data in files.items():
                self.assertEqual(hashlib.sha256((Path(cache) / rel).read_bytes()).hexdigest(), _sha(data), rel)
        with tempfile.TemporaryDirectory() as tmp:
            mod = Path(tmp)
            for rel, data in files.items():
                (mod / rel).parent.mkdir(parents=True, exist_ok=True)
                (mod / rel).write_bytes(data)
            (mod / COMMON.ASSET_LOCK).write_text(json.dumps(lock))
            self.assertEqual(hd_items.check_package(sel, mod), [])


if __name__ == "__main__":
    unittest.main()
