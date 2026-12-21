#!/usr/bin/env python3
"""Export a built D2R mod data tree as a `d2-mod` package (mod.toml + data/) for the Rust VFS layers."""
import argparse
import json
import os
import shutil
import stat
import struct
import sys
import tempfile
import tomllib
from pathlib import Path

_HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(_HERE))
sys.path.insert(0, str(_HERE / "release"))

import common  # noqa: E402
import hd_items as hd_items_mod  # noqa: E402
import spa1  # noqa: E402

DEFAULT_LOGIN_ART = _HERE / "brand" / "login"
LOGIN_ASSETS_DIR = "assets"
SPRITE_SUFFIX = ".sprite"
MAX_LOGIN_PNG_BYTES = 64 << 20
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
DEFAULT_SOURCE = Path(os.environ.get("D2MOD_SOURCE", "")) if os.environ.get("D2MOD_SOURCE") else None
DEFAULT_OUT = Path(os.environ.get("D2MOD_OUT", "/d2work/cache/d2r-rust/mods/median-xl-2012"))
SOURCE_CANDIDATES = ("work/mod/data", "work/mod", "build/data", "dist/data")

OWNERSHIP_HEADER = "# generated-by: export_d2mod.py\n"
MOD_TOML = (
    OWNERSHIP_HEADER +
    'id = "median-xl-2012"\n'
    'name = "Median XL 2012"\n'
    'version = "0.1.0"\n'
    'data_profile = "d2r34-extended"\n'
    'game_rules = "classic-113c"\n'
    "\n"
    "[[asset_overlays]]\n"
    'dir = "data"\n'
    'virtual_prefix = "data"\n'
    "priority = 0\n"
)
def find_wiki_rel(root: Path):
    for p in sorted(root.glob("*/wiki.tsv")):
        if p.is_file() and not p.is_symlink():
            return p.relative_to(root).as_posix()
    return None


def wiki_panel_entry(rel: str) -> dict:
    return {"id": "wiki", "title": "Wiki", "file": f"data/{rel}", "key": "J"}


def wiki_panel_toml(rel: str) -> str:
    return (
        "\n"
        "[[reference_panels]]\n"
        'id = "wiki"\n'
        'title = "Wiki"\n'
        f'file = "data/{rel}"\n'
        'key = "J"\n'
    )


EXPECTED_META = {"id": "median-xl-2012", "name": "Median XL 2012", "version": "0.1.0",
                 "data_profile": "d2r34-extended", "game_rules": "classic-113c"}
EXPECTED_OVERLAY = {"dir": "data", "virtual_prefix": "data", "priority": 0}

JUNK_NAMES = {".ds_store", "thumbs.db", "desktop.ini"}
JUNK_SUFFIXES = (".bak", ".tmp", ".orig", ".rej", ".swp", ".dll", ".pdb", "~")
MARKER = "mod.toml"
PACKAGE_ENTRIES = (MARKER, "data", common.CLIENT_JSON, LOGIN_ASSETS_DIR, common.ASSET_LOCK)


class ExportError(Exception):
    pass


def is_junk(name: str) -> bool:
    low = name.lower()
    return low in JUNK_NAMES or low.endswith(JUNK_SUFFIXES)


def normalize_virtual_path(rel: str) -> str:
    """Mirror of d2-mod normalize_virtual_asset_path: returns the lowercase lookup key or raises ValueError."""
    if not rel:
        raise ValueError("empty path")
    if "\\" in rel:
        raise ValueError("backslash (forward slashes only)")
    if rel.startswith("/"):
        raise ValueError("leading slash")
    if any(ord(c) < 0x20 or ord(c) == 0x7F for c in rel):
        raise ValueError("control character or NUL")
    segments = rel.split("/")
    if len(segments[0]) >= 2 and segments[0][0].isascii() and segments[0][0].isalpha() and segments[0][1] == ":":
        raise ValueError("Windows drive letter")
    for seg in segments:
        if seg == "":
            raise ValueError("empty segment")
        if seg in (".", ".."):
            raise ValueError(f"'{seg}' segment")
    return "".join(c.lower() if c.isascii() else c for c in rel)


