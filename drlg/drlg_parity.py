#!/usr/bin/env python3
"""DRLG parity comparator: diffs server and engine snapshot JSONL (schema v1) per (level, seed, diff).

Modes
  live     --server-bin B --engine-bin B   run both snapshot binaries, parse stdout JSONL, diff
  offline  --server-jsonl F --engine-jsonl F   diff two saved dumps

Per line (`x_*` keys are ignored everywhere):
  status   both skipped -> skipped (non-failing); error on either side -> error; ok vs non-ok -> mismatch
  rect, drlg_type, collision_fnv1a64   exact equality
  rooms    multiset over (x,y,w,h,preset_def,ds1,variant,flags), so array order never matters;
           room_geom_diff counts rooms whose (x,y,w,h,flags) has no counterpart on the other side,
           preset_ds1_diff counts geometrically matched rooms whose (preset_def,ds1,variant) differ
  warps    sorted multiset of (x,y,dest)
  a (level,seed,diff) key present on one side only is a mismatch

Exit codes: 0 no mismatch and no error (skipped allowed), 1 any mismatch or error, 2 usage or IO error.

levels.tsv (columns level, name, act, drlg_type, new_ds1, remade, flat), derived from the mod's
levels.txt, lvlprest.txt, lvlmaze.txt and DS1 overlay tree against the vanilla extract; act is 1..5:
  new_ds1  1 if any lvlprest row of the level lists a DS1 that exists in the mod's own tiles tree
  remade   1 if the level is absent from vanilla, or any of its layout columns (SizeX/Y incl. N and H,
           OffsetX/Y, DrlgType, LevelType, Vis0-7, Warp0-7), its lvlprest rows or its lvlmaze row
           differ from vanilla (level 0 Null is never remade)
  flat     1 if DrlgType is 2 (preset) and all lvlprest rows of the level together list exactly one DS1
"""
import argparse
import collections
import json
import os
import subprocess
import sys

ROOM_KEYS = ("x", "y", "w", "h", "preset_def", "ds1", "variant", "flags")
REPORT_COLS = ("level", "name", "act", "drlg_type", "new_ds1", "remade", "flat", "total", "ok", "mismatch",
               "skipped", "error", "status_diff", "rect_diff", "type_diff", "room_geom_diff",
               "preset_ds1_diff", "warp_diff", "collision_diff", "missing", "first_mismatch")
FIELD_COLS = {"status": "status_diff", "rect": "rect_diff", "drlg_type": "type_diff", "warps": "warp_diff",
              "collision_fnv1a64": "collision_diff", "missing": "missing"}


class UsageError(Exception):
    pass


def _norm(v):
    return tuple(_norm(i) for i in v) if isinstance(v, list) else v


def _sort_key(t):
    return tuple((0, 0) if v is None else (1, v) for v in t)


def parse_jsonl(text, label):
    out = {}
    for n, raw in enumerate(text.splitlines(), 1):
        if not raw.strip():
            continue
        try:
            obj = json.loads(raw)
            key = (int(obj["level"]), int(obj["seed"]), int(obj["diff"]))
        except (ValueError, KeyError, TypeError) as exc:
            raise UsageError(f"{label}:{n}: bad snapshot line ({exc})")
        if key in out:
            raise UsageError(f"{label}:{n}: duplicate key {key}")
        out[key] = obj
    return out


def room_counter(rooms):
    return collections.Counter(tuple(_norm(r.get(k)) for k in ROOM_KEYS) for r in rooms)


def diff_rooms(sr, er):
    a, b = room_counter(sr), room_counter(er)
    if a == b:
        return 0, 0
    geo_a = collections.Counter()
    geo_b = collections.Counter()
    pre_a = collections.defaultdict(collections.Counter)
    pre_b = collections.defaultdict(collections.Counter)
    for k, c in a.items():
        geo_a[k[:4] + k[7:]] += c
        pre_a[k[:4] + k[7:]][k[4:7]] += c
    for k, c in b.items():
        geo_b[k[:4] + k[7:]] += c
        pre_b[k[:4] + k[7:]][k[4:7]] += c
    geom = sum(((geo_a - geo_b) + (geo_b - geo_a)).values())
    preset = 0
    for g in set(geo_a) & set(geo_b):
        preset += min(sum((pre_a[g] - pre_b[g]).values()), sum((pre_b[g] - pre_a[g]).values()))
    return geom, preset


