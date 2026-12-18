#!/usr/bin/env python3
"""Export the 7 Median XL 2012 feature mods (d2-mod manifest v2 builtin packages) from the read-only mod source tree."""
import argparse
import ast
import json
import os
import re
import shutil
import sys
import tomllib
from pathlib import Path

DEFAULT_SOURCE_ROOT = Path(os.environ.get("D2MOD_SOURCE", "")) if os.environ.get("D2MOD_SOURCE") else None
DEFAULT_OUT_ROOT = Path(os.environ.get("D2MOD_OUT_ROOT", "/d2work/cache/d2r-rust/mods"))

OWNERSHIP_HEADER = "# generated-by: export_feature_mods.py\n"
MARKER = "mod.toml"
VERSION = "0.1.0"
PROJECT_CREDIT = {"name": "Median XL 2012 contributors", "license": "MIT"}
SHARED_STASH_PAGES = 5  # d2-save stash::SHARED_PAGES; named tabs are the last pages of the shared stash
CATALOG_REL = "data/devmenu/catalog.tsv"  # d2-mod builtin_wire dev_menu::CATALOG_PATH
MAX_CATALOG_BYTES = 8 << 20
BACKPACK_EDGE = 16

# ModManifest field names of d2-proto@e46a95c data_patch.rs (serde ignores unknown keys, the exporter rejects them)
MANIFEST_FIELDS = frozenset({
    "id", "name", "version", "min_version", "required", "client_only", "side", "description", "load_order", "enabled",
    "dependencies", "conflicts", "data_profile", "game_rules", "asset_overlays", "wasm_module", "wasm_client_module",
    "wasm_server_module", "builtin_plugin", "data_patches", "raw_overrides", "shader_overrides", "localization_overrides",
    "hooks", "config", "license", "authors", "source_url", "credits", "keybinds", "loot_filters", "reference_panels",
    "capabilities",
})
CREDIT_FIELDS = frozenset({"name", "role", "license", "url"})
KEYBIND_FIELDS = frozenset({"id", "label", "default", "secondary_default"})
UBER_LEVEL_FIELDS = frozenset({"name", "level_id", "entry_level_id", "portal", "map_only"})


class ExportError(Exception):
    pass


# ---- source readers (the source tree is read-only: nothing here writes under the source root) ----

def _find_one(root: Path, pattern: str, what: str) -> Path:
    found = sorted(root.glob(pattern))
    if len(found) != 1:
        raise ExportError(f"cannot read {what}: {len(found)} files match {root / pattern}, expected exactly one")
    return found[0]


def _read(path: Path, what: str) -> str:
    try:
        return path.read_text(encoding="utf-8-sig")
    except OSError as e:
        raise ExportError(f"cannot read {what} {path}: {e}") from e


def load_py_constants(path: Path, names) -> dict:
    """Evaluate only the named top-level assignments and functions of a source module, never importing it."""
    tree = ast.parse(_read(path, "module"), filename=str(path))
    wanted, ns = set(names), {"__builtins__": __builtins__}
    for node in tree.body:
        target = None
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            target = node.targets[0].id
        elif isinstance(node, ast.FunctionDef):
            target = node.name
        if target in wanted:
            exec(compile(ast.Module([node], []), str(path), "exec"), ns)
    missing = sorted(wanted - ns.keys())
    if missing:
        raise ExportError(f"{path}: constants not found: {missing}")
    return ns


def pack_tabs(tabs) -> dict:
    """Port of tools/invtabs_tables.py pack(): host fresh packing of tab rectangles on the 16 x 16 page."""
    if not 1 <= len(tabs) <= 12:
        raise ExportError("expected 1..12 invtabs tabs")
    for tab in tabs:
        for key in ("columns", "rows"):
            if type(tab[key]) is not int or not 1 <= tab[key] <= 16:
                raise ExportError("invtabs tab sides must be integers in 1..16")
    occupied, spots = set(), {}
    for t in sorted(tabs, key=lambda t: (-t["columns"] * t["rows"], -t["rows"])):
        w, h = t["columns"], t["rows"]
        for y in range(17 - h):
            for x in range(17 - w):
                cells = {(cx, cy) for cy in range(y, y + h) for cx in range(x, x + w)}
                if not cells & occupied:
                    occupied |= cells
                    spots[t["name"]] = (x, y)
                    break
            else:
                continue
            break
        else:
            raise ExportError("invtabs tabs do not fit the 16 x 16 page")
    return spots


def player_pages_config(src: Path) -> dict:
    cfg = tomllib.loads(_read(src / "invtabs" / "invtabs.toml", "invtabs config"))
    tabs = [dict(t, name=name) for name, t in cfg["tabs"].items()]
    spots = pack_tabs(tabs)
    charm = next((t for t in tabs if t["name"] == "charms"), None)
    if charm is None:
        raise ExportError("invtabs.toml has no [tabs.charms] section")
    x, y = spots["charms"]
    # D2RLoader's one custom player page is item page 6; the tabs share its 16 x 16 grid and only the charm tab counts charms
    page = {"page_id": 6, "cols": BACKPACK_EDGE, "rows": BACKPACK_EDGE, "name": charm["label"],
            "charm_rects": [[x, y, charm["columns"], charm["rows"]]]}
    return {"enabled": True, "pages": [page]}


