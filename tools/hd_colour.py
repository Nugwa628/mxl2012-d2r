"""Recolour a D2R HD particle effect where its colour is computed: a hue shift that keeps each colour's brightness.

D2R's lightning (Lightning Fury, Lightning Strike, Lightning Javelin ...) draws `White.texture` ribbons and billboards; the
colour is not in a texture but in the layers' compiled scripts (docs/hd-effects-authoring.md section 7): e.g. Lightning
Fury's spark stores `vct D, 0.81, 0.85, 1.0, alpha` and its ribbons `mul C, curve, (0.708, 0.776, 1.0, 1.0)`, and its light
takes a constant colour from the layer's constant table. Recolouring its gradients changes nothing on screen (lane
hdfx-easy, five game runs). This module edits those colours instead:

  - every script store of a float3 / float4 stream that feeds a renderer's colour input (`Color.Color`, `Light.Color`,
    ...: the renderer's input names the layer field, whose name is the scripts' external) is walked back through the
    instructions it is computed from (a backward slice over registers). The colour constants found there are shifted:
    the three constant channels a `vct` builds the colour from (Lightning Javelin: `vct R, 0.66, 0.73, 1.0, alpha`),
    and float3 / float4 constants with differing channels in `mul` / `madd` / `add` / `sub` / `sel` (Lightning Fury's
    ribbons: `mul R, curve, (0.708, 0.776, 1.0, 1.0)`). A float3 / float4 stream the colour loads (`ld`) is followed into
    the layer's scripts that store it (Fury's spawn-time colour `vct 8, 0.77, 0.82, 1.0, ...`);
  - a shifted value is written as a NEW constant and only that operand is repointed: D2R's constant (often shared with
    other code: 1.0, 0.0) stays. No instruction or register is added, so the scripts keep D2R's register counts;
  - every colour constant of those layers' constant tables (`graph.color_constants`: Lightning Fury's light) gets the
    same shift, in the table and in the scripts that carry the same 32 bytes.

First try (kept here as a warning): inserting `mfn2.dot` / `dup` / `madd` (and `mfn2.max`) before each store turned the
colour in game but crashed the client on the edited Lightning Javelin (an access violation in the engine, lane
hd-lightning run checks-20261201-212005-s7); rewriting constants changes nothing but values.

The shift: U = (to / luma(to) - from / luma(from)) * strength. A colour x becomes x + luma(x) * U: its luma is unchanged
(luma(U) = 0), a colour of the `from` hue becomes the `to` hue at its own brightness, a grey or white one moves toward
`to` by the same amount. `from` defaults to white (D2R's lightning is near white), `to` is the target hue (only its hue
and saturation count). A channel that would go negative is clamped to 0. A colour computed as one grey level and
broadcast (`dup`, `swz`) has no colour constant: it is left (Lightning Fury's spawn-time grey, overwritten by its
evolve script) and counted as `bare`; tools/hd_cbvm.py `tint` is the edit for those.

Recipe (data/hd-effects-authored.json, a layer's `edit`): {"colour": {"to": [r, g, b], "from": [r, g, b], "strength": 1,
"gain": 1}}; `gain` (optional) also scales the brightness (all four channels but alpha). tools/hd_authored.py applies
it after the other edits. CLI: `python tools/hd_colour.py <in.particles> <out.particles> R G B [--from R G B]`.
"""
from __future__ import annotations

import argparse
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hd_cbvm as cb  # noqa: E402
import hd_particles as hp  # noqa: E402
from hdkit.fx import graph  # noqa: E402

LUMA = (0.299, 0.587, 0.114)
ST = 0x6A
KEYS = {"to", "from", "strength", "gain", "keep"}   # the `colour` recipe


def luma(rgb) -> float:
    return sum(a * b for a, b in zip(LUMA, rgb[:3]))


class Scale(tuple):
    """A `keep: value` shift: each channel multiplied by these factors (see `shift_vector`)."""


