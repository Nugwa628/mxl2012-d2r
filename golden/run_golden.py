#!/usr/bin/env python3
"""Compile <rule>_emit.cpp golden emitters against the oracle C++ headers and write <rule>.tsv."""
import argparse
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
RULE_RE = re.compile(r"[A-Za-z0-9_]+")
INCLUDE_SUBDIRS = ("plugin/src", "invtabs/src", "statbook/src")
MAX_DIFF_LINES = 40


class GoldenError(Exception):
    pass


def env_or(flag_value, env_name):
    return flag_value if flag_value is not None else os.environ.get(env_name)


def oracle_sha(oracle_root):
    res = subprocess.run(["git", "-C", str(oracle_root), "rev-parse", "HEAD"], capture_output=True, text=True)
    if res.returncode != 0:
        raise GoldenError(f"git rev-parse HEAD failed in {oracle_root}: {res.stderr.strip()}")
    return res.stdout.strip()[:8]


def compile_emitter(cxx, rule, emitters_dir, oracle_root, scratch_dir, sha):
    src = emitters_dir / f"{rule}_emit.cpp"
    if not src.is_file():
        raise GoldenError(f"emitter source not found: {src}")
    bin_dir = scratch_dir / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    exe = bin_dir / f"{rule}_emit"
    cmd = [cxx, "-std=c++20", "-O2", f'-DGOLDEN_ORACLE_SHA="{sha}"', "-I", str(HERE)]
    for sub in INCLUDE_SUBDIRS:
        if (oracle_root / sub).is_dir():
            cmd += ["-I", str(oracle_root / sub)]
    cmd += [str(src), "-o", str(exe)]
    try:
        res = subprocess.run(cmd, capture_output=True, text=True)
    except OSError as exc:
        raise GoldenError(f"cannot run compiler {cxx!r}: {exc}") from exc
    if res.returncode != 0:
        raise GoldenError(f"compile failed for {rule}:\n{res.stderr.strip()}")
    return exe


def emit_rule(rule, args, oracle_root, scratch_dir, sha, dest_dir):
    exe = compile_emitter(args.cxx, rule, args.emitters_dir, oracle_root, scratch_dir, sha)
    res = subprocess.run([str(exe)], capture_output=True)
    if res.returncode != 0:
        raise GoldenError(f"emitter {rule} exited {res.returncode}: {res.stderr.decode(errors='replace').strip()}")
    dest_dir.mkdir(parents=True, exist_ok=True)
    out = dest_dir / f"{rule}.tsv"
    out.write_bytes(res.stdout)
    return out


def diff_summary(rule, expected, actual):
    a = expected.decode(errors="replace").splitlines(keepends=True)
    b = actual.decode(errors="replace").splitlines(keepends=True)
    lines = list(difflib.unified_diff(a, b, f"{rule}.tsv (committed)", f"{rule}.tsv (regenerated)"))
    shown = "".join(lines[:MAX_DIFF_LINES])
    more = len(lines) - MAX_DIFF_LINES
    return shown + (f"... {more} more diff lines\n" if more > 0 else "")


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("rules", nargs="*", help="rule names; compiles <emitters-dir>/<rule>_emit.cpp")
    p.add_argument("--oracle-root", help="read-only oracle repo root (env GOLDEN_ORACLE_ROOT)")
    p.add_argument("--scratch-dir", help="dir for compiled emitters (env GOLDEN_SCRATCH_DIR)")
    p.add_argument("--out-dir", help="dir for <rule>.tsv files (env GOLDEN_OUT_DIR)")
    p.add_argument("--emitters-dir", type=Path, default=HERE, help="dir holding *_emit.cpp (default: this script's dir)")
    p.add_argument("--cxx", default="g++", help="C++ compiler (default: g++)")
    p.add_argument("--all", action="store_true", help="emit every *_emit.cpp in --emitters-dir, sorted")
    p.add_argument("--check", action="store_true", help="regenerate and diff against --out-dir; exit 1 on drift")
    return p.parse_args(argv)


def run(args):
    oracle = env_or(args.oracle_root, "GOLDEN_ORACLE_ROOT")
    scratch = env_or(args.scratch_dir, "GOLDEN_SCRATCH_DIR")
    out = env_or(args.out_dir, "GOLDEN_OUT_DIR")
    for name, val, flag in (("oracle root", oracle, "--oracle-root"), ("scratch dir", scratch, "--scratch-dir"),
                            ("out dir", out, "--out-dir")):
        if not val:
            raise GoldenError(f"missing {name}: pass {flag} or set the matching GOLDEN_* environment variable")
    oracle_root, scratch_dir, out_dir = Path(oracle).resolve(), Path(scratch).resolve(), Path(out).resolve()
    if not oracle_root.is_dir():
        raise GoldenError(f"oracle root is not a directory: {oracle_root}")
    if shutil.which(args.cxx) is None:
        raise GoldenError(f"compiler not found: {args.cxx}")
    args.emitters_dir = args.emitters_dir.resolve()
    rules = list(args.rules)
    if args.all:
        rules += sorted(p.name[: -len("_emit.cpp")] for p in args.emitters_dir.glob("*_emit.cpp"))
    if not rules:
        raise GoldenError("no rules given: name rules or pass --all (and no *_emit.cpp found)" if args.all
                          else "no rules given: name rules or pass --all")
    bad = [r for r in rules if not RULE_RE.fullmatch(r)]
    if bad:
        raise GoldenError(f"invalid rule name(s): {', '.join(bad)}")
    rules = list(dict.fromkeys(rules))
    sha = oracle_sha(oracle_root)
    scratch_dir.mkdir(parents=True, exist_ok=True)

    if not args.check:
        for rule in rules:
            path = emit_rule(rule, args, oracle_root, scratch_dir, sha, out_dir)
            print(f"emitted {rule} -> {path}")
        return 0

    drifted = []
    with tempfile.TemporaryDirectory(dir=scratch_dir) as tmp:
        for rule in rules:
            fresh = emit_rule(rule, args, oracle_root, scratch_dir, sha, Path(tmp)).read_bytes()
            committed = out_dir / f"{rule}.tsv"
            if not committed.is_file():
                drifted.append(rule)
                print(f"DRIFT {rule}: missing {committed}", file=sys.stderr)
            elif committed.read_bytes() != fresh:
                drifted.append(rule)
                print(f"DRIFT {rule}: {committed} differs from regenerated output", file=sys.stderr)
                print(diff_summary(rule, committed.read_bytes(), fresh), end="", file=sys.stderr)
            else:
                print(f"ok {rule}")
    if drifted:
        print(f"golden check failed: {len(drifted)} of {len(rules)} drifted: {', '.join(drifted)}", file=sys.stderr)
        return 1
    return 0


def main(argv=None):
    try:
        return run(parse_args(sys.argv[1:] if argv is None else argv))
    except GoldenError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
