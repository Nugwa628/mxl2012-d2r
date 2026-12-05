"""Pick a permutation of a D2R `SHAD` shader container and dump its disassembly (d3d asm) and GLSL (docs/hdfx-shaders.md).

MXL-side analysis tool, never shipped: it runs vkd3d-compiler (vkd3d-shader, LGPL) and spirv-cross (Apache-2.0), built
project-locally under /d2work/build/hdfx-shaders/local (override with HDFX_SHADER_TOOLS=<prefix>).

  python hdfx_shaders.py info  ps_popcorn_uber_mesh_p                       keywords, permutation count
  python hdfx_shaders.py dump  ps_popcorn_uber_mesh_p -k POPCORN_BLEND=1 -k FRESNEL=1 [-o DIR] [--glsl]
  python hdfx_shaders.py dump  ps_popcorn_uber_mesh_p --index 0
  python hdfx_shaders.py dump  uber_mesh --renderer <file.particles>:<n>    PS+VS permutations of that renderer
  python hdfx_shaders.py survey [--root d2r_data] [--json out.json]        renderer keyword sets used, and how often
"""
from __future__ import annotations

import argparse
import collections
import json
import os
import struct
import subprocess
import sys
from pathlib import Path

from hdkit.fx.shad import Shad, containers, material_family, material_keywords
import hd_particles

SHADERS = Path(os.environ.get("HDFX_SHADERS", "/d2work/research/hdfx/shaders/data_data/hd/shaders"))
TOOLS = Path(os.environ.get("HDFX_SHADER_TOOLS", "/d2work/build/hdfx-shaders/local"))
OUT = Path(os.environ.get("HDFX_SHADER_OUT", "/d2work/mxl2012-runs/hdfx/shaders"))
D2R = Path("/storage/migrated/mxl2012-runs/hdtools/effects/scratch/d2r/data")

# Material -> container pair (pixel, vertex). Ribbons use the billboard containers (no ribbon container exists).
MATERIALS = {
    "Diablo_Uber_Mesh": ("ps_popcorn_uber_mesh_p", "vs_popcorn_uber_mesh_v"),
    "Diablo_Uber": ("ps_popcorn_uber_billboard_p", "vs_popcorn_uber_billboard_v"),
    "Diablo_Uber_Ribbon": ("ps_popcorn_uber_billboard_p", "vs_popcorn_uber_billboard_v"),
}


def prop_getter(pf, props):
    """hd_particles props -> shad.uber_keywords getter (bool switches, ints/floats, texture paths)."""
    def get(name):
        p = props.get(name)
        if p is None:
            return None
        if p.type is None:
            return bool(p.value and p.value[:4] == b"\xff\xff\xff\xff")
        if p.type in (12, 14):
            return pf.strings[p.string] if p.string is not None else None
        if not p.value:
            return 0
        if p.type == 7:
            return struct.unpack_from("<f", p.value)[0]
        return struct.unpack_from("<i", p.value)[0]
    return get


def renderer_keywords(pf, r) -> dict[str, str]:
    return material_keywords(prop_getter(pf, r.props), r.kind, r.material)


def renderer_containers(r):
    """(PS, VS) container names of a renderer by D2R's material class (shad.material_family), or None."""
    fam = material_family(r.material, "decal" if r.kind == "light" and "decal" in r.material.lower() else r.kind)
    return containers(fam, r.kind) if fam else None


def container(name: str) -> Shad:
    p = Path(name)
    if not p.exists():
        p = SHADERS / (name if name.endswith(".bin") else name + ".bin")
    return Shad.read(p)


def run(cmd: list, **kw):
    env = dict(os.environ, LD_LIBRARY_PATH=str(TOOLS / "lib"))
    return subprocess.run([str(c) for c in cmd], env=env, check=True, capture_output=True, **kw)


