#!/usr/bin/env python3
"""Generate the Median XL 2012 loot filter as a `d2-mod` package (mod.toml + advanced.json) from built item tables."""
import argparse
import csv
import json
import os
import re
import shutil
import sys
import tomllib
from pathlib import Path

DEFAULT_TABLES = Path(os.environ["D2MOD_TABLES_DIR"]) if os.environ.get("D2MOD_TABLES_DIR") else None
DEFAULT_OUT = Path(os.environ.get("D2MOD_OUT_ROOT", "/d2work/cache/d2r-rust/mods/median-xl-2012-lootfilter"))

OWNERSHIP_HEADER = "# generated-by: median_lootfilter.py\n"
MARKER = "mod.toml"
FILTER_REL = "data/loot-filters/median_advanced.json"
PACKAGE_ID = "median-xl-2012-lootfilter"
EXPECTED_META = {"id": PACKAGE_ID, "name": "Median XL 2012 Loot Filter", "version": "0.1.0",
                 "side": "client", "client_only": True, "required": False}
MOD_TOML = (
    OWNERSHIP_HEADER +
    f'id = "{PACKAGE_ID}"\n'
    'name = "Median XL 2012 Loot Filter"\n'
    'version = "0.1.0"\n'
    'description = "Table-driven ground item highlights and hiding for Median XL 2012."\n'
    'side = "client"\n'
    "client_only = true\n"
    "required = false\n"
    "\n"
    "[[loot_filters]]\n"
    'format = "advanced"\n'
    f'path = "{FILTER_REL}"\n'
)

# Client limits (d2r-client loot store and advanced script reader).
MAX_FILE_BYTES = 1024 * 1024
MAX_SCRIPT_BYTES = 128 * 1024
MAX_RULES = 256
MAX_STATS = 32
MAX_TEXT = 512

COLORS = {"white", "red", "green", "blue", "gold", "gray", "grey", "orange", "yellow", "black", "tan",
          "darkgreen", "dark green", "dark_green", "purple"}
SOUNDS = {"item_gold", "item_rune", "item_gem", "item_ring", "item_amulet", "item_charm", "item_potion",
          "item_scroll", "cursor_select", "cursor_identify_item", "cursor_questdone"}
RARITIES = {"lowquality", "normal", "hiquality", "magic", "rare", "unique", "set"}
TIERS = {"normal", "exceptional", "elite"}
RULE_KEYS = {"when", "show", "name", "alert", "sound", "glow", "color"}
WHEN_KEYS = {"code", "category", "quality", "tier", "ethereal", "equipment", "identified", "sockets", "gold",
             "level", "stats"}
OPERATORS = {"eq", "ne", "lt", "lte", "gt", "gte"}
I64 = 2 ** 63

# Rune ordinals (table order of the rune type) closing each band; later runes are great runes.
RUNE_BANDS = ((16, "low"), (26, "mid"), (33, "high"))
POTION_HIDE_MAX_COST = 50
DEFAULT_GOLD_HIDE_BELOW = 500
DEFAULT_GOLD_BIG = 25000
DEFAULT_MAX_BASES = 64
SHRINE_RE = re.compile(r"^(?P<family>.+ Shrine) \((?P<charges>\d+) Charges?\)$")
SACRED_RE = re.compile(r"\(Sacred\)\s*$")


class GenError(Exception):
    pass


def read_tsv(path: Path):
    """Return the data rows of a tab-separated table as dicts keyed by header name."""
    try:
        text = path.read_text(encoding="utf-8-sig", errors="replace")
    except OSError as e:
        raise GenError(f"cannot read table {path}: {e}")
    lines = text.splitlines()
    if not lines:
        raise GenError(f"empty table: {path}")
    reader = csv.reader(lines, delimiter="\t", quoting=csv.QUOTE_NONE)
    header = next(reader)
    return [dict(zip(header, row + [""] * (len(header) - len(row)))) for row in reader if any(c.strip() for c in row)]