MEDIAN_TABS_NAMES = ("ELIXIRS", "SIGNETS", "TROPHIES", "SHRINES", "OILS", "ARCANE", "REAGENTS", "ORBS", "SINGLES", "MAT_MEDIAN",
                     "CODES", "AT_CODES", "TAB_NAMES", "GRID", "SLOT", "median_slots", "orbs_slots")
# Type-level filters (the server filters by itemtypes code and parents): Median codes are 'thng' or belt-potion types under hpot / poti
MEDIAN_TAB_TYPES = ("thng", "hpot", "poti")
ORBS_TAB_TYPES = ("asaa",)


def load_median_tabs(src: Path) -> dict:
    ns = load_py_constants(src / "tools" / "median_tabs.py", MEDIAN_TABS_NAMES)
    if not (len(ns["SINGLES"]) == 55 and len(ns["ORBS"]) == 100 and len(ns["MAT_MEDIAN"]) == 29 and len(set(ns["CODES"])) == len(ns["CODES"]) == 204):
        raise ExportError("median_tabs.py code lists changed shape; review the stash-tabs export")
    return ns


def _grid_size(slots, grid, slot) -> tuple:
    gx, gy = grid
    return (max((x - gx) // slot + w // slot for _, (x, y, w, h) in slots),
            max((y - gy) // slot + h // slot for _, (x, y, w, h) in slots))


def stash_tabs_config(src: Path) -> dict:
    ns = load_median_tabs(src)
    names = ns["TAB_NAMES"][5:]
    if names != ["Median", "Orbs"]:
        raise ExportError(f"median_tabs.py TAB_NAMES tail changed: {names}")
    sizes = {"Median": _grid_size(ns["median_slots"](), ns["GRID"], ns["SLOT"]), "Orbs": _grid_size(ns["orbs_slots"](), ns["GRID"], ns["SLOT"])}
    allow = {"Median": ",".join(MEDIAN_TAB_TYPES), "Orbs": ",".join(ORBS_TAB_TYPES)}
    tabs = [{"name": n, "width": sizes[n][0], "height": sizes[n][1], "allow": allow[n]} for n in names]
    check_type_coverage(src, ns)
    # Disabled because bankexpansionlayouthd.json authors Median and Orbs natively as 1:1 slotted stackable tabs backed by stash.materials.
    return {"enabled": False, "tabs": tabs}


def _tsv(path: Path):
    lines = _read(path, "table").splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, row.split("\t"))) for row in lines[1:] if row]


def _type_closure(code: str, types: dict) -> set:
    seen, todo = set(), [code]
    while todo:
        cur = todo.pop()
        if cur and cur not in seen:
            seen.add(cur)
            row = types.get(cur, {})
            todo += [row.get("Equiv1", ""), row.get("Equiv2", "")]
    return seen


def check_type_coverage(src: Path, ns: dict):
    """Every Median / Orbs code must reach its tab's filter through its itemtypes chain, or the filters drifted."""
    excel = src / "work" / "mod" / "data" / "global" / "excel"
    types = {r["Code"]: r for r in _tsv(excel / "itemtypes.txt") if r.get("Code")}
    misc = {r["code"]: r for r in _tsv(excel / "misc.txt") if r.get("code")}
    bad = []
    median_codes = ns["SINGLES"] + ns["SHRINES"] + ns["MAT_MEDIAN"]
    for codes, filt in ((median_codes, MEDIAN_TAB_TYPES), (ns["ORBS"], ORBS_TAB_TYPES)):
        for code in codes:
            row = misc.get(code)
            if row is None or not _type_closure(row.get("type", ""), types) & set(filt):
                bad.append(code)
    if bad:
        raise ExportError(f"stash tab type filters do not admit {len(bad)} Median codes (first: {bad[:5]}); misc.txt / itemtypes.txt drifted")


def stackable_codes(src: Path) -> list:
    """Item codes with a slot on the RotW stash pages: the AdvancedStashSlotWidget codes of the mod's HD stash layout."""
    ns = load_median_tabs(src)
    placeholder = {c.replace("@", "_"): c for c in ns["AT_CODES"]}
    layout = json.loads(_read(src / "work" / "mod" / "data" / "global" / "ui" / "layouts" / "bankexpansionlayouthd.json", "HD stash layout"))
    codes = []

    def walk(node):
        if node.get("type") == "AdvancedStashSlotWidget":
            code = (node.get("fields") or {}).get("itemCode") or ""
            code = placeholder.get(code, code)
            if code and code not in codes:
                codes.append(code)
        for child in node.get("children", []):
            walk(child)
    walk(layout)
    flagged = {r["code"] for r in _tsv(src / "work" / "mod" / "data" / "global" / "excel" / "misc.txt") if r.get("AdvancedStashStackable") == "1"}
    if set(codes) != flagged:
        raise ExportError(f"stash layout slot codes differ from misc.txt AdvancedStashStackable rows: {sorted(set(codes) ^ flagged)[:8]}")
    missing = [c for c in ns["CODES"] if c not in codes]
    if missing:
        raise ExportError(f"median_tabs codes without a stash slot: {missing[:8]}")
    return codes