def shift_vector(to, frm=(1.0, 1.0, 1.0), strength: float = 1.0, keep: str = "luma") -> tuple[float, float, float]:
    """The shift (see the module text). keep "luma": U of x -> x + luma(x) U. keep "value": a `Scale`, x -> x * M with
    M = (to / max(to)) / (from / max(from)), blended toward 1 by `strength`: a colour of the `from` hue keeps its
    strongest channel (HSV value) and takes the `to` hue (D2R's near-white lightning: red and green go down, blue
    stays, so the over-bright additive core no longer clips to white)."""
    if keep == "value":
        mt, mf = max(to[:3]), max(frm[:3])
        if mt <= 0 or min(frm[:3]) <= 0:
            raise ValueError(f"colour shift: `to` {list(to)} needs a channel above 0, `from` {list(frm)} all three")
        return Scale(1.0 + strength * ((t / mt) / (f / mf) - 1.0) for t, f in zip(to[:3], frm[:3]))
    if keep != "luma":
        raise ValueError(f"colour shift: keep is luma or value, not {keep!r}")
    lt, lf = luma(to), luma(frm)
    if lt <= 0 or lf <= 0:
        raise ValueError(f"colour shift: `to` {list(to)} and `from` {list(frm)} need a brightness above 0")
    return tuple(strength * (t / lt - f / lf) for t, f in zip(to[:3], frm[:3]))


def shift_rgb(rgb, u, gain: float = 1.0) -> list[float]:
    """A colour (3 or 4 values; alpha kept) under the shift `u` (`shift_vector`), then `gain`. Negative channels clamp to 0."""
    if isinstance(u, Scale):
        out = [max(0.0, c * k * gain) for c, k in zip(rgb[:3], u)]
    else:
        y = luma(rgb)
        out = [max(0.0, (c + y * k) * gain) for c, k in zip(rgb[:3], u)]
    return out + list(rgb[3:])


def colour_fields(data: bytes, lights: bool = True) -> dict[int, set[str]]:
    """{layer object (1-based): field names that feed a colour input of its renderers} over every platform graph."""
    pf = graph.PFile.read(bytes(data))
    out: dict[int, set[str]] = {}
    for plat, _g in graph.platforms(pf):
        eff = graph.load(b"", pf=pf, platform=plat)
        for lay in eff.layers:
            for r in lay.renderers:
                for name, fname in (r.inputs or {}).items():
                    if name.rsplit(".", 1)[-1] == "Color" and fname and (lights or r.kind != "light"):
                        out.setdefault(lay.obj, set()).add(fname)
    return out


def layer_scripts(data: bytes) -> dict[int, list[int]]:
    """{layer object: its script objects} (1-based) over every platform graph."""
    pf = graph.PFile.read(bytes(data))
    out: dict[int, list[int]] = {}
    for plat, _g in graph.platforms(pf):
        for lay in graph.load(b"", pf=pf, platform=plat).layers:
            out.setdefault(lay.obj, [])
            out[lay.obj] += [s for s in lay.scripts if s not in out[lay.obj]]
    return out


def _key(r: int) -> tuple[int, int]:
    return (r >> 21) & 3, r & 0x1FFFFF


def _is_const(r: int) -> bool:
    return r != cb.NONE and (r >> 21) & 3 == 0 and not (r >> 23) & 1    # class c, no `!` (broadcast) flag


def _width(r: int) -> int:
    t = (r >> 24) & 0x3F
    return cb.COMPONENTS[t] if t < len(cb.COMPONENTS) else 0


def _cvals(s: cb.Script, r: int) -> list[float]:
    return list(struct.unpack("<8f", s.consts[r & 0x1FFFFF]))[:_width(r)]


def _repoint(s: cb.Script, i: cb.Ins, pos: int, vals) -> None:
    """Operand `pos` of `i` reads a new constant holding `vals` (the old one may be shared: it is left)."""
    r = i.regs[pos]
    k = s.add_const(list(vals))
    i.regs[pos] = (r & ~0x1FFFFF) | k


