"""HD inventory sprite set: load a reviewed selection, build the sprite files, lock them and verify a package."""
from __future__ import annotations

import hashlib
import io
import json
import os
import stat
import sys
import zipfile
import zlib
from dataclasses import dataclass
from pathlib import Path

_HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(_HERE))
sys.path.insert(0, str(_HERE / "release"))

import common  # noqa: E402
import spa1  # noqa: E402

EXPECTED = {"visuals": 494, "selected": 96, "native": 398, "shrines": 20}
ITEMS_PREFIX = "data/hd/global/ui/items/"
SET_NAME = "hd-items-v005"
MANIFEST_NAME = "selection_manifest.json"
SPRITE_SUFFIX = ".sprite"
LOWEND_SUFFIX = ".lowend.sprite"
SOURCES = ("neon", "astra")
MAX_MANIFEST_BYTES = 16 << 20
MAX_PNG_BYTES = 32 << 20
MAX_LOCK_BYTES = 1 << 20
MAX_PNG_DIM = 4096
MAX_TOTAL_RGBA_BYTES = 256 << 20
ZIP_METHODS = (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)

_TOP_KEYS = {"policy", "native_excluded_count", "remaining_count", "astra_overrides", "sprites", "shrines"}
_SPRITE_KEYS = {"id", "subgroup", "source", "size", "sha256", "png", "wired_sprites"}
_SHRINE_KEYS = {"index", "name", "colour_name", "grey_dat_id", "sprite", "png", "sha256"}


class HdItemsError(ValueError):
    """A refusal or malformed selection or package; the message is one line."""


@dataclass(frozen=True, slots=True)
class SelectedSprite:
    id: str
    subgroup: str
    source: str
    size: tuple[int, int]
    sha256: str
    png: str
    wired: tuple[str, ...]
    png_bytes: bytes
    rgba: bytes


@dataclass(frozen=True, slots=True)
class SelectedShrine:
    index: int
    name: str
    colour_name: str
    grey_dat_id: int
    sprite: str
    png: str
    sha256: str
    size: tuple[int, int]
    png_bytes: bytes
    rgba: bytes


@dataclass(frozen=True, slots=True)
class Selection:
    policy: str
    native_count: int
    astra_overrides: tuple[str, ...]
    sprites: tuple[SelectedSprite, ...]
    shrines: tuple[SelectedShrine, ...]

    @property
    def visuals_count(self) -> int:
        return len(self.sprites) + self.native_count

    def targets(self) -> list[tuple[str, int, int, bytes]]:
        """Every wired target as (stem, width, height, rgba), sprites first, then shrines."""
        out = [(stem, *s.size, s.rgba) for s in self.sprites for stem in s.wired]
        out += [(sh.sprite, *sh.size, sh.rgba) for sh in self.shrines]
        return out


# ---------------------------------------------------------------- safe member access

def _member_problem(member) -> str | None:
    if not isinstance(member, str) or not member:
        return "member path is empty"
    if "\0" in member or "\\" in member:
        return f"member path {member!r} holds a NUL or backslash"
    if member.startswith("/"):
        return f"member path {member!r} is absolute"
    for segment in member.split("/"):
        if segment in ("", ".", "..") or ":" in segment:
            return f"member path {member!r} has an unsafe segment {segment!r}"
    return None


def _read_capped(handle, limit: int, what: str) -> bytes:
    data = handle.read(limit + 1)
    if len(data) > limit:
        raise HdItemsError(f"{what} is larger than {limit} bytes")
    return data


class _DirSource:
    def __init__(self, root: Path):
        self.root = Path(os.path.abspath(root))

    def read(self, member: str, limit: int) -> bytes:
        problem = _member_problem(member)
        if problem:
            raise HdItemsError(problem)
        current = self.root
        for segment in member.split("/"):
            current = current / segment
            try:
                mode = os.lstat(current).st_mode
            except OSError as exc:
                raise HdItemsError(f"member '{member}' is missing: {exc.strerror}") from exc
            if stat.S_ISLNK(mode):
                raise HdItemsError(f"member '{member}' goes through a symlink")
        if not stat.S_ISREG(mode):
            raise HdItemsError(f"member '{member}' is not a regular file")
        try:
            fd = os.open(current, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0))
        except OSError as exc:
            raise HdItemsError(f"member '{member}' cannot be opened: {exc.strerror}") from exc
        with os.fdopen(fd, "rb") as handle:
            if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
                raise HdItemsError(f"member '{member}' is not a regular file")
            return _read_capped(handle, limit, f"member '{member}'")

    def close(self) -> None:
        pass


