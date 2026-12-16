#!/usr/bin/env python3
"""Phase 1 Gate A: the headless vertical slice, one command.

Runs the server slice (native), the client slice (cross-built for Windows, run under Wine) and the offline
`05 'RD'` importer on the exported extended package, compares the values both slices print, and exits 0 only if
every check passes.

    verify_p1_vertical_slice.py --game-dir GAME --mod-dir PACKAGE [--cache-dir CACHE]

Directories default to $D2R_GAME, $D2R_MOD_DIR, $D2R_CACHE_DIR; the repositories default to the siblings of this
tool's repository (d2-server, d2r-client, d2-proto) or $D2_SERVER_DIR, $D2R_CLIENT_DIR, $D2_PROTO_DIR.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VSLICE = re.compile(r"^VSLICE (PASS|FAIL) (\S+)\s*(.*)$")
DATA = re.compile(r"^VSLICE DATA (.*)$")
FORBIDDEN = re.compile("m" "xl|/ho" "me/", re.I)
WINE_ENV = {"D2R_AUDIO": "0", "D2R_MUSIC": "0", "D2R_AUDIO_3D": "0", "D2R_AUDIO_STEAM": "0", "D2R_LOGO_VIDEO": "0", "D2R_AUDIO_OFFLINE": "44100", "WINEDEBUG": "-all"}


class Rows:
    def __init__(self):
        self.rows = []

    def add(self, name, ok, note=""):
        self.rows.append((name, bool(ok), note.strip()))

    def table(self):
        width = max(len(n) for n, _, _ in self.rows)
        lines = [f"{'CHECK'.ljust(width)}  RESULT  NOTE"]
        lines += [f"{n.ljust(width)}  {'PASS' if ok else 'FAIL'}    {note[:150]}" for n, ok, note in self.rows]
        failed = sum(not ok for _, ok, _ in self.rows)
        lines.append(f"{len(self.rows) - failed}/{len(self.rows)} checks passed")
        return "\n".join(lines)

    def ok(self):
        return all(ok for _, ok, _ in self.rows)


def run(cmd, cwd, env, log, timeout):
    """Runs `cmd`, appends everything to `log` and returns (exit code, combined output)."""
    try:
        done = subprocess.run(cmd, cwd=cwd, env=env, text=True, errors="replace", capture_output=True, timeout=timeout)
        code, out = done.returncode, done.stdout + done.stderr
    except subprocess.TimeoutExpired as error:
        code, out = 124, f"timed out after {timeout}s\n{(error.stdout or b'')!r}"
    except OSError as error:
        code, out = 127, str(error)
    with open(log, "a", encoding="utf-8") as sink:
        sink.write(f"$ {' '.join(map(str, cmd))}\n{out}\n")
    return code, out


def slice_rows(rows, prefix, code, out, expected):
    """Turns the `VSLICE PASS|FAIL id` lines of a test run into rows; a missing id fails."""
    seen = {}
    for line in out.splitlines():
        match = VSLICE.match(line.strip())
        if match:
            seen[match.group(2)] = (match.group(1) == "PASS", match.group(3))
    for name in expected:
        ok, note = seen.pop(name, (False, "no result line"))
        rows.add(f"{prefix}:{name}", ok, note)
    for name, (ok, note) in seen.items():
        rows.add(f"{prefix}:{name}", ok, note)
    if not seen and not expected and code != 0:
        rows.add(f"{prefix}:run", False, f"exit {code}")
    data = {}
    for line in out.splitlines():
        match = DATA.match(line.strip())
        if match:
            data.update(kv.split("=", 1) for kv in match.group(1).split())
    return data


def server_slice(args, env, rows, log):
    env = {**env, "D2_SERVER_TEST_DATA_D2R": args.game_dir, "D2_SERVER_EXTENDED_MOD_DIR": args.mod_dir, "D2R_CACHE_DIR": args.cache_dir}
    if args.server_target:
        env["CARGO_TARGET_DIR"] = args.server_target
    code, out = run(["cargo", "test", "--test", "extended_vertical_slice", "--", "--nocapture"], args.server_dir, env, log, 3600)
    expected = [
        "mod-boot-extended-profile", "handshake-wide-stats-both-directions", "live-world-joins-real-package", "wide-stat-frames-two-byte-ids",
        "backpack-10x6-cell-9-5", "formula-skill-points-spend", "skill-select-and-cast-dispatch", "cube-10x8-transmute",
        "extended-save-round-trip-and-cross-rejection", "namespaced-strings-server-side",
    ]
    return slice_rows(rows, "server", code, out, expected)


def client_slice(args, env, rows, log, work):
    mods = work / "client-mods"
    mods.mkdir(parents=True, exist_ok=True)
    os.symlink(args.mod_dir, mods / "package")
    env = {**env, **WINE_ENV, "D2R_VS_MODS_DIR": str(mods), "D2R_GAME_FILES": args.game_dir, "D2R_MOD_DIR": args.mod_dir, "D2R_CACHE_DIR": args.cache_dir}
    if args.client_target:
        env["CARGO_TARGET_DIR"] = args.client_target
    triple = "x86_64-pc-windows-gnu"
    build = ["cargo", "zigbuild", "--target", triple, "--profile", "iter", "--features", "world", "--test", "extended_vertical_slice", "--message-format=json-render-diagnostics"]
    code, out = run(build, args.client_dir, env, log, 7200)
    exe = None
    for line in out.splitlines():
        if line.startswith("{"):
            try:
                message = json.loads(line)
            except ValueError:
                continue
            if message.get("reason") == "compiler-artifact" and message.get("executable") and message["target"]["name"] == "extended_vertical_slice":
                exe = message["executable"]
    if code != 0 or not exe:
        rows.add("client:build", False, f"cargo zigbuild exit {code}, see {log}")
        return {}
    prefix = Path(args.wine_prefix)
    prefix.mkdir(parents=True, exist_ok=True)
    env["WINEPREFIX"] = str(prefix)
    code, out = run(["wine", exe, "--nocapture", "--test-threads=1"], args.client_dir, env, log, 3600)
    expected = [
        "client-extended-profile-overlay-hash", "client-handshake-wide-stats-both-directions", "client-grids-10x6-backpack-10x8-cube",
        "client-skpoints-formula-evaluation", "client-wide-stat-wire-decode", "client-namespaced-strings-engine-side",
    ]
    return slice_rows(rows, "client", code, out, expected)


def importer(args, env, rows, log, work):
    """The offline `05 'RD'` importer on its synthetic character, sidecar and shared stash, in an isolated temp dir."""
    tmp = work / "importer"
    tmp.mkdir(parents=True, exist_ok=True)
    env = {**env, "TMPDIR": str(tmp), "TMP": str(tmp), "TEMP": str(tmp)}
    if args.proto_target:
        env["CARGO_TARGET_DIR"] = args.proto_target
    tests = ["offline_05rd_sidecar_and_save_stash_import_work_and_reject_tampering", "cli_binary_imports_offline_character_and_stash_safely"]
    cmd = ["cargo", "test", "-p", "d2-save", "--test", "extended_save_stash", "--", "--exact", *tests]
    code, out = run(cmd, args.proto_dir, env, log, 3600)
    for name in tests:
        ok = re.search(rf"^test {re.escape(name)} \.\.\. ok$", out, re.M) is not None
        rows.add(f"importer:{name}", ok, "" if ok else f"exit {code}")
    leftovers = [p.name for p in tmp.iterdir()]
    rows.add("importer:fixtures-isolated-in-cache-tmp", not any(d.startswith("d2_save_import_test") for d in leftovers), f"left behind: {leftovers}" if leftovers else "cleaned up")


def hygiene(rows, args):
    files = (Path(args.server_dir) / "tests/extended_vertical_slice.rs", Path(args.client_dir) / "tests/extended_vertical_slice.rs", Path(__file__).resolve())
    for path in files:
        hits = [n for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1) if FORBIDDEN.search(line)] if path.exists() else [0]
        rows.add(f"hygiene:{path.name}:{path.parent.parent.name}", not hits, f"forbidden text on lines {hits[:5]}" if hits else "")


def cross_check(rows, server, client):
    """Both slices read the same package, so the values they print must agree."""
    for key in ("stats", "backpack", "cube", "skill", "ranks"):
        a, b = server.get(key), client.get(key)
        rows.add(f"cross:{key}", a is not None and a == b, f"server={a} client={b}")


def main():
    env = os.environ
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--game-dir", default=env.get("D2R_GAME"))
    parser.add_argument("--mod-dir", default=env.get("D2R_MOD_DIR"))
    parser.add_argument("--cache-dir", default=env.get("D2R_CACHE_DIR") or tempfile.gettempdir())
    parser.add_argument("--server-dir", default=env.get("D2_SERVER_DIR") or str(ROOT / "d2-server"))
    parser.add_argument("--client-dir", default=env.get("D2R_CLIENT_DIR") or str(ROOT / "d2r-client"))
    parser.add_argument("--proto-dir", default=env.get("D2_PROTO_DIR") or str(ROOT / "d2-proto"))
    parser.add_argument("--server-target", default=env.get("D2_SERVER_TARGET_DIR"))
    parser.add_argument("--client-target", default=env.get("D2R_CLIENT_TARGET_DIR"))
    parser.add_argument("--proto-target", default=env.get("D2_PROTO_TARGET_DIR"))
    parser.add_argument("--wine-prefix", default=env.get("WINEPREFIX") or str(Path(tempfile.gettempdir()) / "p1-vs-wineprefix"))
    parser.add_argument("--skip", action="append", default=[], choices=["server", "client", "importer"])
    args = parser.parse_args()
    for flag in ("game_dir", "mod_dir"):
        if not getattr(args, flag) or not Path(getattr(args, flag)).is_dir():
            parser.error(f"--{flag.replace('_', '-')} must name an existing directory")
    args.game_dir, args.mod_dir = str(Path(args.game_dir).resolve()), str(Path(args.mod_dir).resolve())
    work = Path(args.cache_dir) / "p1-vs-tmp"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True, exist_ok=True)
    log = work / "p1-vertical-slice.log"
    rows = Rows()
    server = client = {}
    if "server" not in args.skip:
        server = server_slice(args, dict(env), rows, log)
    if "client" not in args.skip:
        client = client_slice(args, dict(env), rows, log, work)
    if "importer" not in args.skip:
        importer(args, dict(env), rows, log, work)
    if not args.skip:
        cross_check(rows, server, client)
    hygiene(rows, args)
    print(rows.table())
    print(f"full log: {log}")
    return 0 if rows.ok() else 1


if __name__ == "__main__":
    sys.exit(main())
