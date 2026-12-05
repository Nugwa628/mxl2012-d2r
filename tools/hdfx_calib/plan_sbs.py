"""Side by side for a PLAN-mode bench run (missiles fired by a still character, `python -m hdfx_calib run --plan`): one
plan item's game shots against the viewer's render of the same effect at the same camera and effect age.

  cd tools && python hdfx_calib/plan_sbs.py <bench folder> <item name> <effect .particles> --out <folder>
        [--missile <missiles.txt name> --tables <excel folder>] [--every 2] [--no-render] [--root ...] [-- fx CLI options]

The camera is fixed (the character never moves), so the twin (`twin_0_0.png`, the view before the item) is the background
of every shot. The effect's age at a shot is (harness frame at the shot - harness frame at the fire command) / 25,
interpolated from the item's `track` clock. The viewer renders the effect full-window at the same ages over the twin
(`--bg tile:twin`, world origin = the character's feet pixel `camera.unit_pixel(0, 0)`), as a missile flying towards the
item's (dx, dy) when --missile is given (hdkit.fx.context driver), else standing at the character.

Per shot: game footprint = |shot - twin| > thresh, viewer footprint = |render - twin| > thresh; IoU, footprint size, the
added light (sum and mean RGB), its weighted centroid; plus the server's missile positions (`track`, sub-tiles) at the
shot, and `caster_light` (mean added luma on the ground round the caster's feet, the effect's sprites left out). Outputs: sidebyside.jpg (rows: game | viewer, cropped to the union of both footprints), sidebyside.gif,
metrics.json (per shot and a summary: centroid speed and heading in px/s for game and viewer, server speed in sub-tiles/s).
"""
import argparse
import json
import math
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))

from hdkit.view import camera  # noqa: E402

FPS = 25.0


def item_of(bench, name):
    for k, it in enumerate(bench.get("items", [])):
        if it["name"] == name:
            return k, it
    raise SystemExit("no plan item %r (items: %s)" % (name, [i["name"] for i in bench.get("items", [])]))


def dead_unit_place(it, player, binding=None):
    """Where a killed unit's timeline effect (SpawnVFX of its death clip, e.g. barricadetower_death at the root, 3 units
    up) is in a PLAN run: the CLIENT's spot of the unit and its facing (the bench's `facing <id>` answer at the kill, else
    at the spawn; the server spot `unit.at` only when neither was recorded), the effect turned by the unit's yaw
    (`camera.facing_yaw(dir)`: the barricades' death models fall along their local -x, so the facing decides where the
    debris and the fallen model lie) and the binding's offset (`binding`: its 4x4 `xf`) turned with it.
    -> {"at": [dx, dy] sub-tiles from the player, "yaw": degrees or None, "offset": [dx, dy, height] or None, "from": ...}"""
    u = it.get("unit") or {}
    fc = u.get("facing_at_kill") or u.get("facing")
    if fc and fc.get("at"):
        ref = fc.get("player") or player
        at, src = [fc["at"][0] - ref[0], fc["at"][1] - ref[1]], "client spot (%s)" % (
            "at the kill" if u.get("facing_at_kill") else "at the spawn")
    elif u.get("at") and u["at"][0] is not None:
        at, src = [u["at"][0] - player[0], u["at"][1] - player[1]], "server spot (no facing recorded)"
    else:
        return None
    yaw = camera.facing_yaw(fc["dir"]) if fc and fc.get("dir", -1) >= 0 else None
    off = None
    if binding is not None:
        v = np.asarray(binding, float)[:3, 3]
        if yaw is not None:
            v = camera.rot_y(yaw) @ v
        off = [round(float(v[0]) / 2.0, 4), round(float(v[2]) / 2.0, 4), round(float(v[1]), 4)]   # world x = 2 dx, z = 2 dy
    return {"at": at, "yaw": None if yaw is None else round(yaw, 3), "offset": off, "from": src}