def _check_no_symlink_steps(base: Path, rel: str):
    cur = base
    for part in Path(rel).parts:
        cur = cur / part
        if cur.is_symlink():
            raise ExportError(f"source path component must not be a symlink: {cur}")


def resolve_source(arg):
    root = Path(arg) if arg else DEFAULT_SOURCE
    if root is None:
        raise ExportError("pass --source <path> (or set D2MOD_SOURCE) pointing to the built data/ tree or its parent")
    _check_no_symlink_components(root, "source root")
    p = root.resolve()
    if p.name == "data" and p.is_dir():
        return p
    for cand in SOURCE_CANDIDATES:
        _check_no_symlink_steps(p, cand)
        c = p / cand
        if c.name == "data" and (c / "global" / "excel").is_dir():
            return c.resolve()
    if (p / "data").is_symlink():
        raise ExportError(f"discovered data/ directory must not be a symlink: {p / 'data'}")
    if (p / "data").is_dir():
        return (p / "data").resolve()
    raise ExportError(f"--source {p} is not a data/ tree and contains no built data/ child")


def iter_files(root: Path):
    """Yield (relative posix path, absolute Path) for regular files in sorted order, no junk or escaping symlinks."""
    real_root = root.resolve()
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        dirnames.sort()
        for name in list(dirnames):
            ab = Path(dirpath) / name
            if ab.is_symlink():
                raise ExportError(f"unsupported symlink in source tree: {ab.relative_to(root).as_posix()}")
        for name in sorted(filenames):
            if is_junk(name):
                continue
            ab = Path(dirpath) / name
            if ab.is_symlink():
                real = Path(os.path.realpath(ab))
                if real != real_root and real_root not in real.parents:
                    raise ExportError(f"source symlink escapes source root: {ab.relative_to(root).as_posix()} -> {real}")
                raise ExportError(f"unsupported symlink in source tree: {ab.relative_to(root).as_posix()}")
            yield ab.relative_to(root).as_posix(), ab


def place(src: Path, dst: Path, mode: str) -> str:
    """Copy or hardlink src to dst, returning the mode actually used (hardlink falls back to copy)."""
    if mode == "hardlink":
        try:
            os.link(src, dst)
            return "hardlink"
        except OSError:
            pass
    shutil.copyfile(src, dst)
    shutil.copystat(src, dst)
    return "copy"


def _is_exporter_owned(out: Path) -> bool:
    marker = out / MARKER
    if not marker.is_file() or marker.is_symlink():
        return False
    try:
        return marker.read_text(encoding="utf-8").startswith(OWNERSHIP_HEADER)
    except OSError:
        return False


def _open_regular(path: Path, what: str):
    """Open `path` read-only without following a symlink; (handle or None, problem or None)."""
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError as e:
        return None, f"cannot read {what} {path}: {e.strerror or e}"
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        os.close(fd)
        return None, f"{what} must be a regular file, not a directory: {path}"
    return os.fdopen(fd, "rb"), None


def _read_regular(path: Path, limit: int, what: str) -> bytes:
    handle, problem = _open_regular(path, what)
    if problem:
        raise ExportError(problem)
    with handle:
        data = handle.read(limit + 1)
    if len(data) > limit:
        raise ExportError(f"{what} {path} is larger than {limit} bytes")
    return data