def compare_pair(s, e):
    """Return (kind, fields, detail, geom, preset); kind is ok, mismatch, skipped or error."""
    ss, es = s.get("status"), e.get("status")
    if ss == "skipped" and es == "skipped":
        return "skipped", [], "", 0, 0
    if "error" in (ss, es):
        return "error", ["status"], f"server={ss}:{s.get('error', '')} engine={es}:{e.get('error', '')}", 0, 0
    if ss != es or ss != "ok":
        return "mismatch", ["status"], f"server={ss} engine={es}", 0, 0
    fields, details, geom, preset = [], [], 0, 0
    for k in ("rect", "drlg_type", "collision_fnv1a64"):
        if _norm(s.get(k)) != _norm(e.get(k)):
            fields.append(k)
            details.append(f"{k} server={s.get(k)} engine={e.get(k)}")
    sw = sorted((_norm(w.get("x")), _norm(w.get("y")), _norm(w.get("dest"))) for w in s.get("warps") or [])
    ew = sorted((_norm(w.get("x")), _norm(w.get("y")), _norm(w.get("dest"))) for w in e.get("warps") or [])
    if sw != ew:
        fields.append("warps")
        details.append(f"warps server={len(sw)} engine={len(ew)}")
    if room_counter(s.get("rooms") or []) != room_counter(e.get("rooms") or []):
        geom, preset = diff_rooms(s.get("rooms") or [], e.get("rooms") or [])
        details.append(f"rooms geom={geom} preset_ds1={preset}")
    return ("mismatch" if details else "ok"), fields, "; ".join(details), geom, preset


def compare_dumps(server, engine):
    rows = []
    for key in sorted(set(server) | set(engine)):
        s, e = server.get(key), engine.get(key)
        if s is None or e is None:
            side = "server" if s is None else "engine"
            rec = ("mismatch", ["missing"], f"missing on {side}", 0, 0)
        else:
            rec = compare_pair(s, e)
        rows.append(dict(zip(("level", "seed", "diff", "kind", "fields", "detail", "geom", "preset"), key + rec)))
    return rows


def load_levels(path):
    meta = {}
    with open(path, encoding="utf-8") as fh:
        head = fh.readline().rstrip("\n").split("\t")
        for line in fh:
            if line.strip():
                row = dict(zip(head, line.rstrip("\n").split("\t")))
                meta[int(row["level"])] = row
    return meta


def build_report(rows, meta):
    levels = collections.OrderedDict()
    for r in rows:
        m = meta.get(r["level"], {})
        d = levels.setdefault(r["level"], dict.fromkeys(REPORT_COLS, 0))
        for col in ("name", "act", "drlg_type", "new_ds1", "remade", "flat"):
            d[col] = m.get(col, "")
        d["level"] = r["level"]
        d["total"] += 1
        d[r["kind"]] += 1
        if r["kind"] in ("mismatch", "error"):
            for f in r["fields"]:
                d[FIELD_COLS[f]] += 1
            d["room_geom_diff"] += r["geom"]
            d["preset_ds1_diff"] += r["preset"]
        if r["kind"] in ("mismatch", "error") and not d["first_mismatch"]:
            d["first_mismatch"] = f"seed={r['seed']} diff={r['diff']} {r['detail']}"[:200]
    return list(levels.values())


def write_tsv(path, report):
    with open(path, "w", encoding="utf-8", newline="") as fh:
        fh.write("\t".join(REPORT_COLS) + "\n")
        for d in report:
            fh.write("\t".join(str(d[c]).replace("\t", " ").replace("\n", " ") for c in REPORT_COLS) + "\n")