def stash_send_config(src: Path) -> dict:
    tab_count = len(stash_tabs_config(src)["tabs"])
    return {"enabled": True, "stackable_pages": list(range(SHARED_STASH_PAGES - tab_count, SHARED_STASH_PAGES)),
            "stackable_codes": stackable_codes(src)}


def _belt_general(src: Path) -> dict:
    return tomllib.loads(_read(_find_one(src, "third_party/auto-belt-refill-*/auto-belt-refill.toml", "belt refill config"), "belt refill config"))["general"]


def belt_refill_config(src: Path) -> dict:
    general = _belt_general(src)
    return {"enabled": True, "match_first_slot": bool(general["match_first_slot"]), "never_refill": list(general["never_refill"])}


def belt_refill_keybinds(src: Path) -> list:
    general = _belt_general(src)
    binds = []
    for ident, label, key in (("refill-belt", "Refill Belt", general.get("fill_key", "")), ("snapshot-belt-columns", "Snapshot Belt Columns", general.get("snapshot_key", ""))):
        binds.append({"id": ident, "label": label, **({"default": key} if key else {})})
    return binds


def vendor_refresh_config(src: Path) -> dict:
    # Vendor Stock Refresh rerolls free and as often as wanted (docs/bundled-plugins.md); the server charges gold_cost per reroll
    return {"enabled": True, "gold_cost": 0}


def combat_telemetry_config(src: Path) -> dict:
    return {"enabled": True}


def uber_levels_from_catalog(cat: dict) -> list:
    notes = {lvl["id"]: lvl["note"] for lvl in cat["levels"]}
    return [
        {
            "name": u["name"],
            "level_id": u["id"],
            "entry_level_id": u["entry"],
            "portal": u["how"] == 1,
            "map_only": notes.get(u["id"], 0) == 1,
        }
        for u in cat["ubers"]
    ]


def _load_devmenu_catalog(src: Path) -> tuple:
    path = _find_one(src, "work/mod/data/*-devmenu/catalog.tsv", "dev menu catalog")
    try:
        data = path.read_bytes()
    except OSError as e:
        raise ExportError(f"cannot read dev menu catalog {path} (tools/devmenu_catalog.py output): {e}") from e
    return data, check_catalog(data)


def dev_menu_config(src: Path) -> dict:
    _, cat = _load_devmenu_catalog(src)
    ubers = uber_levels_from_catalog(cat)
    if not ubers:
        raise ExportError("dev menu catalog has no uber levels (U lines)")
    return {"enabled": True, "uber_levels": ubers}


def devmenu_catalog(src: Path) -> bytes:
    return _load_devmenu_catalog(src)[0]


# ---- port of d2_mod::net::builtin_wire::dev_menu::parse_catalog ----

CATALOG_FORMAT = 4
MAX_LEVEL = 120
CLASS_COUNT = 8
MAX_RUNES = 6
_CATS = {"U": "unique", "S": "set", "C": "charm", "Q": "quest", "B": "base"}
QUALITY = {5: 5, 7: 7}  # catalog quality to item quality (set, unique); anything else is normal (2)
_WS = " \t\n\x0b\x0c\r"


def to_int(s: str, fallback: int) -> int:
    """Port of panel_logic::ToInt: strtol over the whole field (an i64 parse cast to i32), `fallback` otherwise."""
    if not s or len(s.encode()) > 11:
        return fallback
    t = s.lstrip(_WS)
    if re.fullmatch(r"[+-]?[0-9]+", t) is None:
        return fallback
    return (int(t) + 2**31) % 2**32 - 2**31


def parse_catalog(text: str) -> dict:
    """Port of parse_catalog: a dict with ok / error plus the parsed items, kits, levels, ubers and thresholds."""
    c = {"ok": False, "error": "", "hash": "", "sock_property": -1, "items": [], "kits": [], "levels": [], "ubers": [],
         "thresholds": {}}

    def failed(error):
        c.update(ok=False, error=error)
        return c
    header = False
    for raw in text.split("\n"):
        line = raw[:-1] if raw.endswith("\r") else raw
        if not line:
            continue
        f = line.split("\t")
        kind = f[0]
        if kind == "#devmenu":
            if len(f) < 3 or to_int(f[1], -1) != CATALOG_FORMAT:
                return failed("unknown catalog format")
            c["hash"] = f[2]
            c["sock_property"] = to_int(f[3], -1) if len(f) > 3 else -1
            header = True
        elif kind == "I" and len(f) >= 7 and len(f[2].encode()) <= 4:
            if f[1] in _CATS:
                c["items"].append({"cat": _CATS[f[1]], "code": f[2], "quality": QUALITY.get(to_int(f[3], 0), 2), "row": to_int(f[4], -1),
                                   "sockets": to_int(f[5], 0), "name": f[6], "tag": f[7] if len(f) > 7 else ""})
        elif kind == "K" and len(f) >= 5 and len(f[1].encode()) <= 4:
            runes, rest = [], f[3].encode()
            while rest:
                comma = rest.find(b",")
                comma = len(rest) if comma < 0 else comma
                runes.append(rest[:comma])
                rest = rest[min(comma + 1, len(rest)):]
            if not runes or len(runes) > MAX_RUNES:
                return failed("bad runeword line")
            c["kits"].append({"base": f[1], "sockets": to_int(f[2], 0), "runes": runes, "name": f[4]})
        elif kind == "L" and len(f) >= 6:
            ident = to_int(f[1], -1)
            if ident > 0:
                c["levels"].append({"id": ident, "act": to_int(f[2], 0), "note": to_int(f[3], 0), "waypoint": to_int(f[4], 255), "name": f[5]})
        elif kind == "U" and len(f) >= 5:
            ident, entry = to_int(f[1], -1), to_int(f[2], -1)
            if ident > 0 and entry > 0:
                c["ubers"].append({"id": ident, "entry": entry, "how": to_int(f[3], 0), "name": f[4]})
        elif kind == "X" and len(f) == MAX_LEVEL + 2:
            cls = to_int(f[1], -1)
            if 0 <= cls < CLASS_COUNT:
                c["thresholds"][cls] = [to_int(cell, -1) for cell in f[2:]]
    if not header:
        return failed("no catalog header")
    if not c["items"] or not c["levels"]:
        return failed("empty catalog")
    c["ok"] = True
    return c


