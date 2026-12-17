#!/usr/bin/env python3
"""Generate the `median-xl-2012-runeletters` d2-mod package: string keys for the rune letters of Median's Great Runes.

Finding F5 (checked on d2r-engine f7748cd, d2r-client fbae3b9): the Rust tooltip does NOT fall back to the raw gems.txt
`letter` cell. d2r-assets/src/item_catalog.rs:944-958 looks the cell up as a string key (namespaced mod files, then
item-names / item-runes / item-nameaffixes) and drops a rune without text (`lookup(key).filter(non-empty)?`), and
d2r-client/src/live_items.rs:2235 (`entry.rune_letter.as_deref()?`) then drops the whole letter line of the item. So every
runeword holding a Great Rune whose cell has no string key shows no rune letters. This pack gives those cells a key in a
namespaced string overlay (`data/local/lng/strings/<namespace>/*.json`, read by item_catalog.rs:850-875, :930-942). The
`[[localization_overrides]]` hook is not used: the item catalog never calls `localization.resolve`.

A cell is left out when its text would also change another table's key: the namespaced files feed the UI string table
(d2r-ui assets.rs:385-392) too, so `No` / `On` (ui.json "NO" / "ON", used as `@No` / `@On` by layouts) cannot be keyed.
Those two runes stay unresolved until item_catalog.rs falls back to the raw cell, as the C++ oracle does
(plugin/src/rune_letters_logic.h `UseCell` in the mod source tree).
"""
import argparse
import json
import os
import re
import shutil
import sys
import tomllib
from pathlib import Path

PACK_ID = "median-xl-2012-runeletters"
CORE_MOD_ID = "median-xl-2012"
DEFAULT_OUT = Path(os.environ.get("D2MOD_OUT_ROOT", "/d2work/cache/d2r-rust/mods")) / PACK_ID
DEFAULT_SOURCE = Path(os.environ["RUNELETTERS_SOURCE"]) if os.environ.get("RUNELETTERS_SOURCE") else None
DEFAULT_BASE_STRINGS = Path(os.environ["RUNELETTERS_BASE_STRINGS"]) if os.environ.get("RUNELETTERS_BASE_STRINGS") else None

OWNERSHIP_HEADER = "# generated-by: rune_letters_pack.py\n"
MARKER = "mod.toml"
STRINGS_REL = f"data/local/lng/strings/{PACK_ID}/rune_letters.json"
GEMS_REL = "global/excel/gems.txt"
SOURCE_STRINGS_REL = "local/lng/strings"
# item_catalog.rs STRING_FILES: the retail tables the catalog resolves a rune letter key in
CATALOG_STRING_FILES = ("item-names.json", "item-runes.json", "item-nameaffixes.json")
LANGUAGE = "enUS"

# rune_letters_logic.h IsD2RLetterKey: D2R's own keys r01L .. r33L, any case
D2R_LETTER_KEY = re.compile(r"^r(0[1-9]|[12][0-9]|3[0-3])L$", re.IGNORECASE)
RUNE_CODE = re.compile(r"^r[0-9]{2}$")


class PackError(Exception):
    pass


def is_d2r_letter_key(cell: str) -> bool:
    return D2R_LETTER_KEY.match(cell) is not None


def manifest_text() -> str:
    return (
        OWNERSHIP_HEADER
        + f'id = "{PACK_ID}"\n'
        + 'name = "Median XL 2012 rune letters"\n'
        + 'version = "0.1.0"\n'
        + 'description = "Rune letter strings of the Great Runes (r34-r56) for socketed runeword tooltips."\n'
        + 'side = "client"\n'
        + "required = false\n"
        + 'data_profile = "d2r34-extended"\n'
        + f'dependencies = ["{CORE_MOD_ID}"]\n'
        + "\n"
        + "[[asset_overlays]]\n"
        + 'dir = "data"\n'
        + 'virtual_prefix = "data"\n'
        + "priority = 0\n"
    )


def read_text(path: Path) -> str:
    try:
        return path.read_bytes().decode("utf-8-sig")
    except OSError as e:
        raise PackError(f"cannot read {path}: {e}") from e


def parse_gems(text: str):
    """(code, letter) of every gems.txt row with a code; CRLF and BOM tolerant, columns found by header name."""
    lines = text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    if not lines or not lines[0]:
        raise PackError("gems.txt is empty")
    header = lines[0].split("\t")
    for col in ("code", "letter"):
        if col not in header:
            raise PackError(f"gems.txt has no '{col}' column")
    ci, li = header.index("code"), header.index("letter")
    rows = []
    for line in lines[1:]:
        if not line:
            continue
        cells = line.split("\t")
        code = cells[ci] if ci < len(cells) else ""
        letter = cells[li] if li < len(cells) else ""
        if code:
            rows.append((code, letter))
    return rows