def death_binding(roots, unit, effect, mode="dt"):
    """The 4x4 `xf` of the timeline binding of `effect` in `unit`'s mode `mode` (hdkit.fx.context), or None."""
    from hdkit.fx import context as C
    from hdkit.view import vfs
    fs = vfs.Layered(vfs.parse_roots(roots or ["casc"]))
    want = Path(effect).name.lower()
    for b in C.effects_of_unit(fs, unit).timeline(mode):
        if b.file and Path(b.file).name.lower() == want:
            return b.xf
    return None


VEL_SUBTILES_PER_FRAME = 3.0 / 64.0      # hdkit.fx.context (measured by this lane)


def clock(bench):
    """[[t, harness frame]] of the whole run: every track sample plus each fire command's frame before it."""
    pts = [[r[0], r[1]] for it in bench.get("items", []) for r in it["track"] if r[1] is not None]
    pts += [[it["fire"]["t_ask"], it["fire"]["frames"][0]] for it in bench.get("items", []) if it["fire"]["frames"][0]]
    return np.array(sorted(pts), float)


def launch_frame(bench, it, mis_class=None, vel=None):
    """The frame the item's effect starts: for a missile seen by the server (`track`, class `mis_class`), its first
    sample moved back to the character at Vel x 3/64 sub-tiles per frame; else the fire command's frame."""
    f0 = float(it["fire"]["frames"][0])
    if mis_class is None or not vel:
        return f0, "fire command"
    px, py = bench["player"]
    for t, fr, mis in it["track"]:
        m = [r for r in mis if r[1] == mis_class]
        if m and fr is not None:
            d = math.hypot(m[0][2] - px, m[0][3] - py)
            return fr - d / (vel * VEL_SUBTILES_PER_FRAME), "server track (%d sub-tiles out at frame %d)" % (round(d), fr)
    return f0, "fire command (no server sample)"


def object_switch_time(it, clk=None):
    """Estimate the object switch in the command's wall-time window. The frame samples bracket separate
    harness commands; the post-command frame can already be later than the successful operate reply.
    Use the server's 25 Hz clock to estimate the reply frame, bounded by the observed send and reply times."""
    fire = it["fire"]
    if not fire.get("ok") or not (fire.get("cmd") or "").startswith("operate "):
        return None
    if any("result 1, object mode now " in reply for reply in fire.get("reply") or []):
        fr, ta = fire.get("frames") or [], fire.get("t_ask")
        reply = fire.get("t_ok")
        if len(fr) == 2 and None not in fr and ta is not None:
            ta = float(ta)
            t = ta + (fr[1] - fr[0]) / FPS
            if clk is not None and len(clk) > 1:
                t = min(t, float(np.interp(fr[1], clk[:, 1], clk[:, 0])))
            if reply is not None:
                t = min(t, float(reply))
            return max(ta, t)
        return fire.get("t") if reply is None else float(reply)
    return None


def ages(bench, k, it, f_launch):
    """[(shot, age seconds)] of item k's fresh shots, age = (frame at the shot - launch frame) / 25."""
    clk = clock(bench)
    out = []
    for s in bench["shots"]:
        if s.get("item") != k or s.get("dup"):
            continue
        fr = float(np.interp(s["t"], clk[:, 0], clk[:, 1]))
        out.append((s, (fr - f_launch) / FPS))
    return out


def pose_onset(bdir, bench, k, it, feet, box=(40, 120, 10), factor=3.0, floor=4.0):
    """Shot-clock time the caster's cast mode starts (lane r5-casttiming): the first of two consecutive fresh shots after
    the fire command whose mean |luma change| from the shot before, in a box over the caster's body (+-box[0] px, box[1]
    to box[2] px above the feet), exceeds max(factor x the pre-fire 95th percentile, pre-fire median + floor); the
    midpoint between it and the shot before. None when the item has no such pair."""
    shots = [s for s in bench["shots"] if s.get("item") == k and not s.get("dup")]
    fx, fy = feet
    sl = (slice(int(fy - box[1]), int(fy - box[2])), slice(int(fx - box[0]), int(fx + box[0])))
    prev, rows = None, []
    for s in shots:
        im = np.asarray(Image.open(Path(bdir) / s["file"]).convert("L"), np.float32)[sl]
        if prev is not None:
            rows.append((s["t"], float(np.abs(im - prev[1]).mean()), prev[0]))
        prev = (s["t"], im)
    ta = it["fire"]["t_ask"]
    base = [v for t, v, _p in rows if t < ta]
    if not base:
        return None
    lim = max(factor * float(np.percentile(base, 95)), float(np.median(base)) + floor)
    for a, b in zip(rows, rows[1:]):
        if a[0] >= ta and a[1] > lim and b[1] > lim:
            return round((a[0] + a[2]) / 2, 3)
    return None