def check_catalog(data: bytes) -> dict:
    if len(data) > MAX_CATALOG_BYTES:
        raise ExportError(f"dev menu catalog is {len(data)} bytes, over the {MAX_CATALOG_BYTES} byte limit")
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as e:
        raise ExportError(f"dev menu catalog is not UTF-8: {e}") from e
    cat = parse_catalog(text)
    if not cat["ok"]:
        raise ExportError(f"dev menu catalog is refused by parse_catalog: {cat['error']}")
    return cat


# ---- the 7 packages ----

FEATURES = {
    "player-pages": {
        "name": "Median XL 2012 Player Pages",
        "description": "Extra personal inventory page 6 (16 x 16) hosting the invtabs charm tab.",
        "config": player_pages_config,
        "keybinds": lambda src: [{"id": "open-charm-tab", "label": "Open Charm Tab", "default": "I"}],
        "credits": [
            PROJECT_CREDIT | {"role": "invtabs tab layout"},
            {"name": "wild-healer", "role": "aaa-player-page-host and Charm Inventory page packing rules, used with permission"},
        ],
    },
    "stash-tabs": {
        "name": "Median XL 2012 Stash Tabs",
        "description": "Named shared stash tabs for Median's single-stack items (Median) and Mystic Orbs (Orbs).",
        "config": stash_tabs_config,
        "credits": [PROJECT_CREDIT | {"role": "Median and Orbs tab layout"}, {"name": "Brother Laz", "role": "Median XL 2012 items"}],
    },
    "stash-send": {
        "name": "Median XL 2012 Stash Send",
        "description": "Send backpack items to a shared stash tab; stackable codes are the RotW stash slot codes.",
        "config": stash_send_config,
        "credits": [PROJECT_CREDIT | {"role": "send-to-stash rules and stackable code list"}],
    },
    "belt-refill": {
        "name": "Median XL 2012 Belt Refill",
        "description": "Refill the potion belt from the backpack; elixirs and the Goodberry are never refilled.",
        "config": belt_refill_config,
        "keybinds": belt_refill_keybinds,
        "credits": [
            PROJECT_CREDIT | {"role": "never_refill list and match_first_slot rule"},
            {"name": "jaycachou-svg", "role": "Auto Belt Refill, used with permission (2026-11-06)", "url": "https://github.com/jaycachou-svg/auto-belt-refill"},
        ],
    },
    "vendor-refresh": {
        "name": "Median XL 2012 Vendor Refresh",
        "description": "Reroll a vendor's normal stock on request, free of gold.",
        "config": vendor_refresh_config,
        "credits": [
            PROJECT_CREDIT | {"role": "vendor refresh rules"},
            {"name": "RuffnecKk", "role": "Vendor Stock Refresh 2.1.7, the idea this clean-room builtin follows", "license": "MIT",
             "url": "https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite"},
        ],
    },
    "combat-telemetry": {
        "name": "Median XL 2012 Combat Telemetry",
        "description": "Buff, floating damage and monster display streams for the client HUD.",
        "config": combat_telemetry_config,
        "credits": [
            PROJECT_CREDIT | {"role": "combat telemetry rules"},
            {"name": "Lukaszpg", "role": "Buff HUD (buff stream)", "license": "MIT", "url": "https://github.com/Lukaszpg/d2rl-buff-hud"},
            {"name": "RuffnecKk", "role": "Floating Damage (damage stream)", "license": "MIT", "url": "https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite"},
            {"name": "CelestialRayOne", "role": "Monster Display (monster stream)", "license": "MIT", "url": "https://github.com/CelestialRayOne/d2rloader_plugins"},
        ],
    },
    "dev-menu": {
        "name": "Median XL 2012 Dev Menu",
        "description": "Single-player developer menu: spawn items and runeword kits, travel, set level and stats.",
        "license": "MIT AND LicenseRef-Median-XL-2012-Content",
        "config": dev_menu_config,
        "keybinds": lambda src: [{"id": "dev-menu", "label": "Developer Menu", "default": "Ctrl+F12", "secondary_default": "F12"}],
        "files": lambda src: {CATALOG_REL: devmenu_catalog(src)},
        "credits": [PROJECT_CREDIT | {"role": "developer menu and catalog tooling"}, {"name": "Brother Laz", "role": "Median XL 2012 item, level and runeword names in the catalog"}],
    },
}
SLUGS = tuple(FEATURES)