class Tables:
    def __init__(self, root: Path):
        root = Path(root)
        excel = root / "data" / "global" / "excel"
        if not excel.is_dir():
            excel = root
        self.weapons = read_tsv(excel / "weapons.txt")
        self.armor = read_tsv(excel / "armor.txt")
        self.misc = read_tsv(excel / "misc.txt")
        self.itemtypes = {r["Code"]: r for r in read_tsv(excel / "itemtypes.txt") if r.get("Code")}
        self.gem_codes = {r["code"] for r in read_tsv(excel / "gems.txt") if r.get("code")}

    def type_chain(self, code: str) -> set:
        """The type code plus every ancestor reachable through Equiv1/Equiv2."""
        out, stack = set(), [code]
        while stack:
            cur = stack.pop()
            if cur in out or cur not in self.itemtypes:
                continue
            out.add(cur)
            stack.extend(self.itemtypes[cur].get(k, "") for k in ("Equiv1", "Equiv2") if self.itemtypes[cur].get(k))
        return out


def as_int(value, default=0):
    try:
        return int(str(value).strip())
    except ValueError:
        return default


def rule(when, **actions):
    return {"when": when, **actions}


def rune_rules(tables: Tables):
    runes = [r for r in tables.misc if r.get("code") and r.get("type") == "rune"]
    out = []
    for ordinal, row in enumerate(runes, 1):
        band = next((name for limit, name in RUNE_BANDS if ordinal <= limit), "great")
        when = {"code": row["code"]}
        if band == "low":
            out.append(rule(when, show=True, color="white"))
        elif band == "mid":
            out.append(rule(when, show=True, color="orange", sound="item_rune"))
        elif band == "high":
            out.append(rule(when, show=True, color="red", glow=True, sound="item_rune", alert="Rune: %name"))
        else:
            out.append(rule(when, show=True, color="purple", glow=True, sound="cursor_questdone",
                            alert="Great rune: %name"))
    return out


def gem_rules(tables: Tables):
    groups = {}
    for row in tables.misc:
        if row.get("code") in tables.gem_codes and "gem" in tables.type_chain(row.get("type", "")) \
                and row["type"] != "gem":
            groups.setdefault(row["type"], []).append(row)
    out = []
    for rows in groups.values():
        if len(rows) < 2:
            continue
        out.append(rule({"code": rows[-1]["code"]}, show=True, color="blue", glow=True, sound="item_gem",
                        alert="Perfect gem: %name"))
        out.append(rule({"code": rows[-2]["code"]}, show=True, color="blue", sound="item_gem"))
    return out


def charm_rules(tables: Tables):
    out = []
    for row in tables.misc:
        code, name = row.get("code", ""), row.get("name", "")
        chain = tables.type_chain(row.get("type", ""))
        if not code or not ("char" in chain or re.search(r"\bcharm\b", name, re.I)):
            continue
        if "grtz" in chain:
            out.append(rule({"code": code}, show=True, color="orange", glow=True, sound="item_charm",
                            alert="Reward charm: %name"))
        else:
            out.append(rule({"code": code}, show=True, color="blue", sound="item_charm"))
    return out


def trinket_rules(tables: Tables):
    """Signets, orbs and the full-charge variant of every shrine family."""
    out, shrines = [], {}
    for row in tables.misc:
        code, name = row.get("code", ""), row.get("name", "")
        if not code:
            continue
        match = SHRINE_RE.match(name)
        if match:
            charges = int(match["charges"])
            best = shrines.get(match["family"])
            if best is None or charges > best[0]:
                shrines[match["family"]] = (charges, code)
        elif re.search(r"\bsignet\b", name, re.I):
            out.append(rule({"code": code}, show=True, color="gold", glow=True, sound="item_ring",
                            alert="Signet: %name"))
        elif re.search(r"\borb\b", name, re.I):
            out.append(rule({"code": code}, show=True, color="purple", glow=True, sound="item_gem",
                            alert="Orb: %name"))
    out.extend(rule({"code": code}, show=True, color="tan", sound="item_scroll")
               for _, code in shrines.values())
    return out


def jewel_rules(tables: Tables):
    return [rule({"code": r["code"]}, color="blue") for r in tables.misc
            if r.get("code") and r.get("type") == "jewl"]


