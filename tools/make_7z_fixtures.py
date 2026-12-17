#!/usr/bin/env python3
"""Regenerate the small 7z fixtures under crates/launcher-core/tests/fixtures/sevenz (needs system 7z)."""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/launcher-core/tests/fixtures/sevenz"
SEVENZIP = os.environ.get("SEVENZIP", "/usr/bin/7z")
COMMON = ["-mtm=off", "-mtc=off", "-mta=off", "-bd", "-y"]


def payload(seed: int, size: int) -> bytes:
    out = bytearray()
    counter = 0
    while len(out) < size:
        out += hashlib.sha256(f"{seed}:{counter}".encode()).digest()
        counter += 1
    return bytes(out[:size])


def build_tree(base: Path) -> dict:
    client = base / "client"
    files = {
        "client/readme.txt": b"hello from the launcher fixture\n" * 8,
        "client/bin/tool.dat": payload(1, 3000),
        "client/mods/alpha/mod.toml": b'id = "alpha"\n',
        "client/mods/alpha/data/big.bin": payload(2, 70000),
        "client/mods/beta/notes.txt": (b"line of text\n" * 400),
        "client/empty.txt": b"",
    }
    for rel, data in files.items():
        p = base / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        os.utime(p, (1767225600, 1767225600))
    (client / "emptydir").mkdir()
    return files


def bcj_tree(base: Path):
    (base / "client").mkdir()
    code = bytearray()
    for i in range(2000):
        code += b"\xe8" + (i * 7).to_bytes(4, "little") + b"\x90\x90\x55\x89\xe5"
    (base / "client" / "prog.exe").write_bytes(bytes(code))


def run(archive: Path, base: Path, flags: list):
    if archive.exists():
        archive.unlink()
    cmd = [SEVENZIP, "a", "-t7z", *flags, *COMMON, str(archive), "client"]
    subprocess.run(cmd, cwd=base, check=True, stdout=subprocess.DEVNULL)


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "tree"
        base.mkdir()
        files = build_tree(base)
        run(OUT / "good.7z", base, ["-m0=lzma2", "-mx=7", "-mf=off", "-mhc=off", "-ms=on", "-mmt=on"])
        run(OUT / "copy.7z", base, ["-m0=Copy", "-mhc=off", "-mf=off", "-ms=on"])
        run(OUT / "encoded_header.7z", base, ["-m0=lzma2", "-mx=7", "-mf=off", "-mhc=on", "-ms=on"])
        base2 = Path(tmp) / "bcj"
        base2.mkdir()
        bcj_tree(base2)
        run(OUT / "bcj.7z", base2, ["-m0=BCJ", "-m1=lzma2", "-mhc=off", "-mf=on"])
    manifest = {
        rel: {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
        for rel, data in sorted(files.items())
    }
    (OUT / "files.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