def package_id(slug: str) -> str:
    return f"median-xl-2012-{slug}"


def build_manifest(slug: str, src: Path) -> dict:
    spec = FEATURES[slug]
    manifest = {
        "id": package_id(slug),
        "name": spec["name"],
        "version": VERSION,
        "side": "both",
        "description": spec["description"],
        "builtin_plugin": slug,
        "license": spec.get("license", "MIT"),
        "authors": ["Median XL 2012 contributors"],
        "credits": spec["credits"],
    }
    if "keybinds" in spec:
        manifest["keybinds"] = spec["keybinds"](src)
    manifest["config"] = {slug: spec["config"](src)}
    return manifest


# ---- TOML writer (stdlib only reads TOML) ----

def _key(k: str) -> str:
    return k if re.fullmatch(r"[A-Za-z0-9_-]+", k) else _str(k)


def _str(s: str) -> str:
    if not all(32 <= ord(ch) < 127 for ch in s):
        raise ExportError(f"manifest strings must be printable ASCII: {s!r}")
    return json.dumps(s)


def _val(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, str):
        return _str(v)
    if isinstance(v, list):
        return "[" + ", ".join(_val(x) for x in v) + "]"
    raise ExportError(f"unsupported TOML value {v!r}")


def _scalar_lines(key: str, v) -> list:
    one = f"{_key(key)} = {_val(v)}"
    if len(one) <= 110 or not isinstance(v, list) or any(isinstance(x, list) for x in v):
        return [one]
    out, cur = [f"{_key(key)} = ["], "   "
    for item in v:
        piece = f" {_val(item)},"
        if len(cur) + len(piece) > 110:
            out.append(cur)
            cur = "   "
        cur += piece
    return out + [cur, "]"]


def _is_aot(v) -> bool:
    return isinstance(v, list) and bool(v) and all(isinstance(x, dict) for x in v)


def _emit(lines: list, path: str, table: dict):
    scalars = [(k, v) for k, v in table.items() if not isinstance(v, dict) and not _is_aot(v)]
    if path and (scalars or not any(isinstance(v, dict) for v in table.values())):
        lines += ["", f"[{path}]"]
    for k, v in scalars:
        lines += _scalar_lines(k, v)
    for k, v in table.items():
        sub = f"{path}.{_key(k)}" if path else _key(k)
        if isinstance(v, dict):
            _emit(lines, sub, v)
        elif _is_aot(v):
            for item in v:
                lines += ["", f"[[{sub}]]"]
                for ik, iv in item.items():
                    lines += _scalar_lines(ik, iv)


def render_toml(manifest: dict) -> str:
    lines: list = []
    for k, v in manifest.items():
        if not isinstance(v, dict) and not _is_aot(v):
            lines += _scalar_lines(k, v)
    for k, v in manifest.items():
        if isinstance(v, dict):
            _emit(lines, _key(k), v)
        elif _is_aot(v):
            for item in v:
                lines += ["", f"[[{_key(k)}]]"]
                for ik, iv in item.items():
                    lines += _scalar_lines(ik, iv)
    return OWNERSHIP_HEADER + "\n".join(lines) + "\n"


def render_package(slug: str, src: Path) -> dict:
    """The package's files as {relative posix path: bytes}."""
    files = {MARKER: render_toml(build_manifest(slug, src)).encode("ascii")}
    extra = FEATURES[slug].get("files")
    if extra:
        files.update(extra(src))
    return files


# ---- export ----

def is_owned(out: Path) -> bool:
    marker = out / MARKER
    if out.is_symlink() or not marker.is_file() or marker.is_symlink():
        return False
    try:
        return marker.read_text(encoding="utf-8").startswith(OWNERSHIP_HEADER)
    except (OSError, UnicodeDecodeError):
        return False


def _tree_files(root: Path) -> dict:
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file() and not p.is_symlink()}


def check_target(out: Path):
    if out.is_symlink():
        raise ExportError(f"refusing to replace {out}: it is a symlink")
    if out.exists() and not (is_owned(out) or (out.is_dir() and not any(out.iterdir()))):
        raise ExportError(f"refusing to replace {out}: not an empty dir or an export_feature_mods.py-owned package")


def write_package(files: dict, out: Path) -> str:
    """Replace `out` atomically with `files`; returns 'unchanged' when the tree already holds exactly these bytes."""
    if out.is_dir() and is_owned(out) and _tree_files(out) == files:
        return "unchanged"
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp, old = out.parent / f".{out.name}.tmp-{os.getpid()}", out.parent / f".{out.name}.old-{os.getpid()}"
    shutil.rmtree(tmp, ignore_errors=True)
    try:
        for rel, data in files.items():
            dst = tmp / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(data)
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
    return "written"


def check_roots(src: Path, out_root: Path):
    src, out_root = src.resolve(), out_root.resolve()
    if not src.is_dir():
        raise ExportError(f"--source-root {src} is not a directory")
    if out_root == src or src in out_root.parents or out_root in src.parents:
        raise ExportError("--out-root and --source-root must not contain each other (the source tree is read-only)")