def parse_strings(text: str, language: str = LANGUAGE) -> dict:
    """item_catalog.rs parse_strings: Key -> text, the first entry of a key wins, missing language falls back to enUS."""
    try:
        data = json.loads(text.lstrip("﻿"))
    except json.JSONDecodeError:
        return {}
    out = {}
    for entry in data if isinstance(data, list) else []:
        if not isinstance(entry, dict) or not isinstance(entry.get("Key"), str):
            continue
        value = entry.get(language, entry.get(LANGUAGE))
        if isinstance(value, str):
            out.setdefault(entry["Key"], value)
    return out


def load_string_dir(directory: Path) -> dict:
    """filename (lower case) -> {Key: text} of the top-level *.json files of a strings folder."""
    tables = {}
    if directory.is_dir():
        for p in sorted(directory.glob("*.json")):
            if p.is_file():
                tables[p.name.lower()] = parse_strings(read_text(p))
    return tables


def namespaced_tables(source: Path) -> list:
    """The namespaced mod string files, last sorted file first (the catalog's first-hit order)."""
    root = source / SOURCE_STRINGS_REL
    files = []
    if root.is_dir():
        for ns in sorted(root.iterdir()):
            if ns.is_dir():
                files += [p for p in ns.iterdir() if p.is_file() and p.name.lower().endswith(".json") and len(p.name) > 5]
    files.sort(key=lambda p: p.relative_to(root).as_posix().lower())
    return [parse_strings(read_text(p)) for p in reversed(files)]


def catalog_lookup(key: str, namespaced: list, base: dict) -> str:
    """The text item_catalog.rs `lookup` finds for `key`: namespaced files first, then STRING_FILES in order; '' when none."""
    for table in namespaced:
        if table.get(key):
            return table[key]
    for name in CATALOG_STRING_FILES:
        if base.get(name, {}).get(key):
            return base[name][key]
    return ""


def plan(gems_rows, namespaced: list, base: dict) -> dict:
    """What each rune letter cell needs: `entries` (key -> text to add), `resolved`, `collisions`, `errors`."""
    resolved, collisions, errors, entries = {}, {}, [], {}
    other_keys = set()
    for table in base.values():
        other_keys.update(table)
    for table in namespaced:
        other_keys.update(table)
    for code, cell in gems_rows:
        if not RUNE_CODE.match(code) or not cell:
            continue
        text = catalog_lookup(cell, namespaced, base)
        if text:
            resolved[code] = (cell, text)
        elif is_d2r_letter_key(cell):
            errors.append(f"{code}: D2R letter key {cell} has no text in the installed strings")
        elif cell in other_keys:
            collisions[code] = cell
        else:
            entries[cell] = cell
    return {"entries": entries, "resolved": resolved, "collisions": collisions, "errors": errors}


def strings_json(entries: dict) -> str:
    rows = [{"Key": key, LANGUAGE: text} for key, text in entries.items()]
    return json.dumps(rows, ensure_ascii=False, indent=1) + "\n"


def load_inputs(source: Path, base_strings: Path):
    gems = source / GEMS_REL
    if not gems.is_file():
        raise PackError(f"--source {source} has no {GEMS_REL}")
    base = load_string_dir(base_strings)
    missing = [n for n in CATALOG_STRING_FILES if n not in base]
    if missing:
        raise PackError(f"--base-strings {base_strings} lacks {', '.join(missing)}")
    return parse_gems(read_text(gems)), namespaced_tables(source), base


def is_owned(out: Path) -> bool:
    marker = out / MARKER
    if not marker.is_file() or marker.is_symlink():
        return False
    try:
        return marker.read_text(encoding="utf-8").startswith(OWNERSHIP_HEADER)
    except OSError:
        return False


def export(source: Path, base_strings: Path, out: Path) -> dict:
    rows, namespaced, base = load_inputs(source, base_strings)
    result = plan(rows, namespaced, base)
    if result["errors"]:
        raise PackError("; ".join(result["errors"]))
    if not result["entries"]:
        raise PackError("no rune letter needs a key; nothing to pack")
    out = out.resolve()
    if out.exists() and not (is_owned(out) or (out.is_dir() and not any(out.iterdir()))):
        raise PackError(f"refusing to replace {out}: not an empty dir or a rune_letters_pack.py-owned package")
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.parent / f".{out.name}.tmp-{os.getpid()}"
    old = out.parent / f".{out.name}.old-{os.getpid()}"
    shutil.rmtree(tmp, ignore_errors=True)
    try:
        target = tmp / STRINGS_REL
        target.parent.mkdir(parents=True)
        (tmp / MARKER).write_text(manifest_text(), encoding="utf-8")
        target.write_text(strings_json(result["entries"]), encoding="utf-8")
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
    shutil.rmtree(old, ignore_errors=True)
    return result