def dump(name: str, index: int, out: Path, glsl: bool) -> list[Path]:
    s = container(name)
    p = s.permutation(index)
    out.mkdir(parents=True, exist_ok=True)
    stem = f"{Path(name).stem}.{index}"
    dx = out / f"{stem}.dxbc"
    dx.write_bytes(p.dxbc)
    asm = run([TOOLS / "bin/vkd3d-compiler", "-x", "dxbc-tpf", "-b", "d3d-asm", dx]).stdout.decode()
    head = [f"// {Path(name).stem} permutation {index}: " + " ".join(f"{k}={v}" for k, v in p.keywords.items()),
            f"// textures t{p.textures} samplers s{p.samplers} cbuffers cb{p.cbuffers}",
            "// in:  " + ", ".join(f"v{g['register']}.{g['mask']} {g['semantic']}{g['index']}" for g in p.signature()),
            "// out: " + ", ".join(f"o{g['register']}.{g['mask']} {g['semantic']}{g['index']}"
                                   for g in p.signature("OSGN"))]
    files = [out / f"{stem}.asm"]
    files[0].write_text("\n".join(head) + "\n" + asm)
    if glsl:
        spv = out / f"{stem}.spv"
        run([TOOLS / "bin/vkd3d-compiler", "-x", "dxbc-tpf", "-b", "spirv-binary", "-o", spv, dx])
        g = run([TOOLS / "bin/spirv-cross", "--version", "450", "--no-es", spv]).stdout.decode()
        files.append(out / f"{stem}.glsl")
        files[-1].write_text("\n".join(head) + "\n" + g)
    return files


def renderer_of(spec: str):
    path, _, n = spec.rpartition(":")
    pf = hd_particles.ParticleFile(Path(path).read_bytes())
    return pf, pf.renderers()[int(n)]


def survey(root: Path) -> dict:
    """Per material and container: permutation index -> {count, keywords (the switches that are on)}; every material
    D2R draws with a PopcornFX shader (Uber, Smoke, Liquid, default mesh, default billboard, stencil)."""
    shad: dict = {}
    use: dict = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))
    for f in sorted(root.rglob("*.particles")):
        b = f.read_bytes()
        if len(b) < 28:
            continue
        pf = hd_particles.ParticleFile(b)
        for r in pf.renderers():
            mat = Path(r.material).stem
            pair = renderer_containers(r)
            if pair is None or not r.enabled:
                continue
            kw = renderer_keywords(pf, r)
            for n in pair:
                if n not in shad:
                    shad[n] = container(n)
                use[mat][n][shad[n].index(kw)] += 1
    out = {}
    for mat, per in use.items():
        out[mat] = {}
        for n, c in per.items():
            out[mat][n] = [{"index": i, "count": k, "keywords": " ".join(
                f"{a}={v}" for a, v in shad[n].keywords(i).items() if v != "0")} for i, k in c.most_common()]
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("info")
    a.add_argument("container")
    a = sub.add_parser("dump")
    a.add_argument("container", help="container name/path, or a material key (uber_mesh, uber_billboard) with --renderer")
    a.add_argument("-k", "--kw", action="append", default=[], help="KEYWORD=value")
    a.add_argument("--index", type=int)
    a.add_argument("--renderer", help="<file.particles>:<renderer number>: its keywords")
    a.add_argument("-o", "--out", type=Path, default=OUT)
    a.add_argument("--glsl", action="store_true")
    a = sub.add_parser("survey")
    a.add_argument("--root", type=Path, default=D2R)
    a.add_argument("--json", type=Path)
    a.add_argument("--top", type=int, default=15)
    args = ap.parse_args(argv)
    if args.cmd == "info":
        s = container(args.container)
        print(f"{args.container}: {s.count} permutations")
        for sym in s.symbols:
            print(f"  {sym.name:24s} {' '.join(sym.values)}")
        return 0
    if args.cmd == "survey":
        res = survey(args.root)
        for m, per in res.items():
            for n, rows in per.items():
                print(f"{m} / {n}: {sum(x['count'] for x in rows)} renderers, {len(rows)} permutations")
                for x in rows[:args.top]:
                    print(f"  {x['count']:5d}  #{x['index']:<5d} {x['keywords'] or '(none)'}")
        if args.json:
            args.json.write_text(json.dumps(res, indent=1))
        return 0
    kw = dict(x.split("=", 1) for x in args.kw)
    names = [args.container]
    if args.renderer:
        pf, r = renderer_of(args.renderer)
        kw = {**renderer_keywords(pf, r), **kw}
        names = list(renderer_containers(r) or MATERIALS[Path(r.material).stem])
        print(f"renderer {args.renderer}: {r.kind} {r.material}: " + " ".join(f"{k}={v}" for k, v in kw.items()))
    for name in names:
        s = container(name)
        idx = args.index if args.index is not None else s.index(kw)
        for f in dump(name, idx, args.out, args.glsl):
            print(f)
    return 0


if __name__ == "__main__":
    sys.exit(main())