class _ZipSource:
    def __init__(self, path: Path):
        try:
            self.zf = zipfile.ZipFile(path)
            infos = self.zf.infolist()
        except (OSError, zipfile.BadZipFile, EOFError, zlib.error, RuntimeError, NotImplementedError) as exc:
            raise HdItemsError(f"cannot open zip {path.name}: {exc}") from exc
        self.infos = {i.filename: i for i in infos}
        if len(self.infos) != len(infos):
            self.zf.close()
            raise HdItemsError("zip holds a member name twice")

    def read(self, member: str, limit: int) -> bytes:
        problem = _member_problem(member)
        if problem:
            raise HdItemsError(problem)
        info = self.infos.get(member)
        if info is None:
            raise HdItemsError(f"member '{member}' is missing from the zip")
        if info.is_dir() or stat.S_ISLNK(info.external_attr >> 16):
            raise HdItemsError(f"member '{member}' is not a regular file")
        if info.compress_type not in ZIP_METHODS:
            raise HdItemsError(f"member '{member}' uses compression method {info.compress_type}; only stored and deflate are accepted")
        if info.flag_bits & 0x1:
            raise HdItemsError(f"member '{member}' is encrypted")
        if info.file_size > limit:
            raise HdItemsError(f"member '{member}' is larger than {limit} bytes")
        try:
            with self.zf.open(info) as handle:
                return _read_capped(handle, limit, f"member '{member}'")
        except (OSError, zipfile.BadZipFile, EOFError, zlib.error, RuntimeError, NotImplementedError) as exc:
            raise HdItemsError(f"member '{member}' cannot be read from the zip: {exc}") from exc

    def close(self) -> None:
        self.zf.close()


def _open_source(path: Path):
    path = Path(path)
    abs_path = path if path.is_absolute() else Path(os.getcwd()) / path
    cur = Path(abs_path.anchor)
    for part in abs_path.parts[1:-1]:
        if part == ".":
            continue
        cur = cur / part
        try:
            part_mode = os.lstat(cur).st_mode
        except OSError:
            continue
        if stat.S_ISLNK(part_mode):
            raise HdItemsError(f"selection '{path.name}' traverses a symlink at '{cur.name}'")
    try:
        mode = os.lstat(path).st_mode
    except OSError as exc:
        raise HdItemsError(f"selection '{path.name}' is unreadable: {exc.strerror}") from exc
    if stat.S_ISLNK(mode):
        raise HdItemsError(f"selection '{path.name}' is a symlink")
    if stat.S_ISDIR(mode):
        return _DirSource(path)
    if stat.S_ISREG(mode):
        return _ZipSource(path)
    raise HdItemsError(f"selection '{path.name}' is neither a directory nor a zip file")


# ---------------------------------------------------------------- manifest parsing

def _strict_json(data: bytes, what: str):
    def pairs(items):
        out = {}
        for key, value in items:
            if key in out:
                raise HdItemsError(f"{what} repeats the key '{key}'")
            out[key] = value
        return out

    def constant(name):
        raise HdItemsError(f"{what} holds the non-JSON constant {name}")

    try:
        return json.loads(data, object_pairs_hook=pairs, parse_constant=constant)
    except HdItemsError:
        raise
    except (ValueError, RecursionError) as exc:
        raise HdItemsError(f"{what} is not valid JSON: {exc}") from exc


def _is_int(value) -> bool:
    return type(value) is int


def _is_text(value) -> bool:
    return isinstance(value, str) and value != ""


def _need_keys(obj, keys: set, what: str) -> None:
    if not isinstance(obj, dict) or set(obj) != keys:
        raise HdItemsError(f"{what} must be an object with exactly the keys {', '.join(sorted(keys))}")


def _stem_problem(stem) -> str | None:
    if not isinstance(stem, str) or not stem:
        return "wired target is empty"
    if stem.startswith("/") or "\\" in stem or not all(common.is_safe_segment(s) for s in stem.split("/")):
        return f"wired target {stem!r} is not a safe relative / path"
    low = stem.lower()
    if low.startswith(ITEMS_PREFIX) or low.endswith((SPRITE_SUFFIX, ".lowend")):
        return f"wired target {stem!r} must be a stem below {ITEMS_PREFIX} without a .sprite or .lowend suffix"
    return None