def verify(out: Path, source: Path, base_strings: Path):
    """Return (errors, result) for a package: manifest shape, exact file set, and every planned cell resolving to itself."""
    errors = []
    out = out.resolve()
    try:
        meta = tomllib.loads((out / MARKER).read_text(encoding="utf-8"))
        owned = is_owned(out)
    except (OSError, tomllib.TOMLDecodeError) as e:
        return [f"{MARKER}: {e}"], None
    if not owned:
        errors.append(f"{MARKER}: missing ownership header {OWNERSHIP_HEADER.strip()!r}")
    want = tomllib.loads(manifest_text())
    for key, value in want.items():
        if meta.get(key) != value:
            errors.append(f"{MARKER}: {key} = {meta.get(key)!r}, expected {value!r}")
    for key in sorted(set(meta) - set(want)):
        errors.append(f"{MARKER}: unexpected key {key!r} (this pack declares no {key})")
    files = sorted(p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file() or p.is_symlink())
    if files != sorted([MARKER, STRINGS_REL]):
        errors.append(f"package files {files}, expected {[MARKER, STRINGS_REL]}")
    for p in out.rglob("*"):
        if p.is_symlink():
            errors.append(f"symlink in package: {p.relative_to(out).as_posix()}")
    try:
        rows, namespaced, base = load_inputs(source, base_strings)
    except PackError as e:
        return errors + [str(e)], None
    result = plan(rows, namespaced, base)
    errors += result["errors"]
    strings_path = out / STRINGS_REL
    if not strings_path.is_file():
        return errors + [f"{STRINGS_REL} missing"], result
    raw = read_text(strings_path)
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as e:
        return errors + [f"{STRINGS_REL}: {e}"], result
    if not isinstance(data, list) or not all(isinstance(r, dict) and set(r) == {"Key", LANGUAGE} for r in data):
        return errors + [f"{STRINGS_REL}: must be an array of {{Key, {LANGUAGE}}} rows"], result
    keys = [r["Key"] for r in data]
    if len(set(keys)) != len(keys):
        errors.append(f"{STRINGS_REL}: duplicate keys {sorted({k for k in keys if keys.count(k) > 1})}")
    if dict(zip(keys, (r[LANGUAGE] for r in data))) != result["entries"]:
        errors.append(f"{STRINGS_REL}: rows differ from the keys planned from {source / GEMS_REL}")
    pack = parse_strings(raw)
    shadowed = sorted(k for k in pack if any(k in t for t in base.values()))
    if shadowed:
        errors.append(f"{STRINGS_REL}: keys shadow retail strings (UI / names would change): {shadowed}")
    for key, text in result["entries"].items():
        if catalog_lookup(key, [pack] + namespaced, base) != text:
            errors.append(f"cell {key!r} does not resolve to {text!r} with the pack mounted")
    left = plan(rows, [pack] + namespaced, base)["entries"]
    if left:
        errors.append(f"cells still without text with the pack mounted: {sorted(left)}")
    return errors, result


def report(result: dict):
    print(f"  keyed by the pack   {len(result['entries'])}: {' '.join(result['entries'])}")
    print(f"  resolved already    {len(result['resolved'])} (D2R rNNL keys)")
    if result["collisions"]:
        pairs = ", ".join(f"{c}={v}" for c, v in sorted(result["collisions"].items()))
        print(f"  NOT keyed (clash with a retail UI/other key; needs the catalog's raw-cell fallback): {pairs}")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--source", default=DEFAULT_SOURCE, type=Path, help="exported core mod data/ tree holding global/excel/gems.txt (or set RUNELETTERS_SOURCE)")
    ap.add_argument("--base-strings", default=DEFAULT_BASE_STRINGS, type=Path, help="retail data/local/lng/strings folder (or set RUNELETTERS_BASE_STRINGS)")
    ap.add_argument("--out", default=str(DEFAULT_OUT), help=f"package dir (default {DEFAULT_OUT})")
    ap.add_argument("--verify", "--verify-only", dest="verify_only", action="store_true", help="only validate an existing package")
    args = ap.parse_args(argv)
    source, base_strings, out = args.source, args.base_strings, Path(args.out)
    try:
        if source is None or base_strings is None:
            raise PackError("pass --source and --base-strings (or set RUNELETTERS_SOURCE and RUNELETTERS_BASE_STRINGS)")
        if not args.verify_only:
            print(f"source: {source}\nstrings: {base_strings}\nout:    {out}")
            export(source, base_strings, out)
            print(f"exported {PACK_ID}")
        errors, result = verify(out, source, base_strings)
    except PackError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    print(f"verify {out}:")
    if result:
        report(result)
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        print(f"verify FAILED ({len(errors)} errors)", file=sys.stderr)
        return 1
    print(f"verify OK: {MARKER} parses, {len(result['entries'])} rune letter keys")
    return 0


if __name__ == "__main__":
    sys.exit(main())