def hide_rules(tables: Tables, gold_below: int, gold_big: int):
    out = []
    if any(r.get("code") == "gld" for r in tables.misc):
        out.append(rule({"code": "gld", "gold": {"gte": gold_big}}, show=True, color="gold", glow=True,
                        sound="item_gold", name="%gold gold"))
        out.append(rule({"code": "gld", "gold": {"lt": gold_below}}, show=False))
    for row in tables.misc:
        chain = tables.type_chain(row.get("type", ""))
        if row.get("code") and row.get("spawnable") == "1" and row.get("type") in ("hpot", "mpot") \
                and "poti" in chain \
                and not re.search(r"charm", row.get("name", ""), re.I) \
                and 0 < as_int(row.get("cost")) <= POTION_HIDE_MAX_COST:
            out.append(rule({"code": row["code"]}, show=False))
    return out


def base_sockets(tables: Tables, row):
    cap = max((as_int(tables.itemtypes.get(row.get("type", ""), {}).get(f"MaxSockets{i}")) for i in (1, 2, 3)),
              default=0)
    own = as_int(row.get("gemsockets"))
    return min(own, cap) if cap else own


def sacred_base_rules(tables: Tables, limit: int):
    """Normal-quality sacred bases, most sockets first, then highest base level."""
    cands = []
    for row in tables.weapons + tables.armor:
        code, name = row.get("code", ""), row.get("name", "")
        type_name = tables.itemtypes.get(row.get("type", ""), {}).get("ItemType", "")
        if not code or row.get("spawnable", "1") == "0" or not (SACRED_RE.search(name) or SACRED_RE.search(type_name)):
            continue
        cands.append((-base_sockets(tables, row), -as_int(row.get("level")), name, code))
    cands.sort()
    return [rule({"code": code, "quality": "normal"}, color="tan", name="%name [%sockets]")
            for _, _, _, code in cands[:max(limit, 0)]]


def quality_rules():
    top = [
        rule({"quality": "unique"}, show=True, color="gold", glow=True, sound="cursor_questdone",
             alert="Unique: %name"),
        rule({"quality": "set"}, show=True, color="green", glow=True, sound="cursor_identify_item",
             alert="Set: %name"),
    ]
    tail = [rule({"quality": "rare"}, color="yellow")]
    return top, tail


def build_rules(tables: Tables, gold_below=DEFAULT_GOLD_HIDE_BELOW, gold_big=DEFAULT_GOLD_BIG,
                max_bases=DEFAULT_MAX_BASES, hide=True):
    top, tail = quality_rules()
    code_rules = (rune_rules(tables) + gem_rules(tables) + trinket_rules(tables) + charm_rules(tables)
                  + jewel_rules(tables) + (hide_rules(tables, gold_below, gold_big) if hide else []))
    fixed = len(top) + len(code_rules) + len(tail)
    if fixed > MAX_RULES:
        raise GenError(f"{fixed} table rules exceed the client cap of {MAX_RULES}")
    bases = sacred_base_rules(tables, min(max_bases, MAX_RULES - fixed))
    rules, seen = [], {}
    for r in top + code_rules + bases + tail:
        code = r["when"].get("code")
        if code is not None:
            key = json.dumps({**r["when"], "code": code.lower()}, sort_keys=True)
            if key in seen:
                raise GenError(f"item code {code!r} is claimed by two rules ({seen[key]!r} and {r!r})")
            seen[key] = r
        rules.append(r)
    return rules


def render_script(rules) -> bytes:
    lines = ",\n".join("  " + json.dumps(r, ensure_ascii=True, separators=(",", ":")) for r in rules)
    return ('{"rules":[\n' + lines + "\n]}\n").encode("ascii")


def _is_int(v):
    return isinstance(v, int) and not isinstance(v, bool) and -I64 <= v < I64


def _check_number(label, value, errors):
    if _is_int(value):
        return
    if isinstance(value, dict) and value and all(k in OPERATORS and _is_int(v) for k, v in value.items()):
        return
    errors.append(f"{label}: expected an integer or a nonempty comparison of {sorted(OPERATORS)}")