class _Budget:
    def __init__(self, total: int):
        self.left = total

    def take(self, amount: int, what: str) -> None:
        if amount > self.left:
            raise HdItemsError(f"{what}: decoded pixels exceed the {MAX_TOTAL_RGBA_BYTES} byte selection budget")
        self.left -= amount


def _decode_png(png_bytes: bytes, sha256: str, what: str, budget: _Budget,
                size: tuple[int, int] | None = None) -> tuple[int, int, bytes]:
    if not common.is_sha256_hex(sha256):
        raise HdItemsError(f"{what}: sha256 must be 64 lower-case hex characters")
    if hashlib.sha256(png_bytes).hexdigest() != sha256:
        raise HdItemsError(f"{what}: sha256 does not match the PNG bytes")
    Image = spa1.require_pillow()
    try:
        with Image.open(io.BytesIO(png_bytes)) as img:
            if img.format != "PNG":
                raise HdItemsError(f"{what}: not a PNG")
            if img.mode != "RGBA":
                raise HdItemsError(f"{what}: expected RGBA PNG, got {img.mode}")
            width, height = img.size
            if not (0 < width <= MAX_PNG_DIM and 0 < height <= MAX_PNG_DIM):
                raise HdItemsError(f"{what}: PNG is {width}x{height}, larger than {MAX_PNG_DIM} or empty")
            if size is not None and (width, height) != size:
                raise HdItemsError(f"{what}: PNG is {width}x{height} but the manifest says {size[0]}x{size[1]}")
            budget.take(width * height * 4, what)
            return width, height, img.tobytes()
    except HdItemsError:
        raise
    except (OSError, ValueError, SyntaxError, EOFError, zlib.error, Image.DecompressionBombError) as exc:
        raise HdItemsError(f"{what}: unreadable PNG: {exc}") from exc


def _load_sprite(raw, src, budget) -> SelectedSprite:
    _need_keys(raw, _SPRITE_KEYS, "a sprite entry")
    sid = raw["id"]
    if not _is_text(sid):
        raise HdItemsError("a sprite id must be a non-empty string")
    what = f"sprite '{sid}'"
    for key in ("subgroup", "png"):
        if not _is_text(raw[key]):
            raise HdItemsError(f"{what}: {key} must be a non-empty string")
    if raw["source"] not in SOURCES:
        raise HdItemsError(f"{what}: source must be one of {', '.join(SOURCES)}")
    size = raw["size"]
    if not (isinstance(size, list) and len(size) == 2 and all(_is_int(v) and v > 0 for v in size)):
        raise HdItemsError(f"{what}: size must be [width, height] of positive integers")
    wired = raw["wired_sprites"]
    if not isinstance(wired, list):
        raise HdItemsError(f"{what}: wired_sprites must be a list")
    for stem in wired:
        problem = _stem_problem(stem)
        if problem:
            raise HdItemsError(f"{what}: {problem}")
    if len(set(wired)) != len(wired):
        raise HdItemsError(f"{what}: wired_sprites repeats a target")
    png_bytes = src.read(raw["png"], MAX_PNG_BYTES)
    width, height, rgba = _decode_png(png_bytes, raw["sha256"], what, budget, (size[0], size[1]))
    return SelectedSprite(sid, raw["subgroup"], raw["source"], (width, height), raw["sha256"], raw["png"],
                          tuple(wired), png_bytes, rgba)


def _load_shrine(raw, src, budget) -> SelectedShrine:
    _need_keys(raw, _SHRINE_KEYS, "a shrine entry")
    index = raw["index"]
    if not _is_int(index) or index < 0:
        raise HdItemsError("a shrine index must be a non-negative integer")
    what = f"shrine {index}"
    for key in ("name", "colour_name", "png"):
        if not _is_text(raw[key]):
            raise HdItemsError(f"{what}: {key} must be a non-empty string")
    if not _is_int(raw["grey_dat_id"]) or raw["grey_dat_id"] < 0:
        raise HdItemsError(f"{what}: grey_dat_id must be a non-negative integer")
    problem = _stem_problem(raw["sprite"])
    if problem:
        raise HdItemsError(f"{what}: {problem}")
    png_bytes = src.read(raw["png"], MAX_PNG_BYTES)
    width, height, rgba = _decode_png(png_bytes, raw["sha256"], what, budget)
    return SelectedShrine(index, raw["name"], raw["colour_name"], raw["grey_dat_id"], raw["sprite"], raw["png"],
                          raw["sha256"], (width, height), png_bytes, rgba)