def _write_new(dst: Path, data: bytes) -> bool:
    """Replace `dst` with a freshly created file, so no existing hardlink is ever written through; True if one was replaced."""
    replaced = os.path.lexists(dst)
    if replaced:
        os.unlink(dst)
    fd = os.open(dst, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    with os.fdopen(fd, "wb") as handle:
        handle.write(data)
    return replaced


def _login_stem(layer: str, rel: str) -> str:
    parts = rel.split("/")
    stem = parts[1][:-len(SPRITE_SUFFIX)] if len(parts) == 2 and parts[1].endswith(SPRITE_SUFFIX) else ""
    if parts[0] != LOGIN_ASSETS_DIR or not stem or not common.is_safe_segment(stem):
        raise ExportError(f"login.{layer}.sprite {rel!r} must be {LOGIN_ASSETS_DIR}/<name>{SPRITE_SUFFIX} with a safe name")
    return stem


def _encode_login_png(png_path: Path, layer: str) -> bytes:
    data = _read_regular(png_path, MAX_LOGIN_PNG_BYTES, f"login.{layer} PNG")
    if data[:8] != PNG_SIGNATURE or data[12:16] != b"IHDR":
        raise ExportError(f"login.{layer} PNG {png_path} is not a PNG file")
    width, height = struct.unpack(">II", data[16:24])
    if width > common.MAX_LOGIN_DIM or height > common.MAX_LOGIN_DIM:
        raise ExportError(f"login.{layer} PNG is {width}x{height}, over the {common.MAX_LOGIN_DIM} pixel limit")
    try:
        sprite = spa1.encode(*spa1.png_rgba(data))
    except (ValueError, OSError, EOFError, RuntimeError, SyntaxError) as e:
        raise ExportError(f"login.{layer} PNG {png_path} cannot be decoded: {e}") from e
    if len(sprite) > common.MAX_SPRITE_BYTES:
        raise ExportError(f"login.{layer} sprite is {len(sprite)} bytes, over the {common.MAX_SPRITE_BYTES} byte limit")
    return sprite


def _check_no_symlink_components(path: Path, label: str) -> None:
    """Reject `path` if it or any ancestor directory component is a symlink (checked before resolve)."""
    raw = Path(path)
    abs_path = raw if raw.is_absolute() else Path(os.getcwd()) / raw
    # Walk from root downward without resolving symlinks; normalize '.' only.
    cur = Path(abs_path.anchor)
    for part in abs_path.parts[1:]:
        if part == ".":
            continue
        cur = cur / part
        try:
            mode = os.lstat(cur).st_mode
        except OSError:
            continue
        if stat.S_ISLNK(mode):
            raise ExportError(f"{label} must not traverse a symlink: {cur}")


def prepare_login_art(login_art: Path) -> tuple[bytes, dict[str, bytes]]:
    """(client.json bytes, {sprite stem: SpA1 bytes}) for a login art dir of client.json plus one <stem>.png per sprite."""
    login_art = Path(login_art)
    _check_no_symlink_components(login_art, "login art")
    if login_art.is_symlink() or not login_art.is_dir():
        raise ExportError(f"login art must be a real directory, not a symlink: {login_art}")
    raw = _read_regular(login_art / common.CLIENT_JSON, common.MAX_CLIENT_JSON_BYTES, f"login art {common.CLIENT_JSON}")
    try:
        problems, layers = common.client_json_problems(raw)
    except RecursionError:
        problems, layers = [f"{common.CLIENT_JSON} is nested too deeply"], {}
    if problems:
        raise ExportError(f"login art {common.CLIENT_JSON}: " + "; ".join(problems))
    if not layers:
        raise ExportError(f"login art {common.CLIENT_JSON} declares no login.backdrop or login.logo sprite")
    sprites: dict[str, bytes] = {}
    for layer, (rel, frame) in sorted(layers.items()):
        stem = _login_stem(layer, rel)
        if frame != 0:
            raise ExportError(f"login.{layer}.frame is {frame}, exported login sprites hold the single frame 0")
        if stem not in sprites:
            sprites[stem] = _encode_login_png(login_art / f"{stem}.png", layer)
    return raw, sprites


def _overlay_hd_items(tmp: Path, files: dict[str, bytes], existing: dict[str, str]) -> tuple[int, int]:
    """Write `files` below `tmp` as new files, returning (added, replaced); `existing` maps lower-case paths to their on-disk spelling."""
    added = replaced = 0
    for rel, sprite in files.items():
        dst = tmp / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        prior = existing.get(rel.lower())
        if prior is not None and prior != rel:
            os.unlink(tmp / prior)
            replaced += 1
            _write_new(dst, sprite)
        elif _write_new(dst, sprite):
            replaced += 1
        else:
            added += 1
    return added, replaced


def _source_entries(source: Path) -> list[tuple[str, Path]]:
    """Every exportable (relative path, file) of `source`, refusing paths that collide once case-folded."""
    entries = list(iter_files(source))
    files: dict[str, str] = {}
    dirs: dict[str, str] = {}
    for rel, _ in entries:
        try:
            key = normalize_virtual_path(rel)
        except ValueError as e:
            raise ExportError(f"invalid virtual path data/{rel}: {e}") from e
        if key in files:
            raise ExportError(f"source paths collide case-insensitively: data/{files[key]} vs data/{rel}")
        files[key] = rel
        parts = rel.split("/")
        for i in range(1, len(parts)):
            dirs.setdefault(key.rsplit("/", len(parts) - i)[0], "/".join(parts[:i]))
    for key, rel in dirs.items():
        if key in files:
            raise ExportError(f"source paths collide case-insensitively: data/{files[key]} vs directory data/{rel}")
    return entries


def _overlaps(a: Path, b: Path) -> bool:
    return a == b or a in b.parents or b in a.parents


def _swap_into_place(stage: Path, out: Path) -> None:
    """Move `stage` to `out`, keeping the previous package in an exclusively created holder until the swap succeeded."""
    if not os.path.lexists(out):
        stage.rename(out)
        return
    holder = Path(tempfile.mkdtemp(dir=out.parent, prefix=f".{out.name}.bak."))
    prev = holder / "prev"
    try:
        out.rename(prev)
        try:
            stage.rename(out)
        except BaseException:
            if not os.path.lexists(out):
                prev.rename(out)
            raise
    finally:
        if not os.path.lexists(prev):
            shutil.rmtree(holder, ignore_errors=True)
    shutil.rmtree(holder, ignore_errors=True)


def export(source: Path, out: Path, mode: str, *, login_art: Path | None = None, hd_items: Path | None = None,
           hd_expected: dict[str, int] | None = None, require_login: bool = False) -> dict:
    """Export the package; the result counts files per placement mode, plus login_sprites and hd_added/hd_replaced when used.

    The package is staged and verified before it replaces `out`, so a refusal leaves any previous package untouched."""
    _check_no_symlink_components(source, "source root")
    _check_no_symlink_components(out, "--out")
    if login_art is not None:
        _check_no_symlink_components(login_art, "login art")
    if hd_items is not None:
        _check_no_symlink_components(hd_items, "hd items")
    if require_login and login_art is None:
        raise ExportError("--require-login cannot be used without login art")
    source, out = source.resolve(), out.resolve()
    if out == source or source in out.parents or out in source.parents:
        raise ExportError("--out and --source must not contain each other")
    for what, path in (("login art", login_art), ("hd items", hd_items)):
        if path is not None and _overlaps(out, Path(path).resolve()):
            raise ExportError(f"--out and {what} must not contain each other")
    if out.exists() and not (_is_exporter_owned(out) or (out.is_dir() and not any(out.iterdir()))):
        raise ExportError(
            f"refusing to replace {out}: not an empty dir or an export_d2mod.py-owned package"
        )
    login = prepare_login_art(login_art) if login_art is not None else None
    selection = hd_files = hd_lock = None
    if hd_items is not None:
        try:
            selection = hd_items_mod.load_selection(hd_items, expected=hd_expected)
        except hd_items_mod.HdItemsError as e:
            raise ExportError(f"hd items {hd_items}: {e}") from e
        hd_files = hd_items_mod.build_files(selection)
        hd_lock = hd_items_mod.lock_for(selection, hd_files)
    entries = _source_entries(source)
    out.parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(dir=out.parent, prefix=f".{out.name}.stage."))
    used = {"copy": 0, "hardlink": 0}
    try:
        os.chmod(stage, 0o755)
        (stage / "data").mkdir()
        wiki_rel = find_wiki_rel(source)
        (stage / MARKER).write_text(MOD_TOML + (wiki_panel_toml(wiki_rel) if wiki_rel else ""), encoding="utf-8")
        made = set()
        placed = {}
        for rel, ab in entries:
            dst = stage / "data" / rel
            if dst.parent not in made:
                dst.parent.mkdir(parents=True, exist_ok=True)
                made.add(dst.parent)
            used[place(ab, dst, mode)] += 1
            placed[f"data/{rel}".lower()] = f"data/{rel}"
        if login is not None:
            client_bytes, login_sprites = login
            _write_new(stage / common.CLIENT_JSON, client_bytes)
            (stage / LOGIN_ASSETS_DIR).mkdir()
            for stem, sprite in login_sprites.items():
                _write_new(stage / LOGIN_ASSETS_DIR / f"{stem}{SPRITE_SUFFIX}", sprite)
            used["login_sprites"] = len(login_sprites)
        if hd_files is not None:
            used["hd_added"], used["hd_replaced"] = _overlay_hd_items(stage, hd_files, placed)
            _write_new(stage / common.ASSET_LOCK, (json.dumps(hd_lock, indent=2, ensure_ascii=False) + "\n").encode("utf-8"))
        errors, _ = _verify_package(stage, selection, None, require_login or (login_art is not None))
        if errors:
            raise ExportError(f"staged package failed verification ({len(errors)} errors): " + "; ".join(errors[:5]))
        _swap_into_place(stage, out)
    except BaseException:
        shutil.rmtree(stage, ignore_errors=True)
        raise
    return used