def _check_text(label, text, errors):
    if not isinstance(text, str) or len(text.encode("utf-8")) > MAX_TEXT or not text.strip() \
            or any(ord(c) < 0x20 or ord(c) == 0x7F for c in text):
        errors.append(f"{label}: expected nonblank single-line text up to {MAX_TEXT} bytes")
        return False
    return True


def _check_template(label, template, colors, errors):
    rest = template
    while "%" in rest:
        _, suffix = rest.split("%", 1)
        if suffix.startswith("%"):
            rest = suffix[1:]
            continue
        stat = suffix.startswith("stat:")
        start = 5 if stat else 6 if suffix.startswith("color:") else 0
        length = len(re.match(r"[A-Za-z0-9_]*", suffix[start:])[0])
        key, rest = suffix[:start + length], suffix[start + length:]
        amount = key.lower() == "gold"
        if colors and not amount and key.removeprefix("color:").lower().replace(" ", "_") in COLORS:
            continue
        if key in ("ethereal", "equipment", "identified", "name", "code", "quality", "tier", "sockets", "level") \
                or amount:
            continue
        if stat and key[5:].isascii() and key[5:].isdigit() and int(key[5:]) <= 65535:
            continue
        errors.append(f"{label}: unknown placeholder %{key}")


def _sound_ok(value):
    if not isinstance(value, str) or not value or len(value) > 128:
        return False
    if re.fullmatch(r"[A-Za-z0-9_]+", value):
        return value.lower() in {k.lower() for k in SOUNDS}
    return bool(re.fullmatch(r"(?!\.)(?!.*\.\.)[A-Za-z0-9._-]+\.(?i:wav|flac)", value))


def validate_script(doc):
    """Mirror of the client's advanced script reader; returns a list of errors."""
    if not (isinstance(doc, dict) and set(doc) == {"rules"} and isinstance(doc["rules"], list)):
        return ["script must be an object with exactly one `rules` array"]
    errors = []
    if len(doc["rules"]) > MAX_RULES:
        errors.append(f"at most {MAX_RULES} rules, found {len(doc['rules'])}")
    for i, r in enumerate(doc["rules"], 1):
        tag = f"rule {i}"
        if not isinstance(r, dict) or "when" not in r or not set(r) <= RULE_KEYS:
            errors.append(f"{tag}: expected an object with `when` and only {sorted(RULE_KEYS)}")
            continue
        if not any(k in r for k in RULE_KEYS - {"when"}):
            errors.append(f"{tag}: expected show, name, alert, sound, glow or color")
        when = r["when"]
        if not isinstance(when, dict) or not set(when) <= WHEN_KEYS:
            errors.append(f"{tag}: `when` must be an object using only {sorted(WHEN_KEYS)}")
            continue
        for key in ("code", "category", "quality", "tier"):
            if key in when:
                _check_text(f"{tag}.when.{key}", when[key], errors)
        if "quality" in when and isinstance(when["quality"], str) and when["quality"].lower() not in RARITIES:
            errors.append(f"{tag}.when.quality: unknown rarity {when['quality']!r}")
        if "tier" in when and isinstance(when["tier"], str) and when["tier"].lower() not in TIERS:
            errors.append(f"{tag}.when.tier: unknown tier {when['tier']!r}")
        for key in ("ethereal", "equipment", "identified"):
            if key in when and not isinstance(when[key], bool):
                errors.append(f"{tag}.when.{key}: expected true or false")
        for key in ("sockets", "gold", "level"):
            if key in when:
                _check_number(f"{tag}.when.{key}", when[key], errors)
        stats = when.get("stats", {})
        if not isinstance(stats, dict) or len(stats) > MAX_STATS:
            errors.append(f"{tag}.when.stats: expected an object of at most {MAX_STATS} stats")
        else:
            for sid, cond in stats.items():
                if not (sid.isascii() and sid.isdigit() and int(sid) <= 65535):
                    errors.append(f"{tag}.when.stats: bad stat id {sid!r}")
                _check_number(f"{tag}.when.stats.{sid}", cond, errors)
        for key in ("show", "glow"):
            if key in r and not isinstance(r[key], bool):
                errors.append(f"{tag}.{key}: expected true or false")
        if "sound" in r and not _sound_ok(r["sound"]):
            errors.append(f"{tag}.sound: {r['sound']!r} is neither a built-in sound key nor a plain .wav/.flac name")
        if "color" in r and (not isinstance(r["color"], str) or r["color"].lower() not in COLORS):
            errors.append(f"{tag}.color: unknown ground label color {r['color']!r}")
        for key, colors in (("name", True), ("alert", False)):
            if key in r and _check_text(f"{tag}.{key}", r[key], errors):
                _check_template(f"{tag}.{key}", r[key], colors, errors)
    errors.extend(_shadow_errors(doc["rules"]))
    return errors