def _check_expected(expected: dict) -> dict:
    if not isinstance(expected, dict) or set(expected) != set(EXPECTED) or not all(_is_int(v) for v in expected.values()):
        raise HdItemsError(f"expected must map exactly {', '.join(EXPECTED)} to integers")
    return expected


def load_selection(path: Path, *, expected: dict[str, int] | None = None) -> Selection:
    """Load and fully verify a selection directory or zip; reads only the members the manifest names."""
    want = _check_expected(dict(EXPECTED if expected is None else expected))
    src = _open_source(path)
    try:
        manifest = _strict_json(src.read(MANIFEST_NAME, MAX_MANIFEST_BYTES), MANIFEST_NAME)
        _need_keys(manifest, _TOP_KEYS, MANIFEST_NAME)
        if not isinstance(manifest["policy"], str):
            raise HdItemsError("policy must be a string")
        for key in ("native_excluded_count", "remaining_count"):
            if not _is_int(manifest[key]) or manifest[key] < 0:
                raise HdItemsError(f"{key} must be a non-negative integer")
        for key in ("astra_overrides", "sprites", "shrines"):
            if not isinstance(manifest[key], list):
                raise HdItemsError(f"{key} must be a list")
        overrides = manifest["astra_overrides"]
        if not all(_is_text(o) for o in overrides) or len(set(overrides)) != len(overrides):
            raise HdItemsError("astra_overrides must hold unique non-empty strings")
        _check_counts(manifest, want)
        budget = _Budget(MAX_TOTAL_RGBA_BYTES)
        sprites = tuple(_load_sprite(raw, src, budget) for raw in manifest["sprites"])
        shrines = tuple(_load_shrine(raw, src, budget) for raw in manifest["shrines"])
    finally:
        src.close()
    _check_relations(manifest, sprites, shrines, want)
    return Selection(manifest["policy"], manifest["native_excluded_count"], tuple(overrides), sprites, shrines)


def _check_counts(manifest: dict, want: dict) -> None:
    sprites, shrines = len(manifest["sprites"]), len(manifest["shrines"])
    if sprites != want["selected"]:
        raise HdItemsError(f"selection holds {sprites} sprites, expected {want['selected']}")
    if manifest["remaining_count"] != want["selected"]:
        raise HdItemsError(f"remaining_count is {manifest['remaining_count']}, expected {want['selected']}")
    if manifest["native_excluded_count"] != want["native"]:
        raise HdItemsError(f"native_excluded_count is {manifest['native_excluded_count']}, expected {want['native']}")
    if sprites + manifest["native_excluded_count"] != want["visuals"]:
        raise HdItemsError(f"selected plus native is {sprites + manifest['native_excluded_count']}, expected {want['visuals']}")
    if shrines != want["shrines"]:
        raise HdItemsError(f"selection holds {shrines} shrines, expected {want['shrines']}")


def _check_relations(manifest: dict, sprites, shrines, want: dict) -> None:
    ids = [s.id for s in sprites]
    if len(set(ids)) != len(ids):
        raise HdItemsError("sprite ids are not unique")
    if sorted(manifest["astra_overrides"]) != sorted(s.id for s in sprites if s.source == "astra"):
        raise HdItemsError("astra_overrides does not match the sprites whose source is astra")
    if sorted(sh.index for sh in shrines) != list(range(want["shrines"])):
        raise HdItemsError(f"shrine indices must run 0..{want['shrines'] - 1} without gaps or repeats")
    seen: dict[str, str] = {}
    for owner, stem in [(f"sprite '{s.id}'", w) for s in sprites for w in s.wired] + \
            [(f"shrine {sh.index}", sh.sprite) for sh in shrines]:
        for path in (_hd_path(stem), _lowend_path(stem)):
            if path.lower() in seen:
                raise HdItemsError(f"output path '{path}' of {owner} collides with {seen[path.lower()]}")
            seen[path.lower()] = owner
    members = [s.png for s in sprites] + [sh.png for sh in shrines]
    if len(set(members)) != len(members):
        raise HdItemsError("two entries name the same PNG member")


# ---------------------------------------------------------------- build and lock

def _lowend_path(stem: str) -> str:
    return f"{ITEMS_PREFIX}{stem}{LOWEND_SUFFIX}"