def run_binary(label, binary, args, timeout):
    try:
        proc = subprocess.run([binary] + args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                              timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise UsageError(f"{label}: cannot run {binary}: {exc}")
    if proc.returncode != 0:
        raise UsageError(f"{label}: exit {proc.returncode}: {proc.stderr.strip()[-300:]}")
    return proc.stdout


def producer_args(a):
    out = ["--levels", a.levels, "--seeds", a.seeds, "--diff", a.diffs]
    for flag, val in (("--game-dir", a.game_dir), ("--mods-dir", a.mods_dir), ("--data-profile", a.data_profile)):
        if val:
            out += [flag, val]
    return out


def read_text(path):
    try:
        with open(path, encoding="utf-8") as fh:
            return fh.read()
    except OSError as exc:
        raise UsageError(f"cannot read {path}: {exc}")


def save_text(path, text):
    try:
        with open(path, "w", encoding="utf-8", newline="") as fh:
            fh.write(text)
    except OSError as exc:
        raise UsageError(f"cannot write {path}: {exc}")


def build_parser():
    p = argparse.ArgumentParser(prog="drlg_parity", description="Compare server and engine DRLG snapshots.")
    p.add_argument("--server-bin")
    p.add_argument("--engine-bin")
    p.add_argument("--server-jsonl")
    p.add_argument("--engine-jsonl")
    p.add_argument("--game-dir")
    p.add_argument("--mods-dir")
    p.add_argument("--data-profile")
    p.add_argument("--levels", default="all")
    p.add_argument("--seeds", default="1..64", help="seed 0 is rejected by the engine (ZeroSeed), so the default starts at 1")
    p.add_argument("--diffs", default="0..2")
    p.add_argument("--levels-tsv", help="manifest to join (default: levels.tsv beside this script)")
    p.add_argument("--out-tsv")
    p.add_argument("--save-server-jsonl")
    p.add_argument("--save-engine-jsonl")
    p.add_argument("--timeout", type=float, default=None, help="seconds per snapshot binary")
    return p


def run(argv):
    p = build_parser()
    a = p.parse_args(argv)
    live = bool(a.server_bin or a.engine_bin)
    offline = bool(a.server_jsonl or a.engine_jsonl)
    if live == offline or (live and not (a.server_bin and a.engine_bin)) or (
            offline and not (a.server_jsonl and a.engine_jsonl)):
        p.error("give either --server-bin and --engine-bin, or --server-jsonl and --engine-jsonl")
    if live:
        texts = [run_binary(n, b, producer_args(a), a.timeout)
                 for n, b in (("server", a.server_bin), ("engine", a.engine_bin))]
        for path, text in ((a.save_server_jsonl, texts[0]), (a.save_engine_jsonl, texts[1])):
            if path:
                save_text(path, text)
    else:
        texts = [read_text(a.server_jsonl), read_text(a.engine_jsonl)]
    rows = compare_dumps(parse_jsonl(texts[0], "server"), parse_jsonl(texts[1], "engine"))
    tsv = a.levels_tsv or os.path.join(os.path.dirname(os.path.abspath(__file__)), "levels.tsv")
    try:
        meta = load_levels(tsv) if (a.levels_tsv or os.path.exists(tsv)) else {}
    except (OSError, KeyError, ValueError) as exc:
        raise UsageError(f"cannot read levels manifest {tsv}: {exc}")
    report = build_report(rows, meta)
    if a.out_tsv:
        try:
            write_tsv(a.out_tsv, report)
        except OSError as exc:
            raise UsageError(f"cannot write {a.out_tsv}: {exc}")
    counts = collections.Counter(r["kind"] for r in rows)
    print(f"drlg_parity: {len(rows)} keys, {len(report)} levels: ok={counts['ok']} mismatch={counts['mismatch']} "
          f"skipped={counts['skipped']} error={counts['error']}")
    for d in [d for d in report if d["mismatch"] or d["error"]][:20]:
        print(f"  level {d['level']} {d['name']}: mismatch={d['mismatch']} error={d['error']} "
              f"first: {d['first_mismatch']}")
    return 1 if counts["mismatch"] or counts["error"] else 0


def main(argv=None):
    try:
        return run(sys.argv[1:] if argv is None else argv)
    except UsageError as exc:
        print(f"drlg_parity: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
