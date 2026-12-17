#!/usr/bin/env python3
"""Export a built D2R mod data tree as a `d2-mod` package (mod.toml + data/) for the Rust VFS layers."""
import argparse
import os
import shutil
import sys
import tomllib
from pathlib import Path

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
    if root.is_symlink():
        raise ExportError(f"source root must not be a symlink: {root}")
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


def export(source: Path, out: Path, mode: str) -> dict:
    if source.is_symlink():
        raise ExportError(f"source root must not be a symlink: {source}")
    source, out = source.resolve(), out.resolve()
    if out == source or source in out.parents or out in source.parents:
        raise ExportError("--out and --source must not contain each other")
    if out.exists() and not (_is_exporter_owned(out) or (out.is_dir() and not any(out.iterdir()))):
        raise ExportError(
            f"refusing to replace {out}: not an empty dir or an export_d2mod.py-owned package"
        )
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.parent / f".{out.name}.tmp-{os.getpid()}"
    old = out.parent / f".{out.name}.old-{os.getpid()}"
    if tmp.exists():
        shutil.rmtree(tmp)
    used = {"copy": 0, "hardlink": 0}
    try:
        (tmp / "data").mkdir(parents=True)
        wiki_rel = find_wiki_rel(source)
        (tmp / MARKER).write_text(MOD_TOML + (wiki_panel_toml(wiki_rel) if wiki_rel else ""), encoding="utf-8")
        made = set()
        for rel, ab in iter_files(source):
            normalize_virtual_path(rel)
            dst = tmp / "data" / rel
            if dst.parent not in made:
                dst.parent.mkdir(parents=True, exist_ok=True)
                made.add(dst.parent)
            used[place(ab, dst, mode)] += 1
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    moved_old = False
    try:
        if out.exists():
            out.rename(old)
            moved_old = True
        tmp.rename(out)
    except BaseException:
        if moved_old and old.exists() and not out.exists():
            old.rename(out)
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    if old.exists():
        shutil.rmtree(old)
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


def verify(out: Path):
    """Return (errors, counts) for an exported package."""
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
    stray = sorted(p.name for p in out.iterdir() if p.name not in (MARKER, "data")) if out.is_dir() else []
    if stray:
        errors.append(f"unexpected entries beside {MARKER} and data/: {stray}")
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
    args = ap.parse_args(argv)
    out = Path(args.out)
    try:
        if not args.verify_only:
            source = resolve_source(args.source)
            print(f"source: {source}\nout:    {out}\nmode:   {args.mode}")
            used = export(source, out, args.mode)
            print(f"exported {sum(used.values())} files (copied {used['copy']}, hardlinked {used['hardlink']})")
        errors, counts = verify(out)
    except ExportError as e:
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