def server_track(it, f0, mis_class=None):
    """[(age, [x, y] sub-tiles of the item's first missile)] from the `missiles` samples."""
    ids = it["fire"].get("ids") or []
    out = []
    for t, fr, mis in it["track"]:
        m = [r for r in mis if (r[0] in ids if ids else (mis_class is None or r[1] == mis_class))]
        if m and fr is not None:
            out.append(((fr - f0) / FPS, m[0][2:4]))
    return out


IGNORE_TOP, IGNORE_BOTTOM = 60, 210        # RenderDoc's overlay text and the HUD (900 px high window)


def load_body_mask(path, shape):
    """Read a full-frame PNG with nonzero pixels marking the body to exclude."""
    with Image.open(path) as image:
        mask = np.asarray(image.convert("L")) > 0
    if mask.shape != shape:
        raise ValueError("body mask is %dx%d, expected %dx%d" % (*mask.shape[::-1], *shape[::-1]))
    return mask


def footprint(img, twin, thresh, body_mask=None):
    d = img[..., :3].astype(np.float32) - twin[..., :3].astype(np.float32)
    d[:IGNORE_TOP] = 0
    d[d.shape[0] - IGNORE_BOTTOM:] = 0
    if body_mask is not None:
        d[body_mask] = 0
    m = np.abs(d).max(-1) > thresh
    add = np.clip(d, 0, None) @ np.array([0.2126, 0.7152, 0.0722], np.float32)
    return m, d, add


def core(img, twin, feet, excl=120.0, body_mask=None):
    """Centroid of the effect's bright core: luma > 200 and added luma > 60, outside `excl` px round the character."""
    w = np.array([0.2126, 0.7152, 0.0722], np.float32)
    lum = img[..., :3].astype(np.float32) @ w
    add = lum - twin[..., :3].astype(np.float32) @ w
    m = (lum > 200) & (add > 60)
    m[:IGNORE_TOP] = False
    m[m.shape[0] - IGNORE_BOTTOM:] = False
    yy, xx = np.mgrid[:m.shape[0], :m.shape[1]]
    m &= (xx - feet[0]) ** 2 + (yy - feet[1] + 50) ** 2 > excl ** 2
    if body_mask is not None:
        m &= ~body_mask
    if m.sum() < 15:
        return None
    return [round(float(xx[m].mean()), 1), round(float(yy[m].mean()), 1), int(m.sum())]


def caster_light(img, twin, feet, rx=160.0, ry=80.0, body_mask=None):
    """The light the effect adds to the ground round the caster: mean added luma (0-255) over the ground ellipse (rx, ry
    px) round the feet, leaving out the effect's own bright sprites (luma > 200) and the character's body (a 40 x 110
    px box above the feet)."""
    w = np.array([0.2126, 0.7152, 0.0722], np.float32)
    lum = img[..., :3].astype(np.float32) @ w
    add = np.clip(lum - twin[..., :3].astype(np.float32) @ w, 0, None)
    yy, xx = np.mgrid[:lum.shape[0], :lum.shape[1]]
    m = ((xx - feet[0]) / rx) ** 2 + ((yy - feet[1]) / ry) ** 2 <= 1.0
    m &= lum <= 200
    m &= ~((np.abs(xx - feet[0]) < 20) & (yy < feet[1]) & (yy > feet[1] - 110))
    if body_mask is not None:
        m &= ~body_mask
    return round(float(add[m].mean()), 2) if m.any() else None