def categorise(rel: str, counts: dict):
    low = rel.lower()
    ext = low.rsplit(".", 1)[-1] if "." in low.rsplit("/", 1)[-1] else ""
    counts["total"] += 1
    if ext == "txt":
        counts["txt_all"] += 1
        if low.startswith("global/excel/"):
            counts["txt_excel"] += 1
    elif ext == "json":
        counts["json_all"] += 1
        if low.startswith("local/lng/strings/"):
            counts["json_strings"] += 1
    elif ext in ("model", "particles", "ds1", "dt1", "sprite", "flac"):
        counts[ext] += 1


def _verify_data(out: Path):
    """Return (errors, counts) for the mod.toml and data/ part of an exported package."""
    errors = []
    counts = dict.fromkeys(("total", "txt_excel", "txt_all", "model", "particles", "ds1", "dt1", "sprite", "flac",
                            "json_strings", "json_all"), 0)
    out = out.resolve()
    toml_path = out / MARKER
    try:
        meta = tomllib.loads(toml_path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as e:
        return [f"{MARKER}: {e}"], counts
    for key, want in EXPECTED_META.items():
        if meta.get(key) != want:
            errors.append(f"{MARKER}: {key} = {meta.get(key)!r}, expected {want!r}")
    overlays = meta.get("asset_overlays")
    if not (isinstance(overlays, list) and len(overlays) == 1 and isinstance(overlays[0], dict)):
        errors.append(f"{MARKER}: asset_overlays must hold exactly one table")
    else:
        for key, want in EXPECTED_OVERLAY.items():
            if overlays[0].get(key) != want or type(overlays[0].get(key)) is not type(want):
                errors.append(f"{MARKER}: asset_overlays[0].{key} = {overlays[0].get(key)!r}, expected {want!r}")
    stray = sorted(p.name for p in out.iterdir() if p.name not in PACKAGE_ENTRIES) if out.is_dir() else []
    if stray:
        errors.append(f"unexpected entries beside {', '.join(PACKAGE_ENTRIES)}: {stray}")
    root = out / "data"
    if root.is_symlink():
        return errors + [f"data/ overlay root must not be a symlink: {root} -> {os.path.realpath(root)}"], counts
    if not root.is_dir():
        return errors + ["data/ directory missing"], counts
    wiki_rel = find_wiki_rel(root)
    panels = meta.get("reference_panels")
    if wiki_rel is not None:
        expected = wiki_panel_entry(wiki_rel)
        if not (isinstance(panels, list) and expected in panels):
            errors.append(f"{MARKER}: reference_panels missing wiki entry for data/{wiki_rel}")
    elif panels:
        for panel in panels:
            rel_file = panel.get("file") if isinstance(panel, dict) else None
            if not isinstance(rel_file, str) or not (out / rel_file).is_file():
                errors.append(f"{MARKER}: reference_panels file missing: {rel_file!r}")
    seen = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        for name in dirnames + filenames:
            ab = Path(dirpath) / name
            rel = ab.relative_to(root).as_posix()
            if ab.is_symlink():
                real = Path(os.path.realpath(ab))
                if real != root and root not in real.parents:
                    errors.append(f"symlink escapes overlay root: data/{rel} -> {real}")
                elif not ab.is_dir():
                    errors.append(f"symlink in overlay (use copy/hardlink): data/{rel}")
        for name in sorted(filenames):
            ab = Path(dirpath) / name
            rel = ab.relative_to(root).as_posix()
            if ab.is_symlink():
                continue
            try:
                key = normalize_virtual_path(rel)
            except ValueError as e:
                errors.append(f"invalid virtual path data/{rel}: {e}")
                continue
            if is_junk(name):
                errors.append(f"junk file exported: data/{rel}")
            if key in seen:
                errors.append(f"case-insensitive collision: data/{seen[key]} vs data/{rel}")
            else:
                seen[key] = rel
            categorise(rel, counts)
    return errors, counts


def _file_problem(out: Path, rel: str) -> str | None:
    """Why `rel` below `out` is not a regular file reached without a symlink, or None."""
    cur = out
    for part in rel.split("/"):
        cur = cur / part
        try:
            mode = os.lstat(cur).st_mode
        except OSError:
            return f"{rel}: missing"
        if stat.S_ISLNK(mode):
            return f"{rel}: must not be a symlink"
    return None if stat.S_ISREG(mode) else f"{rel}: not a regular file"


def _read_package_file(out: Path, rel: str, limit: int) -> tuple[bytes | None, str | None]:
    problem = _file_problem(out, rel)
    if problem:
        return None, problem
    handle, problem = _open_regular(out / rel, rel)
    if problem:
        return None, f"{rel}: {problem}"
    with handle:
        data = handle.read(limit + 1)
    return (None, f"{rel}: larger than {limit} bytes") if len(data) > limit else (data, None)


def _login_sprite_problems(out: Path, layer: str, rel: str, frame: int) -> list[str]:
    try:
        _login_stem(layer, rel)
    except ExportError as e:
        return [str(e)]
    data, problem = _read_package_file(out, rel, common.MAX_SPRITE_BYTES)
    if problem:
        return [f"login.{layer}.sprite {problem}"]
    head, error = common.spa1_header(data)
    if error:
        return [f"{rel}: {error}"]
    width, height, frames = head["frame_width"], head["height"], head["frames"]
    if not (width > 0 and head["strip_width"] > 0 and height > 0 and frames > 0):
        return [f"{rel}: zero dimension ({width}x{height}, {frames} frames)"]
    problems = []
    if frame >= frames:
        problems.append(f"{rel}: login.{layer}.frame {frame} is not below the {frames} frames")
    if width > common.MAX_LOGIN_DIM or height > common.MAX_LOGIN_DIM:
        problems.append(f"{rel}: {width}x{height} frame is over the {common.MAX_LOGIN_DIM} pixel limit")
    return problems


def _unreferenced_assets(out: Path, referenced: set[str]) -> list[str]:
    allowed_dirs = {LOGIN_ASSETS_DIR}
    for rel in referenced:
        parts = rel.split("/")
        allowed_dirs.update("/".join(parts[:i]) for i in range(1, len(parts)))
    problems = []
    for dirpath, dirnames, filenames in os.walk(out / LOGIN_ASSETS_DIR, followlinks=False):
        dirnames.sort()
        for name in dirnames + sorted(filenames):
            ab = Path(dirpath) / name
            rel = ab.relative_to(out).as_posix()
            real_dir = ab.is_dir() and not ab.is_symlink()
            if rel not in (allowed_dirs if real_dir else referenced):
                problems.append(f"{LOGIN_ASSETS_DIR}/ holds {rel}, which {common.CLIENT_JSON} does not reference")
    return problems


def _has_service_name(raw: bytes) -> bool:
    try:
        login = json.loads(raw.decode("utf-8")).get("login")
    except (UnicodeDecodeError, ValueError, RecursionError, AttributeError):
        return False
    name = login.get("serviceName") if isinstance(login, dict) else None
    return isinstance(name, str) and bool(name.strip())


def _login_problems(out: Path, require_login: bool) -> list[str]:
    client, assets = out / common.CLIENT_JSON, out / LOGIN_ASSETS_DIR
    assets_present = os.path.lexists(assets)
    if not os.path.lexists(client):
        problems = [f"{LOGIN_ASSETS_DIR}/ exists without {common.CLIENT_JSON}"] if assets_present else []
        if require_login:
            problems.append(f"{common.CLIENT_JSON} is missing but login art is required")
        return problems
    raw, problem = _read_package_file(out, common.CLIENT_JSON, common.MAX_CLIENT_JSON_BYTES)
    if problem:
        return [problem]
    try:
        problems, layers = common.client_json_problems(raw)
    except RecursionError:
        return [f"{common.CLIENT_JSON} is nested too deeply"]
    if problems:
        return problems
    if require_login:
        problems += [f"{common.CLIENT_JSON} lacks login.{name} (login art is required)"
                     for name in ("backdrop", "logo") if name not in layers]
        if not _has_service_name(raw):
            problems.append(f"{common.CLIENT_JSON} lacks login.serviceName (login art is required)")
    for layer, (rel, frame) in sorted(layers.items()):
        problems += _login_sprite_problems(out, layer, rel, frame)
    if assets_present:
        if assets.is_symlink() or not assets.is_dir():
            problems.append(f"{LOGIN_ASSETS_DIR} must be a real directory")
        else:
            problems += _unreferenced_assets(out, {rel for rel, _ in layers.values()})
    return problems


def _strict_json(raw: bytes):
    """json.loads of UTF-8 `raw` rejecting duplicate keys at any depth and non-finite numbers."""
    def pairs(items):
        seen = set()
        for key, _ in items:
            if key in seen:
                raise ValueError(f"duplicate JSON key '{key}'")
            seen.add(key)
        return dict(items)

    def constant(name):
        raise ValueError(f"non-finite number {name}")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=pairs, parse_constant=constant)