def export(src: Path, out_root: Path) -> dict:
    """Build all 7 packages first, then replace only the 7 owned directories; returns {slug: 'written' | 'unchanged'}."""
    check_roots(src, out_root)
    rendered = {slug: render_package(slug, src) for slug in SLUGS}
    for slug in SLUGS:
        check_target(out_root / package_id(slug))
    return {slug: write_package(files, out_root / package_id(slug)) for slug, files in rendered.items()}


# ---- verify ----

def _is_u8(v) -> bool:
    return type(v) is int and 0 <= v <= 255


def _is_u16_pos(v) -> bool:
    return type(v) is int and 1 <= v <= 65535


def _only_keys(table: dict, allowed, where: str, errors: list):
    extra = sorted(set(table) - set(allowed))
    if extra:
        errors.append(f"{where}: unknown keys {extra}")


def _filter_ok(text, where: str, errors: list):
    if not isinstance(text, str):
        errors.append(f"{where}: filter must be a string")
        return
    codes = [c.strip() for c in text.split(",") if c.strip()]
    if any(len(c.encode()) > 4 or not c.isascii() or any(ord(ch) < 32 or ord(ch) == 127 for ch in c) for c in codes):
        errors.append(f"{where}: filter codes are 1..=4 ASCII characters")
    if len(",".join(codes)) > 60:
        errors.append(f"{where}: filter list is too long")


def check_player_pages(cfg: dict) -> list:
    errors, pages, seen = [], cfg.get("pages", []), set()
    _only_keys(cfg, {"enabled", "pages"}, "config.player-pages", errors)
    if not isinstance(pages, list):
        return ["config.player-pages.pages must be an array of tables"]
    for p in pages:
        if not isinstance(p, dict):
            errors.append("pages entry must be a table")
            continue
        _only_keys(p, {"page_id", "cols", "rows", "name", "charm_rects"}, "pages entry", errors)
        pid, cols, rows = p.get("page_id"), p.get("cols"), p.get("rows")
        if not (_is_u8(pid) and _is_u8(cols) and _is_u8(rows)):
            errors.append("pages entry needs u8 page_id, cols and rows")
            continue
        where = f"pages[{pid}]"
        if pid not in (5, 6):
            errors.append(f"{where}: page_id must be an extra page id (5 or 6)")
        if pid in seen:
            errors.append(f"{where}: configured twice")
        seen.add(pid)
        if not (1 <= cols <= BACKPACK_EDGE and 1 <= rows <= BACKPACK_EDGE):
            errors.append(f"{where}: cols and rows must be 1..=16")
        rects = p.get("charm_rects", [])
        if not isinstance(rects, list) or len(rects) > 16 or not all(isinstance(r, list) and len(r) == 4 and all(_is_u8(v) for v in r) for r in rects):
            errors.append(f"{where}: charm_rects must be at most 16 [x, y, w, h] u8 rectangles")
            continue
        for i, (x, y, w, h) in enumerate(rects):
            if w == 0 or h == 0 or x + w > cols or y + h > rows:
                errors.append(f"{where}: charm rect {i} is empty or leaves the page")
            for ex, ey, ew, eh in rects[:i]:
                if x < ex + ew and ex < x + w and y < ey + eh and ey < y + h:
                    errors.append(f"{where}: overlapping charm rects")
        name = p.get("name", f"Page {pid}")
        if not isinstance(name, str) or not 1 <= len(name) <= 16 or not all(0x20 <= ord(ch) < 0x7F for ch in name):
            errors.append(f"{where}: name must be 1..=16 printable ASCII bytes")
    return errors


def check_stash_tabs(cfg: dict) -> list:
    errors, tabs, seen = [], cfg.get("tabs", []), set()
    _only_keys(cfg, {"enabled", "tabs"}, "config.stash-tabs", errors)
    if not isinstance(tabs, list) or len(tabs) > 255:
        return ["config.stash-tabs.tabs must be an array of at most 255 tables"]
    for t in tabs:
        if not isinstance(t, dict):
            errors.append("tabs entry must be a table")
            continue
        _only_keys(t, {"name", "width", "height", "allow", "deny"}, "tabs entry", errors)
        name = t.get("name")
        if not isinstance(name, str):
            errors.append("tabs entry needs a string name")
            continue
        name, where = name.strip(), f"tabs[{name.strip()}]"
        if not name or len(name.encode()) > 32 or any(ord(ch) < 32 or ord(ch) == 127 for ch in name):
            errors.append(f"{where}: name must be 1..=32 bytes without control characters")
        if name in seen:
            errors.append(f"{where}: duplicate tab name")
        seen.add(name)
        if not all(_is_u8(t.get(k)) and 1 <= t[k] <= 16 for k in ("width", "height")):
            errors.append(f"{where}: width and height must be 1..=16")
        for key in ("allow", "deny"):
            _filter_ok(t.get(key, ""), f"{where}.{key}", errors)
    return errors