def _colourish(v) -> bool:
    return len(v) >= 3 and all(0.0 <= x <= 64.0 for x in v[:3]) and max(v[:3]) - min(v[:3]) > 1e-6


def _slice(code: list, end: int) -> tuple[list[int], set[int]]:
    """The instructions (indexes) the value stored at code[end] is computed from, within the script, and the
    externals it loads (`ld`): a backward walk over the registers it needs."""
    need, out, loads = {_key(code[end].regs[0])}, [], set()
    for j in range(end - 1, -1, -1):
        i = code[j]
        if i.op in (ST, 0x6B, 0x7C, 0x7D) or not i.regs or _key(i.regs[0]) not in need:
            continue
        need.discard(_key(i.regs[0]))
        out.append(j)
        if i.op == 0x69:
            if _width(i.regs[0]) >= 3:
                loads.add(i.imm[0])
            continue
        srcs = i.regs[1:] + [r for _k, r in getattr(i, "args", None) or []]
        need |= {_key(r) for r in srcs if r != cb.NONE and (r >> 21) & 3 != 0}
        if not need:
            break
    return out, loads


def _shift_slice(s: cb.Script, idx: list[int], u, gain: float, done: set) -> int:
    """Shift the colour constants of the sliced instructions: the RGB constants a `vct` builds a colour from, and
    colour-like float3 / float4 constants of arithmetic (`mul`, `madd`, `add`, `sub`, `sel`). Returns how many."""
    n = 0
    for j in idx:
        i = s.code[j]
        if i.op == 0x6D and _width(i.regs[0]) >= 3:                       # vct dst, a, b, c[, d]
            ops = i.regs[1:]
            if len(ops) >= 3 and all(_is_const(r) and _width(r) == 1 for r in ops[:3]) and (j, 1) not in done:
                rgb = [_cvals(s, r)[0] for r in ops[:3]]
                new = shift_rgb(rgb, u, gain)
                for p in range(3):
                    _repoint(s, i, p + 1, [new[p]])
                    done.add((j, p + 1))
                n += 1
            elif _is_const(ops[0]) and _width(ops[0]) >= 3 and (j, 1) not in done:
                v = _cvals(s, ops[0])
                _repoint(s, i, 1, shift_rgb(v, u, gain))
                done.add((j, 1))
                n += 1
        elif i.op in (0x71, 0x72, 0x73, 0x75, 0x7A):
            for p in range(1, len(i.regs)):
                r = i.regs[p]
                if (j, p) in done or not _is_const(r) or _width(r) < 3 or not _colourish(_cvals(s, r)):
                    continue
                _repoint(s, i, p, shift_rgb(_cvals(s, r), u, gain))
                done.add((j, p))
                n += 1
    return n


def _shift_layer(ss: list[cb.Script], names: set[str], u, gain: float, done: dict | None = None) -> tuple[int, int, int]:
    """Every store of a colour stream in a layer's scripts, its colour constants shifted; streams the colour is
    computed from (a float3 / float4 `ld`, e.g. Lightning Fury's spawn-time colour `7`) are followed into the scripts
    that store them. `done` ({script object: shifted operands}) is shared between layers, so an operand is shifted once.
    Returns (stores, constants shifted, stores without a colour constant)."""
    names, seen = set(names), set()
    done = {} if done is None else done
    stores = consts = bare = 0
    while names - seen:
        todo = names - seen
        seen |= todo
        for s in ss:
            exts = {k for k, nm in enumerate(s.ext_names) if nm in todo}
            for e, i in enumerate(s.code):
                if i.op != ST or i.imm[0] not in exts or _width(i.regs[0]) < 3:
                    continue
                idx, loads = _slice(s.code, e)
                k = _shift_slice(s, idx, u, gain, done.setdefault(s.obj, set()))
                stores += 1
                consts += k
                bare += not k
                names |= {s.ext_names[x] for x in loads if s.ext_names[x]}
    return stores, consts, bare