def _load_lock(out: Path) -> tuple[dict | None, list[str]]:
    raw, problem = _read_package_file(out, common.ASSET_LOCK, common.MAX_CLIENT_JSON_BYTES)
    if problem:
        return None, [problem]
    try:
        lock = _strict_json(raw)
    except RecursionError:
        return None, [f"{common.ASSET_LOCK} is not valid JSON (nested too deeply)"]
    except (UnicodeDecodeError, ValueError) as e:
        return None, [f"{common.ASSET_LOCK} is not valid JSON: {e}"]
    problems = common.asset_lock_problems(lock)
    if not problems:
        counted = lock["counts"].get("files")
        if counted is not None and counted != len(lock["files"]):
            problems.append(f"{common.ASSET_LOCK}: counts.files {counted} != {len(lock['files'])} listed files")
    return (None if problems else lock), problems


def _lock_problems(out: Path, selection, load_error: str | None) -> list[str]:
    if load_error:
        return [load_error]
    if selection is None and not os.path.lexists(out / common.ASSET_LOCK):
        return []
    lock, problems = _load_lock(out)
    if lock is None:
        return problems
    if selection is not None:
        return hd_items_mod.check_package(selection, out)
    for entry in lock["files"]:
        data, problem = _read_package_file(out, entry["path"], common.MAX_SPRITE_BYTES)
        if problem:
            problems.append(problem)
        elif len(data) != entry["size"] or common.sha256_bytes(data) != entry["sha256"]:
            problems.append(f"{entry['path']}: size or sha256 differs from {common.ASSET_LOCK}")
    return problems