def _shadow_errors(rules):
    """Report a rule that can never match because an earlier rule's conditions are a subset of its own."""
    errors, seen = [], []
    for i, r in enumerate(rules, 1):
        when = r.get("when") if isinstance(r, dict) else None
        if not isinstance(when, dict):
            continue
        norm = {k: (v.lower() if isinstance(v, str) else v) for k, v in when.items() if v != {}}
        for j, earlier in seen:
            if all(k in norm and norm[k] == v for k, v in earlier.items()):
                errors.append(f"rule {i} is unreachable: rule {j} matches everything it does")
                break
        seen.append((i, norm))
    return errors


def _duplicate_free(pairs):
    out = {}
    for k, v in pairs:
        if k in out:
            raise ValueError(f"duplicate key {k!r}")
        out[k] = v
    return out


def _reject_constant(name):
    raise ValueError(f"invalid JSON constant {name}")


def load_script(raw: bytes):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=_duplicate_free, parse_constant=_reject_constant)


def _is_owned(out: Path) -> bool:
    marker = out / MARKER
    if not marker.is_file() or marker.is_symlink():
        return False
    try:
        return marker.read_text(encoding="utf-8").startswith(OWNERSHIP_HEADER)
    except OSError:
        return False


def export(script: bytes, out: Path):
    out = out.resolve()
    if out.exists() and not (_is_owned(out) or (out.is_dir() and not any(out.iterdir()))):
        raise GenError(f"refusing to replace {out}: not an empty dir or a median_lootfilter.py-owned package")
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.parent / f".{out.name}.tmp-{os.getpid()}"
    old = out.parent / f".{out.name}.old-{os.getpid()}"
    shutil.rmtree(tmp, ignore_errors=True)
    try:
        (tmp / FILTER_REL).parent.mkdir(parents=True)
        (tmp / MARKER).write_text(MOD_TOML, encoding="utf-8")
        (tmp / FILTER_REL).write_bytes(script)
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


def table_codes(tables: Tables) -> set:
    return {r["code"].lower() for r in tables.weapons + tables.armor + tables.misc if r.get("code")}


