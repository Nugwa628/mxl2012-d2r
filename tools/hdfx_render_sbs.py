"""Side by side: a calib bench run's in-game frames | the viewer's render of the same effect at the same camera and time.

  python tools/hdfx_render_sbs.py <bench folder> --out <folder> [--game-view game_view.json] [--every 10] [-- fx options]
  python tools/hdfx_render_sbs.py <bench folder> --out <folder> --no-render --metrics-only <viewer folder>

MXL-side runner (lanes render, polish): reads <bench>/bench.json (shots, clock [[t, game frame]], frames_at_spawn, twin),
crops every shot that advanced (shots flagged `dup`, frozen game frames, are left out) and the render to the same rectangle (feet pixel of the unit: the capture's own, from --game-view, else
--feet; --crop x0,y0,x1,y1), renders the effect with `python -m hdkit.view fx` over the twin (the shot without the unit)
at effect age = (game frame at the shot - frames_at_spawn) / 25, and writes sidebyside.jpg (rows: t | game | viewer), a
GIF of the pairs (under 5 MB) and metrics.json.

The game's own numbers, not fits (lane polish): --game-view (hdkit.fx.calib.gamecam, from the RenderDoc capture) gives the
camera (elevation, azimuth, px/unit), the unit's yaw and scale (Mephisto: 1.0, no lift) and the feet pixel. The unit's
idle clip runs at the game's pace: its loop period is measured from the shots themselves (clip_period: the lag at which
the frames of the --pose-box region repeat), and the fx CLI gets --unit-period (clip time = age x duration / period).

Metrics (hdkit.fx.calib.compare on the --smoke-box region, per shot): the game's footprint is |shot - twin|, the viewer's
|render - twin| (both hold the unit and its smoke there), IoU at the feet, best IoU within 6 px, mean added light.
"""
import argparse
import json
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent


def live_shots(bench) -> tuple:
    """(shots that advanced, number left out): shots flagged `dup` in bench.json repeat an earlier frame (the game froze,
    e.g. while RenderDoc wrote a capture), so they have no effect age of their own and are not compared."""
    shots = bench["shots"]
    keep = [s for s in shots if not s.get("dup")]
    return keep, len(shots) - len(keep)


def ages(bench):
    clk = np.array(bench["clock"], float)
    f0 = float(bench["frames_at_spawn"])
    return [float((np.interp(s["t"], clk[:, 0], clk[:, 1]) - f0) / 25.0) for s in bench["shots"]]


def clip_period(X, t, search=(1.0, 4.0), step: float = 0.005) -> float:
    """The lag (in t's units) at which the rows of X (one flattened image region per time t, ascending) best repeat:
    mean |X(t) - X(t + lag)| with X(t + lag) interpolated linearly between the frames, minimised over the search range.
    Lags within the search's first tenth are skipped when the curve is still falling there (no self-match at 0)."""
    X = np.asarray(X, np.float32)
    t = np.asarray(t, float)
    best = (np.inf, None)
    for lag in np.arange(search[0], search[1] + 1e-9, step):
        j = np.searchsorted(t, t + lag)
        ok = (j > 0) & (j < len(t))
        if ok.sum() < 3:
            continue
        i = np.nonzero(ok)[0]
        jj = j[ok]
        w = ((t[i] + lag - t[jj - 1]) / (t[jj] - t[jj - 1]))[:, None]
        y = X[jj - 1] * (1 - w) + X[jj] * w
        e = float(np.mean(np.abs(X[i] - y)))
        if e < best[0]:
            best = (e, float(lag))
    return round(best[1], 4) if best[1] is not None else None


def pose_period(bench, bdir, box, search=(1.0, 4.0)) -> float:
    X = []
    for s in bench["shots"]:
        im = np.asarray(Image.open(bdir / s["file"]).convert("L").crop(box), np.float32)[::2, ::2]
        X.append(im.ravel())
    return clip_period(np.array(X), ages(bench), search)