def _verify_package(out: Path, selection, load_error: str | None, require_login: bool):
    errors, counts = _verify_data(out)
    out = Path(out).resolve()
    errors += _login_problems(out, require_login)
    errors += _lock_problems(out, selection, load_error)
    return errors, counts


def verify(out: Path, *, hd_items: Path | None = None, hd_expected: dict[str, int] | None = None,
           require_login: bool = False):
    """Return (errors, counts) for an exported package, including its login art and assets.lock.json when present."""
    selection = load_error = None
    if hd_items is not None:
        try:
            selection = hd_items_mod.load_selection(hd_items, expected=hd_expected)
        except hd_items_mod.HdItemsError as e:
            load_error = f"hd items {hd_items}: {e}"
    return _verify_package(out, selection, load_error, require_login)


def print_counts(counts: dict):
    for key, val in counts.items():
        print(f"  {key:13s} {val}")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--source", help="built data/ tree, or its parent (or set D2MOD_SOURCE)")
    ap.add_argument("--out", default=str(DEFAULT_OUT), help=f"package dir (default {DEFAULT_OUT})")
    ap.add_argument("--mode", choices=("copy", "hardlink"), default="copy",
                    help="copy (default) or hardlink with per-file fallback to copy; never symlinks")
    ap.add_argument("--verify-only", "--verify", dest="verify_only", action="store_true",
                    help="only validate an existing package at --out")
    hd_env = os.environ.get("D2MOD_HD_ITEMS")
    ap.add_argument("--hd-items", type=Path, default=Path(hd_env) if hd_env else None,
                    help="reviewed HD item selection dir or zip to overlay and verify (default: $D2MOD_HD_ITEMS)")
    login = ap.add_mutually_exclusive_group()
    login.add_argument("--login-art", type=Path, default=DEFAULT_LOGIN_ART,
                       help=f"login art dir with client.json and its PNGs (default {DEFAULT_LOGIN_ART})")
    login.add_argument("--no-login-art", action="store_true", help="export without login art")
    ap.add_argument("--require-login", action="store_true",
                    help="verify fails unless client.json holds valid backdrop and logo sprites (implied when exporting login art)")
    args = ap.parse_args(argv)
    out = Path(args.out)
    login_art = None if args.no_login_art else args.login_art
    require_login = args.require_login
    try:
        if not args.verify_only:
            source = resolve_source(args.source)
            print(f"source: {source}\nout:    {out}\nmode:   {args.mode}")
            used = export(source, out, args.mode, login_art=login_art, hd_items=args.hd_items,
                          require_login=require_login)
            print(f"exported {used['copy'] + used['hardlink']} files (copied {used['copy']}, hardlinked {used['hardlink']})")
            if login_art is None:
                print("login art: none")
            else:
                print(f"login art: {used['login_sprites']} sprites from {login_art}")
                require_login = True
            if args.hd_items is None:
                print("hd items: none")
            else:
                added, replaced = used["hd_added"], used["hd_replaced"]
                print(f"hd items: added {added}, replaced {replaced}, total {added + replaced} files from {args.hd_items}")
        errors, counts = verify(out, hd_items=args.hd_items, require_login=require_login)
    except (ExportError, hd_items_mod.HdItemsError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    print(f"verify {out}:")
    print_counts(counts)
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        print(f"verify FAILED ({len(errors)} errors)", file=sys.stderr)
        return 1
    print(f"verify OK: {MARKER} parses, {counts['total']} files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