def check_stash_send(cfg: dict) -> list:
    errors = []
    _only_keys(cfg, {"enabled", "stackable_pages", "stackable_codes"}, "config.stash-send", errors)
    pages, codes = cfg.get("stackable_pages"), cfg.get("stackable_codes")
    if not (isinstance(pages, list) and pages and all(_is_u8(p) for p in pages) and len(set(pages)) == len(pages)):
        errors.append("stackable_pages must be a non-empty array of unique u8 integers")
    if not (isinstance(codes, list) and codes and all(isinstance(c, str) and 1 <= len(c) <= 4 and c.isascii() for c in codes) and len(set(codes)) == len(codes)):
        errors.append("stackable_codes must be a non-empty array of unique 1..=4 character ASCII strings")
    return errors


def check_belt_refill(cfg: dict) -> list:
    errors = []
    _only_keys(cfg, {"enabled", "match_first_slot", "never_refill", "column1", "column2", "column3", "column4"}, "config.belt-refill", errors)
    if "match_first_slot" in cfg and not isinstance(cfg["match_first_slot"], bool):
        errors.append("match_first_slot must be a boolean")
    never = cfg.get("never_refill")
    if not (isinstance(never, list) and never and all(isinstance(c, str) and 1 <= len(c) <= 4 for c in never) and len(set(never)) == len(never)):
        errors.append("never_refill must be a non-empty array of unique 1..=4 character strings")
    for i in range(1, 5):
        col = cfg.get(f"column{i}")
        if col is not None and not (isinstance(col, dict) and set(col) <= {"consumables"} and all(isinstance(c, str) for c in col.get("consumables", []))):
            errors.append(f"column{i} must be a table with a consumables string array")
    return errors


def check_vendor_refresh(cfg: dict) -> list:
    errors = []
    _only_keys(cfg, {"enabled", "gold_cost"}, "config.vendor-refresh", errors)
    cost = cfg.get("gold_cost")
    if type(cost) is not int or not 0 <= cost <= 2**31 - 1:
        errors.append("gold_cost must be an integer in 0..=2147483647")
    return errors


def check_enabled_only(cfg: dict, builtin: str) -> list:
    errors = []
    _only_keys(cfg, {"enabled"}, f"config.{builtin}", errors)
    return errors


def check_dev_menu(cfg: dict) -> list:
    errors, ubers, seen = [], cfg.get("uber_levels"), set()
    _only_keys(cfg, {"enabled", "uber_levels"}, "config.dev-menu", errors)
    if not isinstance(ubers, list) or not ubers:
        errors.append("config.dev-menu.uber_levels must be a non-empty array of tables")
        return errors
    for i, entry in enumerate(ubers):
        where = f"uber_levels[{i}]"
        if not isinstance(entry, dict):
            errors.append(f"{where} must be a table")
            continue
        _only_keys(entry, UBER_LEVEL_FIELDS, where, errors)
        name = entry.get("name")
        if not isinstance(name, str) or not name.strip() or not all(0x20 <= ord(ch) < 0x7F for ch in name):
            errors.append(f"{where}.name must be a non-empty printable ASCII string")
        level_id, entry_id = entry.get("level_id"), entry.get("entry_level_id")
        if not _is_u16_pos(level_id):
            errors.append(f"{where}.level_id must be an integer in 1..=65535")
        elif level_id in seen:
            errors.append(f"{where}: duplicate level_id {level_id}")
        else:
            seen.add(level_id)
        if not _is_u16_pos(entry_id):
            errors.append(f"{where}.entry_level_id must be an integer in 1..=65535")
        for key in ("portal", "map_only"):
            if not isinstance(entry.get(key), bool):
                errors.append(f"{where}.{key} must be a boolean")
    return errors


CONFIG_CHECKS = {
    "player-pages": check_player_pages,
    "stash-tabs": check_stash_tabs,
    "stash-send": check_stash_send,
    "belt-refill": check_belt_refill,
    "vendor-refresh": check_vendor_refresh,
    "combat-telemetry": lambda cfg: check_enabled_only(cfg, "combat-telemetry"),
    "dev-menu": check_dev_menu,
}


def _str_fields(table, fields, required, where: str, errors: list):
    if not isinstance(table, dict):
        errors.append(f"{where} must be a table")
        return
    _only_keys(table, fields, where, errors)
    for k in required:
        if not isinstance(table.get(k), str) or not table[k]:
            errors.append(f"{where}.{k} must be a non-empty string")
    for k, v in table.items():
        if k in fields and not isinstance(v, str):
            errors.append(f"{where}.{k} must be a string")