def _hd_path(stem: str) -> str:
    return f"{ITEMS_PREFIX}{stem}{SPRITE_SUFFIX}"


def build_files(sel: Selection) -> dict[str, bytes]:
    """Every shipped sprite file as {relative path: bytes}: an HD and a half-size lowend sprite per wired target."""
    files: dict[str, bytes] = {}
    for stem, width, height, rgba in sel.targets():
        files[_hd_path(stem)] = spa1.encode(width, height, rgba)
        files[_lowend_path(stem)] = spa1.encode(*spa1.lowend(width, height, rgba))
    return files


def _counts(sel: Selection, file_count: int) -> dict[str, int]:
    wired = sum(len(s.wired) for s in sel.sprites) + len(sel.shrines)
    return {
        "visuals": sel.visuals_count,
        "selected": len(sel.sprites),
        "native": sel.native_count,
        "shrines": len(sel.shrines),
        "wired": wired,
        "unwired": sum(1 for s in sel.sprites if not s.wired),
        "files": file_count,
    }


def lock_for(sel: Selection, files: dict[str, bytes]) -> dict:
    """The `assets.lock.json` content for built files."""
    return {
        "schemaVersion": 1,
        "set": SET_NAME,
        "counts": _counts(sel, len(files)),
        "files": [
            {"path": p, "sha256": hashlib.sha256(b).hexdigest(), "size": len(b)}
            for p, b in sorted(files.items())
        ],
    }


# ---------------------------------------------------------------- package verification

def _read_package_file(src: _DirSource, rel: str) -> bytes | None:
    try:
        return src.read(rel, common.MAX_SPRITE_BYTES)
    except HdItemsError:
        return None


def _sprite_problems(rel: str, data: bytes, canonical: bytes) -> list[str]:
    try:
        head = spa1.header(data)
    except ValueError as exc:
        return [f"{rel}: {exc}"]
    want = spa1.header(canonical)
    problems = []
    if (head.width, head.height) != (want.width, want.height):
        problems.append(f"{rel}: size is {head.width}x{head.height}, expected {want.width}x{want.height}")
    if head.version != spa1.VERSION_RGBA8 or head.frames != 1 or head.frame_width != head.width:
        problems.append(f"{rel}: must be a single full-width version {spa1.VERSION_RGBA8} frame")
    if data[spa1.HEADER_STRUCT.size:] != canonical[spa1.HEADER_STRUCT.size:]:
        problems.append(f"{rel}: pixels differ from the canonical sprite")
    if not problems and data != canonical:
        problems.append(f"{rel}: bytes differ from the canonical sprite")
    return problems


def check_package(sel: Selection, mod_dir: Path) -> list[str]:
    """Every way `mod_dir` differs from this selection's canonical sprite files; empty means clean."""
    src = _DirSource(Path(mod_dir))
    try:
        lock = _strict_json(src.read(common.ASSET_LOCK, MAX_LOCK_BYTES), common.ASSET_LOCK)
    except HdItemsError as exc:
        return [str(exc)]
    problems = list(common.asset_lock_problems(lock))
    if problems:
        return problems
    if lock["set"] != SET_NAME:
        problems.append(f"{common.ASSET_LOCK}: set is '{lock['set']}', expected '{SET_NAME}'")
    canonical = build_files(sel)
    listed = {entry["path"]: entry for entry in lock["files"]}
    problems += [f"{common.ASSET_LOCK}: lacks {p}" for p in sorted(set(canonical) - set(listed))]
    problems += [f"{common.ASSET_LOCK}: lists unexpected {p}" for p in sorted(set(listed) - set(canonical))]
    if lock["counts"].get("files") != len(lock["files"]):
        problems.append(f"{common.ASSET_LOCK}: counts.files is not the number of listed files")
    if lock["counts"] != _counts(sel, len(canonical)):
        problems.append(f"{common.ASSET_LOCK}: counts differ from the selection")
    for rel in sorted(set(canonical) & set(listed)):
        data = _read_package_file(src, rel)
        if data is None:
            problems.append(f"{rel}: missing or unreadable")
            continue
        entry = listed[rel]
        if len(data) != entry["size"] or hashlib.sha256(data).hexdigest() != entry["sha256"]:
            problems.append(f"{rel}: size or sha256 differs from {common.ASSET_LOCK}")
            continue
        problems += _sprite_problems(rel, data, canonical[rel])
    return problems