def stats(m, d, add):
    n = int(m.sum())
    out = {"px": n}
    if n:
        w = add * m
        tot = float(w.sum())
        ys, xs = np.nonzero(m)
        out.update(added_sum=round(tot, 1), added_mean=np.round(d[m].mean(0), 2).tolist(),
                   bbox=[int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())])
        if tot > 0:
            yy, xx = np.mgrid[:m.shape[0], :m.shape[1]]
            out["centroid"] = [round(float((xx * w).sum() / tot), 1), round(float((yy * w).sum() / tot), 1)]
        lum = d[m] @ np.array([0.2126, 0.7152, 0.0722], np.float32)
        kk = max(1, len(lum) // 10)
        out["bright_added"] = np.round(d[m][np.argsort(lum)[-kk:]].mean(0), 1).tolist()
    return out


def fit_line(ts, pts):
    """Least-squares velocity (px/s) of a centroid track; None with fewer than 3 points."""
    if len(ts) < 3:
        return None
    t = np.asarray(ts, float)
    p = np.asarray(pts, float)
    A = np.vstack([t, np.ones_like(t)]).T
    vx = np.linalg.lstsq(A, p[:, 0], rcond=None)[0][0]
    vy = np.linalg.lstsq(A, p[:, 1], rcond=None)[0][0]
    return [round(float(vx), 2), round(float(vy), 2)]


def player_from_at(rig: str, ax: float, ay: float) -> str:
    """A scene rig with no `player=`: the player stands where the shot's player stands, -(ax, ay) sub-tiles from the
    effect's origin (2 world units each: x along dx, z along dy; capture calib5 s3 frame 10340: the a12 shrine's light
    7.5, 1.4 units from the player's light, `--at near` -3.5, -0.5)."""
    if not rig.startswith("scene:") or any(x.startswith("player=") for x in rig[6:].split(";")):
        return rig
    return rig + ";player=%g,0,%g" % (-2.0 * ax + 0.0, -2.0 * ay + 0.0)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("bench")
    ap.add_argument("item")
    ap.add_argument("effect")
    ap.add_argument("--out", required=True)
    ap.add_argument("--missile", default=None)
    ap.add_argument("--tables", default=None)
    ap.add_argument("--skill", default=None)
    ap.add_argument("--root", action="append", default=[])
    ap.add_argument("--rig", default=None, help="viewer rig (defaults to the item's or bench's rig, then game)")
    ap.add_argument("--every", type=int, default=2)
    ap.add_argument("--max-age", type=float, default=None)
    ap.add_argument("--dead-unit", default=None, help="a killed unit's death effect: placed at the unit's client spot, "
                    "turned by its facing (both from the bench's `facing` answer) and offset by the timeline binding of "
                    "this unit name (e.g. barricadetower; '-' = no binding lookup); dead_unit_place()")
    ap.add_argument("--at", default=None, help="effect origin as dx,dy sub-tiles from the player, "
                    "or 'near' for the item's map object (near.at - player - 0.5)")
    ap.add_argument("--min-age", type=float, default=0.0, help="earliest viewer age rendered (negative: a --cast whose "
                    "overlays start before the launch)")
    ap.add_argument("--body-mask", help="full-frame grayscale PNG: nonzero pixels exclude the unit from game and viewer metrics")
    ap.add_argument("--thresh", type=float, default=10.0)
    ap.add_argument("--floor-age", type=float, help="first effect-free game age (s) for the median added-light floor")
    ap.add_argument("--floor-end-age", type=float, help="last effect-free game age (s) when the floor precedes the effect")
    ap.add_argument("--no-render", action="store_true")
    ap.add_argument("--twin", default="item", help="background: item (the item's last frame before the fire, default), "
                                                   "run (the run's twin_0_0.png) or a PNG")
    ap.add_argument("--game-twin", type=Path, help="effect-free PNG for game metrics; leave the viewer plate as --twin")
    ap.add_argument("--age-shift", type=float, default=0.0, help="the effect starts this many seconds after the launch "
                                                                 "frame (e.g. a cast animation before a kill's effect)")
    ap.add_argument("--mis-class", type=int, default=None, help="missiles.txt row of the item's missile: its launch frame "
                                                                "comes from the server track")
    ap.add_argument("--vel", type=float, default=None, help="that missile's Vel")
    ap.add_argument("--ground", default="depth", help="the viewer's floor: depth (default: an invisible depth-only "
                    "ground at y 0, as the game's terrain, which soft particles fade against; lane r3-aura2: Concentration's "
                    "ring, 1 unit above the ground with SoftnessDistance 3, draws at 1/3 alpha in game) or none (the old "
                    "renders: soft particles never fade)")
    ap.add_argument("--tag", default="", help="suffix of the output names (before/after runs)")
    ap.add_argument("--launch-t", type=float, default=None, help="run time (s, the shots' clock) of the launch, e.g. fitted "
                    "on the shots (calib5 ring_profile.py): ages = shot time - this, in wall time (an unstalled game runs "
                    "at 25 fps; the harness clock has no samples inside the ~1.6 s background click)")
    ap.add_argument("--launch-pose", type=float, default=None, metavar="ACTION_S", help="launch = the caster's cast "
                    "mode start seen on the shots (pose_onset) + ACTION_S, the cast mode's action frame in seconds (e.g. "
                    "0.123 for the sorceress' staff cast SOSCSTF: frame 5 at speed 416); one clock for every spell")
    ap.add_argument("--attr-before", metavar="NAME=VALUE@SECONDS", help="pre-roll the viewer effect in its earlier state")
    a, extra = ap.parse_known_args(argv)
    bdir, out = Path(a.bench), Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    bench = json.loads((bdir / "bench.json").read_text())
    k, it = item_of(bench, a.item)
    plan = bench.get("plan") or []
    scene_rig = it.get("rig") or (plan[k].get("rig") if k < len(plan) else None) or bench.get("rig")
    twin_p = bdir / bench.get("twin", "twin_0_0.png")
    if a.twin == "item":                 # the item's own background: its last fresh frame before the fire
        pre = [s for s in bench["shots"] if s.get("item") == k and not s.get("dup") and s["t"] < it["fire"]["t_ask"]]
        if pre:
            twin_p = bdir / pre[-1]["file"]
    elif a.twin and a.twin != "run":
        twin_p = Path(a.twin)
    twin = np.asarray(Image.open(twin_p).convert("RGB"))
    H, W = twin.shape[:2]
    game_twin = np.asarray(Image.open(a.game_twin).convert("RGB")) if a.game_twin else twin
    if game_twin.shape != twin.shape:
        ap.error("--game-twin must match the viewer plate size")
    try:
        body_mask = load_body_mask(a.body_mask, (H, W)) if a.body_mask else None
    except (OSError, ValueError) as exc:
        ap.error(str(exc))
    fl, how = launch_frame(bench, it, a.mis_class, a.vel)
    fl += a.age_shift * FPS
    shots = ages(bench, k, it, fl)
    if a.mis_class is not None and a.vel:
        # ages from the server track in WALL time: distance out / speed (the harness frame clock lags around a click)
        px, py = bench["player"]
        tr = [(t, math.hypot(m[2] - px, m[3] - py)) for t, _fr, mis in it["track"] for m in mis[:1]
              if m[1] == a.mis_class]
        if len(tr) >= 2:
            tt, dd = np.array(tr).T
            A = np.vstack([tt, np.ones_like(tt)]).T
            slope, icpt = np.linalg.lstsq(A, dd, rcond=None)[0]
            t_launch = -icpt / slope                      # wall time at distance 0
            shots = [(sh, sh["t"] - t_launch) for sh, _age in shots]
            how = "server track in wall time (%d samples, %.2f sub-tiles/s, launch at t=%.3f s)" % (len(tr), slope,
                                                                                                    t_launch)
            fl = float(np.interp(t_launch, *clock(bench).T))
    if a.attr_before is not None and a.launch_t is None:
        # The viewer advances this state transition by elapsed seconds. The harness frame clock can stall during capture.
        t_switch = object_switch_time(it, clock(bench))
        if t_switch is not None:
            t_launch = t_switch + a.age_shift
            shots = [(sh, sh["t"] - t_launch) for sh, _age in shots]
            fl = float(np.interp(t_launch, *clock(bench).T))
            how = "object operation switch at t=%.3f s (wall time)" % t_switch
    if a.launch_pose is not None and a.launch_t is None:
        f = camera.unit_pixel(0, 0, H)
        t_mode = pose_onset(bdir, bench, k, it, (f[0] + (W - H * 16 / 9) / 2, f[1]))
        if t_mode is None:
            raise SystemExit("--launch-pose: no cast pose change found in item %s's shots" % a.item)
        a.launch_t = t_mode + a.launch_pose
        mode_how = "cast mode start seen at t=%.3f s + action %.3f s; " % (t_mode, a.launch_pose)
    else:
        mode_how = ""
    if a.launch_t is not None:
        shots = [(sh, sh["t"] - a.launch_t) for sh, _age in shots]
        how = mode_how + "given launch time t=%.3f s (wall time)" % a.launch_t
        fl = float(np.interp(a.launch_t, *clock(bench).T))
    added_floor = None
    if a.floor_end_age is not None and (a.floor_age is None or a.floor_end_age < a.floor_age):
        ap.error("--floor-end-age requires --floor-age at or below it")
    if a.floor_age is not None:
        late_sums = []
        for sh, age in shots:
            if age >= a.floor_age and (a.floor_end_age is None or age <= a.floor_end_age):
                g = np.asarray(Image.open(bdir / sh["file"]).convert("RGB"))
                m, _, add = footprint(g, game_twin, a.thresh, body_mask)
                late_sums.append(float((add * m).sum()))
        if not late_sums:
            ap.error("--floor-age leaves no effect-free game shots")
        added_floor = round(float(np.median(late_sums)), 1)
    shots = [(sh, t) for sh, t in shots if t >= a.min_age - 0.05 and (a.max_age is None or t <= a.max_age)]
    feet = camera.unit_pixel(0, 0, H)
    placed = None
    if a.dead_unit:
        xf = death_binding(a.root, a.dead_unit, a.effect) if a.dead_unit != "-" else None
        placed = dead_unit_place(it, bench["player"], xf)
        if placed is None:
            raise SystemExit("item %s has no unit record" % a.item)
        a.at = "%g,%g" % tuple(placed["at"])
        if placed["yaw"] is not None and "--effect-yaw" not in extra:
            extra += ["--effect-yaw", "%g" % placed["yaw"]]
        if placed["offset"] is not None and "--offset" not in extra:
            extra += ["--offset", "%g,%g,%g" % tuple(placed["offset"])]
    if a.at == "near":
        near = it.get("near") or {}
        if not near.get("at"):
            ap.error("--at near requires the item's map object coordinates")
        px, py = near.get("player") or bench["player"]
        ox, oy = near["at"]
        a.at = "%g,%g" % (ox - px - 0.5, oy - py - 0.5)
    rig = a.rig or scene_rig or "game"
    if a.at:
        ax, ay = (float(v) for v in a.at.split(","))
        feet = camera.unit_pixel(ax, ay, H)
        feet = (feet[0] + (W - H * 16 / 9) / 2, feet[1])
        rig = player_from_at(rig, ax, ay)
        extra = [player_from_at(x, ax, ay) if i and extra[i - 1] == "--rig" else x for i, x in enumerate(extra)]
    tag = ("_" + a.tag) if a.tag else ""
    rdir = out / ("viewer" + tag)
    if not a.no_render:
        cmd = [sys.executable, "-m", "hdkit.view", "fx", a.effect, "--size", "%dx%d" % (W, H), "--origin",
               "%g,%g" % feet, "--scale", "1", "--ss", "2", "--rig", rig,
               "--ground", a.ground, "--bg", "tile:%s" % twin_p,
               "--out", str(rdir), "--times=" + ",".join("%.3f" % max(a.min_age, t) for _s, t in shots)]
        if a.missile:
            cmd += ["--missile", a.missile, "--toward", "%d,%d" % (it["dx"], it["dy"])]
            if a.tables:
                cmd += ["--tables", a.tables]
            if a.skill:
                cmd += ["--skill", a.skill]
        for r in a.root:
            cmd += ["--root", r]
        if a.attr_before is not None:
            cmd += ["--attr-before", a.attr_before]
        cmd += [x for x in extra if x != "--"]
        subprocess.run(cmd, cwd=HERE, check=True)
    meta = json.loads((rdir / "metrics.json").read_text())
    srv = server_track(it, fl, a.mis_class)
    rows, pairs = [], []
    union = None
    for (s, age), fr in zip(shots, meta["frames"]):
        g = np.asarray(Image.open(bdir / s["file"]).convert("RGB"))
        v = np.asarray(Image.open(fr["png"]).convert("RGB"))
        gm, gd, ga = footprint(g, game_twin, a.thresh, body_mask)
        vm, vd, va = footprint(v, twin, a.thresh, body_mask)
        inter, uni = int((gm & vm).sum()), int((gm | vm).sum())
        row = {"t": s["t"], "age": round(age, 3), "shot": s["file"], "render": fr["png"], "game": stats(gm, gd, ga),
               "viewer": stats(vm, vd, va), "iou": round(inter / uni, 4) if uni else None,
               "core_game": core(g, game_twin, feet, body_mask=body_mask), "core_viewer": core(v, twin, feet, body_mask=body_mask),
               "caster_light": {"game": caster_light(g, game_twin, feet, body_mask=body_mask),
                                "viewer": caster_light(v, twin, feet, body_mask=body_mask)}}
        if added_floor is not None:
            row["game"]["added_sum"] = round(max(0.0, row["game"].get("added_sum", 0.0) - added_floor), 1)
        if row["core_game"] and row["core_viewer"]:
            row["core_dist_px"] = round(math.hypot(row["core_game"][0] - row["core_viewer"][0],
                                                   row["core_game"][1] - row["core_viewer"][1]), 1)
        if srv:
            st = [p for tt, p in srv if abs(tt - age) < 0.06]
            if st:
                row["server_subtile"] = st[0]
        rows.append(row)
        for m in (vm,):
            if m.sum() > 30:
                ys, xs = np.nonzero(m)
                b = (xs.min(), ys.min(), xs.max(), ys.max())
                union = b if union is None else (min(union[0], b[0]), min(union[1], b[1]), max(union[2], b[2]),
                                                 max(union[3], b[3]))
        pairs.append((age, g, v, row["caster_light"]))
    # summary: centroid tracks and speeds
    summ = {"dead_unit": placed, "item": it["name"], "row": it.get("row"), "cast": it.get("cast"), "toward": [it["dx"], it["dy"]],
            "shots": len(rows), "feet_px": list(feet), "launch_frame": round(fl, 2), "launch_from": how}
    if added_floor is not None:
        summ["game_added_sum_floor"] = added_floor
        if a.floor_end_age is not None:
            summ["game_floor_age_window"] = [a.floor_age, a.floor_end_age]
    if a.game_twin:
        summ["game_twin"] = str(a.game_twin.resolve())
    if body_mask is not None:
        summ["body_mask"] = {"file": str(Path(a.body_mask).resolve()), "pixels": int(body_mask.sum())}
    for side in ("game", "viewer"):
        tt = [r["age"] for r in rows if r[side].get("centroid") and r[side]["px"] > 50]
        pp = [r[side]["centroid"] for r in rows if r[side].get("centroid") and r[side]["px"] > 50]
        v = fit_line(tt[: max(3, len(tt) // 2)], pp[: max(3, len(pp) // 2)])
        summ[side] = {"centroid_velocity_px_s": v, "heading_deg_screen": round(math.degrees(math.atan2(v[1], v[0])), 1)
                      if v else None, "px_mean": round(float(np.mean([r[side]["px"] for r in rows])), 1) if rows else 0,
                      "added_sum_mean": round(float(np.mean([r[side].get("added_sum", 0) for r in rows])), 1)
                      if rows else 0,
                      "caster_light_mean": round(float(np.mean([r["caster_light"][side] or 0 for r in rows])), 2)
                      if rows else 0,
                      "caster_light_max": round(float(max([r["caster_light"][side] or 0 for r in rows] or [0])), 2)}
    if len(srv) >= 3:
        ts = [t for t, _p in srv]
        ps = [p for _t, p in srv]
        v = fit_line(ts, ps)
        summ["server_velocity_subtiles_s"] = v
        if v:
            summ["server_speed_units_s"] = round(2.0 * math.hypot(*v), 3)
            summ["server_screen_px_s"] = [round(24 * (v[0] - v[1]), 2), round(12 * (v[0] + v[1]), 2)]
    cd = [r["core_dist_px"] for r in rows if r.get("core_dist_px") is not None]
    summ["core_dist_px_median"] = round(float(np.median(cd)), 1) if cd else None
    summ["core_pairs"] = len(cd)
    for side in ("game", "viewer"):
        tt = [r["age"] for r in rows if r.get("core_" + side) and r["core_" + side][2] > 100]
        pp = [r["core_" + side][:2] for r in rows if r.get("core_" + side) and r["core_" + side][2] > 100]
        summ[side]["core_velocity_px_s"] = fit_line(tt, pp)
    ious = [r["iou"] for r in rows if r["iou"] is not None]
    summ["iou_mean"] = round(float(np.mean(ious)), 4) if ious else None
    (out / ("metrics%s.json" % tag)).write_text(json.dumps({"summary": summ, "shots": rows, "viewer": {
        k2: meta.get(k2) for k2 in ("driver", "renderers", "notes", "sim_stats")}}, indent=1, default=str),
        encoding="utf-8")
    # pictures
    if union is None:
        union = (int(feet[0]) - 200, int(feet[1]) - 200, int(feet[0]) + 200, int(feet[1]) + 200)
    x0, y0, x1, y1 = union
    pad = 40
    x0, y0 = max(0, x0 - pad), max(0, y0 - pad)
    x1, y1 = min(W, x1 + pad), min(H, y1 + pad)
    cw, ch = x1 - x0, y1 - y0
    sc = min(1.0, 520.0 / max(cw, ch))
    tw, th = max(1, int(cw * sc)), max(1, int(ch * sc))
    tiles = []
    for age, g, v, cl in pairs:
        p = Image.new("RGB", (2 * tw + 6, th), (20, 20, 20))
        p.paste(Image.fromarray(g[y0:y1, x0:x1]).resize((tw, th)), (0, 0))
        p.paste(Image.fromarray(v[y0:y1, x0:x1]).resize((tw, th)), (tw + 6, 0))
        d = ImageDraw.Draw(p)
        fmt = lambda x: "-" if x is None else "%.1f" % x  # noqa: E731
        d.text((6, 6), "game %.2fs  light %s" % (age, fmt(cl["game"])), fill=(255, 255, 0))
        d.text((tw + 12, 6), "viewer %.2fs  light %s" % (age, fmt(cl["viewer"])), fill=(255, 255, 0))
        tiles.append(p)
    sel = tiles[::max(1, a.every)]
    cols = 2
    nr = -(-len(sel) // cols)
    sheet = Image.new("RGB", (cols * (2 * tw + 6) + (cols - 1) * 10, nr * (th + 6)), (0, 0, 0))
    for i, p in enumerate(sel):
        sheet.paste(p, ((i % cols) * (2 * tw + 16), (i // cols) * (th + 6)))
    if sheet.width > 2400:
        sheet = sheet.resize((2400, int(sheet.height * 2400 / sheet.width)))
    sheet.save(out / ("sidebyside%s.jpg" % tag), quality=84)
    if tiles:
        tiles[0].save(out / ("sidebyside%s.gif" % tag), save_all=True, append_images=tiles[1:], duration=120, loop=0)
    print(json.dumps(summ, indent=1))
    print(out / ("sidebyside%s.jpg" % tag))


if __name__ == "__main__":
    main()