def verify(out: Path, tables=None, expected=None):
    """Return (errors, rule_count) for a generated package; with tables, also cross-check item codes."""
    errors = []
    out = Path(out).resolve()
    toml_path = out / MARKER
    try:
        text = toml_path.read_text(encoding="utf-8")
        meta = tomllib.loads(text)
    except (OSError, tomllib.TOMLDecodeError) as e:
        return [f"{MARKER}: {e}"], 0
    if not text.startswith(OWNERSHIP_HEADER):
        errors.append(f"{MARKER}: missing ownership marker {OWNERSHIP_HEADER.strip()!r}")
    for key, want in EXPECTED_META.items():
        if meta.get(key) != want or type(meta.get(key)) is not type(want):
            errors.append(f"{MARKER}: {key} = {meta.get(key)!r}, expected {want!r}")
    decls = meta.get("loot_filters")
    if not (isinstance(decls, list) and len(decls) == 1 and isinstance(decls[0], dict)):
        return errors + [f"{MARKER}: loot_filters must hold exactly one table"], 0
    if decls[0] != {"format": "advanced", "path": FILTER_REL}:
        errors.append(f"{MARKER}: loot_filters[0] = {decls[0]!r}, expected advanced {FILTER_REL}")
    rel = decls[0].get("path", "")
    if not isinstance(rel, str) or rel.startswith("/") or ".." in Path(rel).parts or "\\" in rel:
        return errors + [f"{MARKER}: loot_filters path {rel!r} must stay inside the package"], 0
    stray = sorted(p.name for p in out.iterdir() if p.name not in (MARKER, "data"))
    if stray:
        errors.append(f"unexpected entries beside {MARKER} and data/: {stray}")
    target = out / rel
    files = sorted(p.relative_to(out).as_posix() for p in (out / "data").rglob("*") if p.is_file() or p.is_symlink()) \
        if (out / "data").is_dir() else []
    if files != [FILTER_REL]:
        errors.append(f"data/ must hold exactly {FILTER_REL}, found {files}")
    if target.is_symlink() or not target.is_file():
        return errors + [f"{rel}: missing or not a regular file"], 0
    raw = target.read_bytes()
    if len(raw) > MAX_FILE_BYTES:
        errors.append(f"{rel}: {len(raw)} bytes exceeds the 1 MiB loot file cap")
    if len(raw) > MAX_SCRIPT_BYTES:
        errors.append(f"{rel}: {len(raw)} bytes exceeds the {MAX_SCRIPT_BYTES} byte advanced script cap")
    if raw.startswith(b"\xef\xbb\xbf"):
        errors.append(f"{rel}: must be UTF-8 without a BOM")
    try:
        doc = load_script(raw)
    except ValueError as e:
        return errors + [f"{rel}: {e}"], 0
    errors.extend(f"{rel}: {e}" for e in validate_script(doc))
    count = len(doc["rules"]) if isinstance(doc, dict) and isinstance(doc.get("rules"), list) else 0
    if tables is not None:
        known = table_codes(tables)
        for i, r in enumerate(doc.get("rules", []), 1):
            code = r.get("when", {}).get("code") if isinstance(r, dict) else None
            if isinstance(code, str) and code.lower() not in known:
                errors.append(f"{rel}: rule {i} names item code {code!r} that is not in the tables")
    if expected is not None and raw != expected:
        errors.append(f"{rel}: differs from what the generator emits for these tables and options (stale)")
    return errors, count


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--tables", help="built tables dir (data/global/excel or its parent; or set D2MOD_TABLES_DIR)")
    ap.add_argument("--out", default=str(DEFAULT_OUT), help=f"package dir (default {DEFAULT_OUT}, or D2MOD_OUT_ROOT)")
    ap.add_argument("--gold-hide-below", type=int, default=DEFAULT_GOLD_HIDE_BELOW,
                    help="hide gold piles below this amount (default %(default)s)")
    ap.add_argument("--gold-big", type=int, default=DEFAULT_GOLD_BIG,
                    help="highlight gold piles from this amount (default %(default)s)")
    ap.add_argument("--max-bases", type=int, default=DEFAULT_MAX_BASES,
                    help="most sacred base rules to emit, within the 256 rule cap (default %(default)s)")
    ap.add_argument("--no-hide", action="store_true", help="never emit hide rules")
    ap.add_argument("--verify-only", "--verify", dest="verify_only", action="store_true",
                    help="only validate an existing package at --out (with --tables: also cross-check against them)")
    args = ap.parse_args(argv)
    out = Path(args.out)
    tables_arg = Path(args.tables) if args.tables else DEFAULT_TABLES
    try:
        tables = Tables(tables_arg) if tables_arg else None
        expected = None
        if tables is not None:
            rules = build_rules(tables, args.gold_hide_below, args.gold_big, args.max_bases, not args.no_hide)
            expected = render_script(rules)
        if not args.verify_only:
            if tables is None:
                raise GenError("pass --tables <dir> (or set D2MOD_TABLES_DIR) pointing to the built item tables")
            print(f"tables: {tables_arg}\nout:    {out}")
            export(expected, out)
            print(f"wrote {len(rules)} rules, {len(expected)} bytes")
        errors, count = verify(out, tables, expected)
    except GenError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    print(f"verify {out}: {count} rules")
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        print(f"verify FAILED ({len(errors)} errors)", file=sys.stderr)
        return 1
    print(f"verify OK: {MARKER} parses, {FILTER_REL} valid")
    return 0


if __name__ == "__main__":
    sys.exit(main())