def check_manifest(slug: str, meta: dict) -> list:
    """Errors of a parsed mod.toml against the d2-mod manifest v2 fields and the builtin's server config rules."""
    errors = []
    _only_keys(meta, MANIFEST_FIELDS, MARKER, errors)
    expect = {"id": package_id(slug), "side": "both", "builtin_plugin": slug}
    for key, want in expect.items():
        if meta.get(key) != want:
            errors.append(f"{MARKER}: {key} = {meta.get(key)!r}, expected {want!r}")
    if not re.fullmatch(r"[A-Za-z0-9._-]+", str(meta.get("id", ""))):
        errors.append(f"{MARKER}: id is not a valid plugin id")
    for key in ("name", "version", "license", "description"):
        if not isinstance(meta.get(key), str) or not meta[key]:
            errors.append(f"{MARKER}: {key} must be a non-empty string")
    if not (isinstance(meta.get("authors"), list) and all(isinstance(a, str) for a in meta["authors"])):
        errors.append(f"{MARKER}: authors must be a string array")
    credits = meta.get("credits")
    if not (isinstance(credits, list) and credits):
        errors.append(f"{MARKER}: credits must be a non-empty array of tables")
    else:
        for i, entry in enumerate(credits):
            _str_fields(entry, CREDIT_FIELDS, ("name",), f"credits[{i}]", errors)
    binds = meta.get("keybinds", [])
    if not isinstance(binds, list):
        errors.append(f"{MARKER}: keybinds must be an array of tables")
    else:
        for i, entry in enumerate(binds):
            _str_fields(entry, KEYBIND_FIELDS, ("id", "label"), f"keybinds[{i}]", errors)
        ids = [b.get("id") for b in binds if isinstance(b, dict)]
        if len(set(ids)) != len(ids):
            errors.append(f"{MARKER}: duplicate keybind ids")
    config = meta.get("config")
    if not (isinstance(config, dict) and set(config) == {slug} and isinstance(config[slug], dict)):
        errors.append(f"{MARKER}: config must hold exactly the [config.{slug}] table")
        return errors
    want_enabled = slug != "stash-tabs"
    if config[slug].get("enabled") is not want_enabled:
        errors.append(f"{MARKER}: config.{slug}.enabled must be {str(want_enabled).lower()}")
    return errors + [f"{MARKER}: {e}" for e in CONFIG_CHECKS[slug](config[slug])]


def verify_package(slug: str, out: Path) -> tuple:
    """Return (errors, summary) of one exported package directory."""
    errors, summary = [], {}
    if out.is_symlink() or not out.is_dir():
        return [f"{out} is not a package directory"], summary
    if not is_owned(out):
        errors.append(f"{MARKER}: missing the {OWNERSHIP_HEADER.strip()!r} ownership marker line")
    try:
        meta = tomllib.loads((out / MARKER).read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
        return errors + [f"{MARKER}: {e}"], summary
    errors += check_manifest(slug, meta)
    cfg = meta.get("config", {}).get(slug, {}) if isinstance(meta.get("config"), dict) else {}
    for key in ("pages", "tabs", "stackable_pages", "stackable_codes", "never_refill", "uber_levels"):
        if isinstance(cfg.get(key), list):
            summary[key] = len(cfg[key])
    if "gold_cost" in cfg:
        summary["gold_cost"] = cfg["gold_cost"]
    summary["keybinds"] = len(meta.get("keybinds", [])) if isinstance(meta.get("keybinds"), list) else 0
    expected = {MARKER} | ({CATALOG_REL} if slug == "dev-menu" else set())
    found = {p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file() or p.is_symlink()}
    if found != expected:
        errors.append(f"unexpected package files: extra {sorted(found - expected)}, missing {sorted(expected - found)}")
    if slug == "dev-menu" and CATALOG_REL in found:
        try:
            cat = check_catalog((out / CATALOG_REL).read_bytes())
            summary.update(items=len(cat["items"]), kits=len(cat["kits"]), levels=len(cat["levels"]), ubers=len(cat["ubers"]), classes=len(cat["thresholds"]))
            if cfg.get("uber_levels") != uber_levels_from_catalog(cat):
                errors.append(f"{MARKER}: config.dev-menu.uber_levels does not match {CATALOG_REL} U lines")
        except (ExportError, OSError) as e:
            errors.append(f"{CATALOG_REL}: {e}")
    return errors, summary


def verify(out_root: Path) -> tuple:
    """Return (errors, {slug: summary}) for the 7 packages under `out_root`."""
    errors, summaries = [], {}
    for slug in SLUGS:
        pkg_errors, summaries[slug] = verify_package(slug, out_root / package_id(slug))
        errors += [f"{package_id(slug)}: {e}" for e in pkg_errors]
    return errors, summaries


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--source-root", default=DEFAULT_SOURCE_ROOT, type=Path, help="read-only mod source checkout (or set D2MOD_SOURCE)")
    ap.add_argument("--out-root", default=str(DEFAULT_OUT_ROOT), help=f"mods directory holding the 7 packages (default {DEFAULT_OUT_ROOT})")
    ap.add_argument("--verify-only", "--verify", dest="verify_only", action="store_true", help="only validate the existing packages under --out-root")
    args = ap.parse_args(argv)
    out_root = Path(args.out_root)
    try:
        if not args.verify_only:
            if args.source_root is None:
                raise ExportError("pass --source-root <path> (or set D2MOD_SOURCE) pointing to the mod source checkout")
            print(f"source: {args.source_root}\nout:    {out_root}")
            for slug, state in export(args.source_root, out_root).items():
                print(f"  {package_id(slug):28s} {state}")
        errors, summaries = verify(out_root)
    except ExportError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    print(f"verify {out_root}:")
    for slug, summary in summaries.items():
        print(f"  {package_id(slug):28s} " + " ".join(f"{k}={v}" for k, v in summary.items()))
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        print(f"verify FAILED ({len(errors)} errors)", file=sys.stderr)
        return 1
    print(f"verify OK: {len(SLUGS)} packages")
    return 0


if __name__ == "__main__":
    sys.exit(main())