def frame_metrics(render, shot, twin_full, feet, crop, box) -> dict:
    """hdkit.fx.calib.compare on `box` (crop coordinates) of one pair; the render's footprint against the twin."""
    from hdkit.fx.calib import compare as cc
    x0, y0, _x1, _y1 = crop
    bx0, by0, bx1, by1 = box
    r = np.asarray(render)[by0:by1, bx0:bx1, :3]
    base = np.asarray(twin_full)[y0 + by0:y0 + by1, x0 + bx0:x0 + bx1, :3]
    rf = (feet[0] - x0 - bx0, feet[1] - y0 - by0)
    res, _imgs = cc.compare(r, shot, twin_full, feet, rf, base=base, reach=6)
    return res


def summarise(rows) -> dict:
    keys = ("iou_at_feet", "iou_best")
    out = {k: round(float(np.mean([r[k] for r in rows])), 4) for k in keys}
    for k in ("added_game", "added_render"):
        v = [r[k] for r in rows if r.get(k)]
        out[k] = np.round(np.mean(v, 0), 2).tolist() if v else None
    out["px_game"] = int(np.mean([r["game_px"] for r in rows]))
    out["px_render"] = int(np.mean([r["render_px"] for r in rows]))
    out["frames"] = len(rows)
    return out


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("bench")
    ap.add_argument("--out", required=True)
    ap.add_argument("--effect", default="data/hd/vfx/particles/character/enemy/mephisto/vfx_mephisto_ambient.particles")
    ap.add_argument("--unit", default="hd/character/enemy/mephisto.json")
    ap.add_argument("--overlay", default="hd/overlays/monster/mephisto.json")
    ap.add_argument("--game-view", default=None, help="gamecam JSON: camera, unit yaw/scale, feet pixel of the capture")
    ap.add_argument("--feet", default="1064,425", help="used without --game-view")
    ap.add_argument("--crop", default="834,125,1294,525")
    ap.add_argument("--pose-box", default="900,140,1250,330", help="shot region (above the smoke) for the clip period")
    ap.add_argument("--unit-period", default="auto", help="seconds per loop of the unit's clip in game: auto | number | none")
    ap.add_argument("--smoke-box", default="90,170,370,400", help="metrics region, crop coordinates")
    ap.add_argument("--ground", default="depth")
    ap.add_argument("--every", type=int, default=10, help="sheet rows: every Nth shot")
    ap.add_argument("--copies", type=int, default=None)
    ap.add_argument("--facing", type=int, default=0)
    ap.add_argument("--root", action="append", default=[])
    ap.add_argument("--no-render", action="store_true", help="reuse the renders in --out")
    ap.add_argument("--metrics-only", default=None, help="a viewer folder (metrics.json + PNGs) to measure, no sheet")
    a, extra = ap.parse_known_args(argv)
    bdir, out = Path(a.bench), Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    bench = json.loads((bdir / "bench.json").read_text())
    bench["shots"], n_dup = live_shots(bench)
    if n_dup:
        print("left out %d dup shots (frozen game frames); %d shots, t %.2f..%.2f s"
              % (n_dup, len(bench["shots"]), bench["shots"][0]["t"], bench["shots"][-1]["t"]))
    x0, y0, x1, y1 = (int(v) for v in a.crop.split(","))
    crop = (x0, y0, x1, y1)
    gv = json.loads(Path(a.game_view).read_text()) if a.game_view else None
    fx, fy = (gv["feet"] if gv and gv.get("feet") else [float(v) for v in a.feet.split(",")])
    W, H = x1 - x0, y1 - y0
    twin_full = np.asarray(Image.open(bdir / bench["twin"]).convert("RGB"))
    Image.fromarray(twin_full).crop(crop).save(out / "twin_crop.png")
    ts = ages(bench)
    period = None
    if a.unit_period == "auto":
        period = pose_period(bench, bdir, tuple(int(v) for v in a.pose_box.split(",")))
    elif a.unit_period not in ("none", ""):
        period = float(a.unit_period)
    rdir = Path(a.metrics_only) if a.metrics_only else out / "viewer"
    if not a.no_render and not a.metrics_only:
        cmd = [sys.executable, "-m", "hdkit.view", "fx", a.effect, "--unit", a.unit, "--overlay", a.overlay, "--clip", "neutral",
               "--size", "%dx%d" % (W, H), "--origin", "%g,%g" % (fx - x0, fy - y0), "--ss", "2",
               "--rig", "game", "--ground", a.ground, "--bg", "tile:%s" % (out / "twin_crop.png"),
               "--hide", "part:entity_death", "--hide", "part:entity_armfx", "--out", str(rdir),
               "--times", ",".join("%.3f" % t for t in ts)] + (["--copies", str(a.copies)] if a.copies else [])
        cmd += ["--game-view", a.game_view] if a.game_view else ["--scale", "1", "--facing", str(a.facing)]
        if period:
            cmd += ["--unit-period", "%g" % period]
        for r in a.root or []:
            cmd += ["--root", r]
        cmd += [x for x in extra if x != "--"]
        subprocess.run(cmd, cwd=HERE, check=True)
    meta = json.loads((rdir / "metrics.json").read_text())
    if len(meta["frames"]) != len(bench["shots"]):
        raise SystemExit("viewer folder %s holds %d frames for %d live shots: render again" % (rdir, len(meta["frames"]),
                                                                                             len(bench["shots"])))
    box = tuple(int(v) for v in a.smoke_box.split(","))
    pairs, rows = [], []
    for s, fr in zip(bench["shots"], meta["frames"]):
        shot = np.asarray(Image.open(bdir / s["file"]).convert("RGB"))
        v = Image.open(fr["png"]).convert("RGB")
        m = frame_metrics(np.asarray(v), shot, twin_full, (fx, fy), crop, box)
        m["t"] = fr["t"]
        rows.append(m)
        g = Image.fromarray(shot).crop(crop)
        p = Image.new("RGB", (2 * W + 6, H), (20, 20, 20))
        p.paste(g, (0, 0))
        p.paste(v, (W + 6, 0))
        d = ImageDraw.Draw(p)
        d.text((6, 6), "game t=%.2fs" % s["t"], fill=(255, 255, 0))
        d.text((W + 12, 6), "viewer age=%.2fs  IoU %.2f" % (fr["t"], m["iou_best"]), fill=(255, 255, 0))
        pairs.append(p)
    summary = {"summary": summarise(rows), "dup_left_out": n_dup, "unit_period": period, "game_view": a.game_view, "smoke_box": box,
               "viewer": str(rdir), "unit_place": meta.get("unit_place"), "per_frame": rows}
    (out / "metrics.json").write_text(json.dumps(summary, indent=1))
    print(json.dumps(summary["summary"]), "period", period)
    if a.metrics_only:
        return
    rows_img = pairs[::max(1, a.every)]
    cols = 2
    nr = -(-len(rows_img) // cols)
    sheet = Image.new("RGB", (cols * (2 * W + 6) + (cols - 1) * 10, nr * (H + 6)), (0, 0, 0))
    for i, p in enumerate(rows_img):
        sheet.paste(p, ((i % cols) * (2 * W + 16), (i // cols) * (H + 6)))
    sheet.save(out / "sidebyside.jpg", quality=82)
    small = [p.resize((p.width // 2, p.height // 2)) for p in pairs[::2]]
    gif = out / "sidebyside.gif"
    small[0].save(gif, save_all=True, append_images=small[1:], duration=200, loop=0)
    if gif.stat().st_size > 5 << 20:
        small = [p.resize((p.width // 3, p.height // 3)) for p in pairs[::3]]
        small[0].save(gif, save_all=True, append_images=small[1:], duration=300, loop=0)
    print(out / "sidebyside.jpg", gif)


if __name__ == "__main__":
    main()