def _table_colours(data: bytes, layers: set[int], u, gain: float) -> tuple[bytes, int]:
    """Colour constants of the layers' constant tables (graph.color_constants: the light's colour) shifted; the same
    32 bytes in the layer's scripts change with them."""
    pf = graph.PFile.read(bytes(data))
    scripts = layer_scripts(data)
    n = 0
    for lo in sorted(layers):
        for c in graph.color_constants(pf, lo):
            o = pf.obj(lo)
            ent = o.elems(0)
            i, w = c["index"], c["width"]
            old = ent[i] + ent[i + 1]
            v = shift_rgb(c["value"], u, gain)
            new = struct.pack("<8f", *[float(v[k % w]) for k in range(8)])
            if new == old:
                continue
            for s in scripts.get(lo, []):
                so = pf.obj(s)
                b = so.get(2)
                if old in b:
                    so.set(2, b.replace(old, new), 4)
            graph._replace_table(o, old, new)
            n += 1
    return pf.data(), n


def recolour(data: bytes, to, frm=(1.0, 1.0, 1.0), strength: float = 1.0, gain: float = 1.0,
             keep: str = "luma") -> tuple[bytes, dict]:
    """The effect with every computed and constant colour shifted toward `to` (see the module text).
    Returns (new file, {"stores", "constants", "tables", "bare", "scripts": counts}); ValueError when nothing is shifted."""
    u = shift_vector(to, frm, strength, keep)
    fields = colour_fields(data)
    if not fields:
        raise ValueError("the effect has no renderer with a colour input")
    data, tables = _table_colours(data, set(fields), u, gain)
    pf = hp.ParticleFile(data)
    ss = {s.obj + 1: s for s in cb.scripts(pf)}
    stores = consts = bare = 0
    done: dict = {}
    for lo, objs in layer_scripts(data).items():
        if lo not in fields:
            continue
        st, k, b = _shift_layer([ss[o] for o in objs if o in ss], fields[lo], u, gain, done)
        stores, consts, bare = stores + st, consts + k, bare + b
    grown = _grown(data, ss)
    changed = [s for s in ss.values() if s.obj in grown]
    if not consts and not tables:
        raise ValueError("no colour constant found in the colour stores' code and none in the layers' tables")
    if changed:
        data = cb.write_scripts(pf, changed)
    return data, {"stores": stores, "constants": consts, "tables": tables, "bare": bare, "scripts": len(changed)}


def _grown(data: bytes, ss: dict) -> set[int]:
    """Objects of the scripts that got new constants (a shifted colour is always a new constant)."""
    old = {s.obj: len(s.consts) for s in cb.scripts(hp.ParticleFile(data))}
    return {s.obj for s in ss.values() if len(s.consts) != old.get(s.obj)}


def from_recipe(data: bytes, rec: dict) -> tuple[bytes, dict]:
    """`recolour` from an authored layer's `colour` recipe {"to", "from", "strength", "gain"}."""
    unknown = set(rec) - KEYS
    if unknown or "to" not in rec:
        raise ValueError(f"colour recipe takes {', '.join(sorted(KEYS))} (got {sorted(rec)})")
    return recolour(data, rec["to"], rec.get("from", (1.0, 1.0, 1.0)), float(rec.get("strength", 1.0)),
                    float(rec.get("gain", 1.0)), rec.get("keep", "luma"))


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("file")
    ap.add_argument("out")
    ap.add_argument("to", type=float, nargs=3)
    ap.add_argument("--from", dest="frm", type=float, nargs=3, default=(1.0, 1.0, 1.0))
    ap.add_argument("--strength", type=float, default=1.0)
    ap.add_argument("--gain", type=float, default=1.0)
    ap.add_argument("--keep", choices=("luma", "value"), default="luma")
    a = ap.parse_args(argv)
    new, n = recolour(Path(a.file).read_bytes(), a.to, a.frm, a.strength, a.gain, a.keep)
    Path(a.out).write_bytes(new)
    print(f"{n['stores']} colour stores, {n['constants']} script colour constants in {n['scripts']} scripts, "
          f"{n['tables']} table colours, {n['bare']} stores without a constant of their own -> {a.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
