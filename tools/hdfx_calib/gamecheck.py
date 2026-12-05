"""hdfx calibration bench, in-game part: the game check `hdfx_bench`, run inside the project's game-check framework.

  cd tools && MXL_SLOT=6 MXL_RUN=hdfx-calib MXL_RUNS=/d2work/runs/hdfx-calib/runs HDFX_CALIB_OUT=<folder> \
      python tools/memwatch.py --gb 9 -- python hdfx_calib/gamecheck.py --slot 6 all hdfx_bench

(or through `python -m hdfx_calib run ...`, which sets the environment). game_checks' Linux flow does the rest: slot lock and
seat, whole-slot snapshot, a private Xvfb display (never the owner's desktop), launch, the check, stop, restore, unlock.

The check: debug mode, god mode and a tank character, HD graphics, travel to AREA. The HD camera follows the character, so
a still character is a fixed camera: "twin" shots of the empty view are taken with the character on each GRID spot. Then
the unit (monstats Id MONSTER, default ubermephisto: the HD mephisto unit without a party) is spawned OFFSET sub-tiles
away, pinned (STATS, default velocitypercent -100: no walking), everything else nearby is killed, and the character steps
onto the grid spot that puts the unit nearest OFFSET (the game moves spawn spots), so that spot's twin is the empty
background of every shot. Full-window shots every DT s for SECS s follow (a grab thread; the main thread samples the
harness frame counter). Times are seconds since the spawn command's answer (the unit's effects start with the unit).
With RenderDoc (HDFX_CALIB_RDOC_AT=t1,..., seconds into the series) a trigger command (HDFX_CALIB_RDOC_TRIGGER, shell)
runs at those times; the game must have been started with the capture layer (HDFX_CALIB_GAME_ENV, set by
`python -m hdfx_calib run --rdoc-at`, is added to linux_window.PRIVATE_ENV: the game's environment only).

Environment (HDFX_CALIB_*):
  OUT       output folder (required): shots/NNN_<t>.png, twin_<dx>_<dy>.png, bench.json
  MONSTER   monstats Id (default ubermephisto)          AREA     level id (default 1)
  OFFSET    dx,dy sub-tiles from the character (default 4,-4: same screen row, 192 px right at 900 px height)
  SECS      seconds of shots (default 8)            DT       seconds between shots (default 0.1)
  STATS     stat=value,... set on the unit after the spawn (default 67=-100: no walking; empty: none)
  WAIT      seconds after arriving before the twins (default 3)
  GRID      character spots (dx,dy;...) round the arrival spot shot empty as twins (default 0,0;-4,4;4,-4;-4,-4;4,4;0,-6;0,6)
  RDOC_AT   seconds into the shot series to trigger a RenderDoc capture (default none)
  RDOC_TRIGGER  shell command that triggers one capture (required with RDOC_AT)
  PLUGIN    a plugin DLL (mxl2012-core.dll dev build) laid over the slot's copy for this run (restored with the slot)
  OVERLAY   a folder of test files laid at their logical paths (<folder>/hd/vfx/...) into the slot's mod data for this run
            only (loadtest, hdfx_calib/loadtest.py); overlay.json in OUT lists them with their sha256
"""
import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

FWT = Path(__file__).resolve().parents[1]           # the tools folder (game_checks.py)
sys.path.insert(0, str(FWT))
sys.dont_write_bytecode = True

import game_checks as gc  # noqa: E402
sys.path.insert(0, str(Path(__file__).resolve().parent))
from benchrec import unit_facing  # noqa: E402

g = gc.g


def env(name, default=None):
    v = os.environ.get("HDFX_CALIB_" + name)
    return default if v is None else v


def parse_kv(s):
    out = {}
    for part in filter(None, (p.strip() for p in (s or "").split(","))):
        k, v = part.split("=")
        out[int(k)] = int(v)
    return out


def frames():
    ok, ln = gc.H("frames", 5)
    m = re.search(r"frames (\d+)", " ".join(ln)) if ok else None
    return int(m.group(1)) if m else None


MIS_RE = re.compile(r"mis id=(\d+) class=(\d+) mode=(\d+) at (\d+),(\d+)")


OBJ_RE = re.compile(r"object id=(\d+) class=(\d+) mode=(\d+) dist=(\d+) at (-?\d+),(-?\d+)")


def place_near(it, log, bad, name):
    """Plan item `goto` (an area: harness `level`, then `cheat goto`) and `near` ([objects.txt classes]): the character is
    put (`place`) `near_offset` (default 3,3) sub-tiles from the nearest listed object of those classes, found by `objects`
    (loaded rooms) or else by `presets 2` (the level's preset objects; `place` needs the room loaded, so it is tried twice).
    Map-placed objects run their HD effects; objects the harness makes do not (lane calib4). Returns the record fields."""
    out = {}
    if it.get("goto") is not None:
        st = gc.goto(int(it["goto"]), timeout=60)
        out["area"] = st["player"].get("area")
        if out["area"] != int(it["goto"]):
            bad.append("%s: area %s not reached (%s)" % (name, it["goto"], out["area"]))
            return out
    want = {int(c) for c in it.get("near") or []}
    if not want:
        return out
    ox, oy = (int(v) for v in it.get("near_offset", (3, 3)))
    for attempt in range(3):
        _ok, ln = gc.Hl("objects", log)
        found = sorted((int(m.group(4)), int(m.group(1)), int(m.group(2)), int(m.group(3)), int(m.group(5)), int(m.group(6)))
                       for m in OBJ_RE.finditer(" ".join(ln)) if int(m.group(2)) in want and int(m.group(4)) < 3000)
        if found:
            d, oid, cls, mode, x, y = found[0]
            gc.Hl("place %d %d" % (x + ox, y + oy), log)
            time.sleep(2.5)                          # the HD camera eases after the hop
            out["near"] = {"id": oid, "class": cls, "mode": mode, "at": [x, y], "dist_before": d,
                           "player": list(gc.player_xy())}
            return out
        _ok, pl = gc.Hl("presets 2", log)
        pre = [(int(c), int(x), int(y)) for c, x, y in re.findall(r"preset type=2 class=(\d+) x=(-?\d+) y=(-?\d+)", " ".join(pl))
               if int(c) in want]
        if not pre:
            break
        c, x, y = pre[0]
        gc.Hl("place %d %d" % (x + ox, y + oy), log)   # into the preset's room, so `objects` lists it next time
        time.sleep(3)
    bad.append("%s: no object of classes %s near" % (name, sorted(want)))
    return out


def clear_area(tries=10):
    """Kills up to `tries` monsters near the character, nearest first, by id. Classes the game can't kill (monstats
    `killable` off, e.g. 179 in area 2) are skipped and listed, not tried: `kill nearest` failed on them and the loop
    stopped with the rest still alive. A unit whose kill fails is not tried again."""
    bad, out = gc.unkillable_classes(), {"killed": [], "failed": [], "unkillable": []}
    for _ in range(tries):
        mons = [m for m in gc.hstate()["mons"] if m.get("life", 1) > 0 and m.get("class") not in gc.HIRELING_CLASSES]
        out["unkillable"] = sorted(set(out["unkillable"]) | {m.get("class") for m in mons if m.get("class") in bad})
        rest = sorted((m for m in mons if m.get("class") not in bad and m.get("id") not in out["killed"] + out["failed"]),
                      key=lambda m: m.get("dist", 99))
        if not rest:
            break
        out["killed" if gc.H("kill %d" % rest[0]["id"])[0] else "failed"].append(rest[0]["id"])
    return out


def plan_series(h, out, bench, log, plan, dt, trigger, bad):
    """PLAN mode: the character stands still (the camera is fixed: the twin_0_0 shot is the background) and fires each
    item's action: `cast` (the skill set on the right button, then a background right click at (dx, dy) sub-tiles or at
    the item's `spawn` target: the player's own input, so the client makes its own missile and effect; `"click": false`
    uses the harness `cast <skill> x y` / `unit <id>` instead, which the owner's client shows as a cast pose only), `kill` (kills the item's `spawn`
    unit: its death timeline effects), `idle` (nothing: an `object` = [objects.txt class, dx, dy] made before it, set to mode `objmode` when given,
    shows its ambient effects), else `row` (the harness `missile <row> dx dy [skill level]`: a SERVER missile,
    which the client never sees unless the row has ClientSend). `spawn` = [monstats Id, dx, dy]: a unit pinned there
    (velocitypercent -100, life 30000 unless `tough` is false) before the action, killed after the window. Per item: shots every DT s for `secs` s after the shot (a grab thread that
    keeps frames only inside the windows), the live missiles (`missiles`: id, class, sub-tile x, y) and the harness frame
    counter sampled all along, and a RenderDoc capture `rdoc` s after the fire when given. bench.json gets per item
    `fire` {t, frames (before, after), ids, cmd} and `track` [[t, frame, [[id, class, x, y], ...]]], `clock`, `shots` (with
    the item index)."""
    t0 = time.time()
    active = {"item": None}
    frames_buf, stop = [], threading.Event()

    def grab():
        nxt = time.time()
        while not stop.is_set():
            it = active["item"]
            if it is not None:
                img = g.grab_client(h)
                frames_buf.append((time.time() - t0, it, img))
            nxt += dt
            if nxt > time.time():
                time.sleep(nxt - time.time())
            else:
                nxt = time.time()

    th = threading.Thread(target=grab, daemon=True)
    th.start()
    clock, items = [], []
    bench["series_start"] = 0.0
    for k, it in enumerate(plan):
        rec = {"name": it.get("name", str(k)), "row": it.get("row"), "cast": it.get("cast"), "dx": it.get("dx", 12),
               "dy": it.get("dy", 0), "track": []}
        items.append(rec)
        px, py = bench["player"]
        uid = None
        if it.get("spawn"):                     # [monstats Id, dx, dy]: a pinned target (or a unit to kill)
            mrow = gc.row_of("monstats", "Id", it["spawn"][0])
            if mrow is None:                    # an unknown monstats Id: this item is reported, the bench goes on
                sp = ["no monstats row Id=%s" % it["spawn"][0]]
            else:
                _ok, sp = gc.Hl("spawn %s 1 %d %d" % (mrow["*hcIdx"], px + it["spawn"][1], py + it["spawn"][2]), log)
            uid = gc.first(sp, r"id=(\d+)")
            if uid is not None:
                for st_, v in ((67, -100),) + (((7, 30000 << 8), (6, 30000 << 8)) if it.get("tough", True) else ()):
                    gc.Hl("stat mon:%s %d set %d" % (uid, st_, v), log)
                killed = []
                for _ in range(3):              # its party (monstats minions / PartyMin..Max) dies
                    rest = [m["id"] for m in gc.hstate()["mons"] if m.get("id") not in (None, int(uid))
                            and m["id"] not in killed]
                    if not rest:
                        break
                    for mid_ in rest:
                        gc.H("kill %d" % mid_)
                        killed.append(mid_)
                me = next((m for m in gc.hstate()["mons"] if m.get("id") == int(uid)), {})
                rec["unit"] = {"id": int(uid), "at": [me.get("mx"), me.get("my")], "party_killed": killed}
                rec["unit"]["facing"] = unit_facing(gc.Hl("facing %s" % uid, log)[1])   # client direction and spot
            else:
                bad.append("%s: spawn %s failed" % (rec["name"], it["spawn"][0]))
            time.sleep(float(it.get("settle", 1.5)))
        if it.get("goto") is not None or it.get("near"):
            rec.update(place_near(it, log, bad, rec["name"]))   # a map-placed object (its HD effects run; a made one's do not)
            bench["player"] = list(gc.player_xy())
            if it.get("near") and not rec.get("near"):
                rec["fire"] = {"t": None, "t_ask": None, "frames": [None, None], "ok": False, "cmd": "skipped", "ids": []}
                continue                         # nothing to capture here
        if it.get("object"):                    # [objects.txt class, dx, dy]: an object unit there (ambient effects)
            _ok, ob = gc.Hl("object %d %d %d" % tuple(int(v) for v in it["object"][:3]), log)
            oid = gc.first(ob, r"id=(\d+)")
            rec["object"] = {"id": int(oid) if oid is not None else None, "reply": ob[-2:]}
            if oid is None:
                bad.append("%s: object %s failed" % (rec["name"], it["object"][0]))
            elif it.get("objmode") is not None:     # the creator leaves mode 1 (a well: used); 0 = neutral
                _ok, om = gc.Hl("objmode %d %d" % (int(oid), int(it["objmode"])), log)
                rec["object"]["objmode"] = om[-2:]
            time.sleep(float(it.get("settle", 1.5)))
        for c in it.get("before", []):             # harness commands before the fire, e.g. "setskill 535 1" (r3-animuv)
            gc.Hl(c.replace("{uid}", str(uid)), log)
        click = it.get("cast") is not None and it.get("click", True)
        if click:
            gc.Hl("skill right %d" % it["cast"], log)
        gc.H("missiles reset")
        time.sleep(float(it.get("pre", 0.4)))
        active["item"] = k
        time.sleep(0.15)
        fa = frames()
        ta = time.time() - t0
        rdoc = it.get("rdoc")
        timer = None
        if rdoc is not None and it.get("rdoc_from", "ask") == "ask":
            # the capture is timed from the start of the action (a background click blocks ~1.5 s, the cast happens
            # inside it): a thread runs the trigger `rdoc` s after now, while the action goes on
            def fire_capture(k=k, rec=rec, at=float(rdoc), tq=time.time()):
                time.sleep(max(0.0, tq + at - time.time()))
                ts = time.time() - t0
                r = subprocess.run(trigger, shell=True, capture_output=True, text=True, timeout=300)
                bench["captures"].append({"item": k, "name": rec["name"], "at": at, "from": "ask", "t_start": round(ts, 3),
                                          "t_end": round(time.time() - t0, 3), "rc": r.returncode,
                                          "out": r.stdout[-3000:], "err": r.stderr[-2000:]})
                log.append("renderdoc trigger for %s at %.2f s: rc %d" % (rec["name"], ts, r.returncode))
            timer = threading.Thread(target=fire_capture, daemon=True)
            timer.start()
            rdoc = None
        if it.get("operate") and rec.get("near"):  # use the map-placed object (a shrine: its ObjectState changes)
            fn = it.get("operate_fn")
            if fn is None:
                orow = gc.row_of("objects", "*ID", rec["near"]["class"]) or {}
                fn = int(orow.get("OperateFn") or 0)
            cmd = "operate %d %d" % (rec["near"]["id"], int(fn))
        elif it.get("cmd"):                        # a raw harness command as the fire ("{uid}": the spawned unit), e.g.
            cmd = it["cmd"].replace("{uid}", str(uid))  # "setstate player 136 1": a state's overlay (lane r3-animuv)
        elif it.get("idle"):                       # nothing fired: shots and the capture of what is already there
            cmd = "frames"
        elif it.get("kill"):
            if uid is not None and rec.get("unit"):    # where the client has the unit and how it faces when it dies
                rec["unit"]["facing_at_kill"] = unit_facing(gc.Hl("facing %s" % uid, log)[1])
            cmd = "kill %s" % uid
        elif click:
            # the player's own input path: a background right click with the skill on the right button. The client makes
            # its own missile (a server-side `cast` shows the cast pose but no missile on the owner's client)
            prev = next((r for r in reversed(items[:-1]) if (r.get("unit") or {}).get("at", [None])[0] is not None), None)
            if uid is not None and it.get("at_unit", True) and rec.get("unit", {}).get("at", [None])[0] is not None:
                ddx, ddy = rec["unit"]["at"][0] - px, rec["unit"]["at"][1] - py
            elif it.get("at_corpse") and prev is not None:   # a corpse skill (Cold Blood): the last killed unit's spot
                ddx, ddy = prev["unit"]["at"][0] - px, prev["unit"]["at"][1] - py
                rec["corpse_of"] = prev["name"]
            else:
                ddx, ddy = rec["dx"], rec["dy"]
            from hdkit.view import camera as _cam
            W, Hh = bench["size"]
            cx, cy = _cam.unit_pixel(ddx, ddy, Hh)
            cx += (W - Hh * 16 / 9) / 2
            cy -= float(it.get("click_up_px", 0)) * Hh / 900.0     # aim at a body above the feet (a corpse's hit box)
            cmd = "right click %.1f,%.1f (%d,%d sub-tiles)" % (cx, cy, ddx, ddy)
            g.click(cx / W, cy / Hh, button="right")
            ok, ln = True, [cmd]
        elif it.get("cast") is not None:
            tgt = ("unit %s" % uid) if (uid is not None and it.get("at_unit", True)) else "%d %d" % (px + rec["dx"],
                                                                                                   py + rec["dy"])
            cmd = "cast %d %s" % (it["cast"], tgt)
        else:
            cmd = "missile %d %d %d %d %d" % (it["row"], rec["dx"], rec["dy"], it.get("skill", 0), it.get("level", 0))
        if not cmd.startswith("right click"):
            ok, ln = gc.Hl(cmd, log)
        tb = time.time() - t0
        rec["fire"] = {"t": round((ta + tb) / 2, 3), "t_ask": round(ta, 3), "t_ok": round(tb, 3), "frames": [fa, frames()],
                       "ok": bool(ok), "cmd": cmd, "reply": ln[-4:],
                       "ids": [int(x) for x in re.findall(r"missile unit \S+ type=3 id=(\d+)", " ".join(ln))]}
        if not ok:
            bad.append("%s: %s refused" % (rec["name"], cmd))
        t_fire = time.time()
        while time.time() - t_fire < float(it.get("secs", 3)) or (timer is not None and timer.is_alive()):
            if rdoc is not None and time.time() - t_fire >= float(rdoc):
                fr = frames()
                ts = time.time() - t0
                r = subprocess.run(trigger, shell=True, capture_output=True, text=True, timeout=300)
                bench["captures"].append({"item": k, "name": rec["name"], "at": rdoc, "t_start": round(ts, 3),
                                          "t_end": round(time.time() - t0, 3), "frames": fr, "frames_end": frames(),
                                          "rc": r.returncode, "out": r.stdout[-3000:], "err": r.stderr[-2000:]})
                log.append("renderdoc trigger for %s at %.2f s: rc %d" % (rec["name"], ts, r.returncode))
                rdoc = None
                t_fire += time.time() - t0 - ts          # the capture stalled the game: the window does not count it
                continue
            ta = time.time() - t0
            fr = frames()
            _ok, ml = gc.H("missiles")
            tm = time.time() - t0
            mis = [[int(a), int(b), int(x), int(y)] for a, b, _m, x, y in MIS_RE.findall(" ".join(ml))]
            rec["track"].append([round((ta + tm) / 2, 3), fr, mis])
            clock.append([round((ta + tm) / 2, 3), fr])
        active["item"] = None
        for c in it.get("after", []):              # harness commands after the window (e.g. the state switched off)
            gc.Hl(c.replace("{uid}", str(uid)), log)
        if uid is not None and not it.get("kill"):
            gc.H("kill %s" % uid)
        time.sleep(0.2)
    stop.set()
    th.join(10)
    bench["items"], bench["clock"] = items, clock
    bench["frames_at_spawn"] = items[0]["fire"]["frames"][0] if items else None
    prev = None
    for n, (tt, k, img) in enumerate(frames_buf):
        name = "%03d_%06.3f.png" % (n, tt)
        img.save(out / "shots" / name)
        raw = img.tobytes()
        bench["shots"].append({"n": n, "item": k, "file": "shots/" + name, "t": round(tt, 3), "dup": raw == prev})
        prev = raw
    bench["twin"] = "twin_0_0.png"
    st = gc.hstate()
    bench["player_at"] = [st["player"].get("x"), st["player"].get("y")]
    if not gc.game_alive():
        bad.append("the game died")


def check_bench():
    mark = gc.engine_mark()
    out = Path(env("OUT") or "")
    if not env("OUT"):
        return gc.finish("hdfx_bench", False, "HDFX_CALIB_OUT is not set", mark)
    (out / "shots").mkdir(parents=True, exist_ok=True)
    mid = env("MONSTER", "ubermephisto")
    area = int(env("AREA", 1))
    ox, oy = (int(v) for v in env("OFFSET", "4,-4").split(","))
    secs, dt = float(env("SECS", 8)), float(env("DT", 0.1))
    stats = parse_kv(env("STATS", "67=-100"))
    rdoc_at = [float(v) for v in filter(None, env("RDOC_AT", "").split(","))]
    rdoc_at += [float(it["rdoc"]) for it in json.loads(env("PLAN") or "[]") if it.get("rdoc") is not None]
    trigger = env("RDOC_TRIGGER")
    grid = [tuple(int(v) for v in c.split(",")) for c in env("GRID", "0,0;-4,4;4,-4;-4,-4;4,4;0,-6;0,6").split(";")]
    log, bad = [], []
    bench = {"monster": mid, "area": area, "offset": [ox, oy], "secs": secs, "dt": dt, "stats": stats, "shots": [],
             "captures": [], "log": log}
    plan = json.loads(env("PLAN") or "[]")
    if plan:
        bench["plan"] = plan
    row = gc.row_of("monstats", "Id", mid)
    if row is None and not plan:
        return gc.finish("hdfx_bench", False, "%s: not in the built monstats" % mid, mark)
    if rdoc_at and not trigger:
        return gc.finish("hdfx_bench", False, "HDFX_CALIB_RDOC_AT without HDFX_CALIB_RDOC_TRIGGER", mark)

    def save():
        (out / "bench.json").write_text(json.dumps(bench, indent=1), encoding="utf-8")

    def settle(limit=20):
        last = None
        for _ in range(limit):
            time.sleep(0.3)
            now = gc.player_xy()
            if now == last:
                break
            last = now
        time.sleep(1.8)                 # the HD camera eases after the character stops
        return gc.player_xy()

    gc.enable_debug()
    gc.cheat("god 1")
    gc.goto(1)
    with gc.Tank():
        if gc.graphics_mode() != "hd" and not gc.set_graphics("hd"):
            return gc.finish("hdfx_bench", False, "graphics mode hd not reached", mark)
        gc.goto(area)
        bench["cleared"] = clear_area()
        time.sleep(float(env("WAIT", 3)))
        h = g.need_window()
        px, py = gc.player_xy()
        # twins: the empty view with the character on each grid spot (the HD camera follows the character); after the
        # spawn the character stands on the spot that puts the unit nearest the asked offset, so that spot's twin holds
        twins = []
        for gx, gy in grid:
            gc.H("place %d %d" % (px + gx, py + gy))
            at = settle()
            name = "twin_%d_%d.png" % (gx, gy)
            g.grab_client(h).save(out / name)
            twins.append({"grid": [gx, gy], "ask": [px + gx, py + gy], "at": list(at), "file": name})
        gc.H("place %d %d" % (px, py))
        px, py = settle()
        bench.update(player=[px, py], size=list(g.grab_client(h).size), area_now=gc.hstate()["player"].get("area"),
                     twins=twins)
        if plan:
            for sk in sorted({int(it["cast"]) for it in plan if it.get("cast") is not None}):
                gc.Hl("setskill %d %d" % (sk, int(env("SKILL_LEVEL", 1))), log)
            plan_series(h, out, bench, log, plan, dt, trigger, bad)
            save()
            if gc.game_alive():
                gc.goto(1)
                gc.cheat("god 0")
            note = "plan: %d items, %d shots, %d captures in area %d" % (len(plan), len(bench["shots"]), len(bench["captures"]),
                                                                        area)
            return gc.finish("hdfx_bench", not bad, note + ("; PROBLEMS: " + "; ".join(bad) if bad else ""), mark, [],
                             log[-100:])
        f0 = frames()
        t_ask = time.time()
        _, sp = gc.Hl("spawn %s 1 %d %d" % (row["*hcIdx"], px + ox, py + oy), log)
        t0 = time.time()
        uid = gc.first(sp, r"id=(\d+)")
        bench.update(unit=uid, spawn_ask=[px + ox, py + oy], spawn_rtt=round(t0 - t_ask, 3), frames_at_spawn=f0)
        if uid is None:
            save()
            return gc.finish("hdfx_bench", False, "%s not spawned: %s" % (mid, " ".join(sp)[:200]), mark)
        for s, v in stats.items():
            gc.Hl("stat mon:%s %d set %d" % (uid, s, v), log)
        # a party (monstats minion1/2, PartyMin..Max) round the unit, or monsters that walked in: everything else dies
        others = []
        for _ in range(3):
            st = gc.hstate()
            done = {o["id"] for o in others}
            rest = [m for m in st["mons"] if m.get("id") not in (None, int(uid)) and m["id"] not in done]
            if not rest:
                break
            for m in rest:
                ok, _ln = gc.H("kill %d" % m["id"])
                others.append({"id": m["id"], "class": m.get("class"), "killed": bool(ok)})
        bench["killed"] = others
        st = gc.hstate()
        me = next((m for m in st["mons"] if m.get("id") == int(uid)), {})
        bench["unit_at"] = [me.get("mx"), me.get("my")]
        twin = None
        if me.get("mx") is not None:
            twin = min((t for t in twins if t["at"] == t["ask"]), default=None,
                       key=lambda t: abs(me["mx"] - t["at"][0] - ox) + abs(me["my"] - t["at"][1] - oy))
        if twin is not None:
            gc.H("place %d %d" % tuple(twin["at"]))
            at = settle()
            if list(at) != twin["at"]:
                log.append("the character stands at %s, not on the twin spot %s" % (list(at), twin["at"]))
                twin = None
        st = gc.hstate()
        bench["player_at"] = [st["player"].get("x"), st["player"].get("y")]
        bench["twin"] = twin["file"] if twin else None
        if me.get("mx") is not None:
            bench["unit_rel"] = [me["mx"] - st["player"]["x"], me["my"] - st["player"]["y"]]
        log.append("unit %s at %s, player %s, twin %s, offset %s" % (uid, bench["unit_at"], bench["player_at"],
                                                                  bench["twin"], bench.get("unit_rel")))
        save()
        frames_buf, stop = [], threading.Event()

        def grab():
            k = 0
            while not stop.is_set():
                img = g.grab_client(h)
                frames_buf.append((time.time() - t0, img))
                k += 1
                nxt = t_first + k * dt
                if nxt > time.time():
                    time.sleep(nxt - time.time())

        t_first = time.time()
        th = threading.Thread(target=grab, daemon=True)
        th.start()
        todo = sorted(rdoc_at)
        clock = []
        t1 = time.time()
        bench["series_start"] = round(t1 - t0, 3)
        while time.time() - t1 < secs:
            t = time.time() - t0
            if todo and time.time() - t1 >= todo[0]:
                at = todo.pop(0)
                fr = frames()
                r = subprocess.run(trigger, shell=True, capture_output=True, text=True, timeout=300)
                bench["captures"].append({"at": at, "t_start": round(t, 3), "t_end": round(time.time() - t0, 3),
                                          "frames": fr, "frames_end": frames(), "rc": r.returncode,
                                          "out": r.stdout[-4000:], "err": r.stderr[-2000:]})
                log.append("renderdoc trigger at %.2f s: rc %d" % (t, r.returncode))
                save()
                continue
            ta = time.time() - t0
            fr = frames()
            clock.append([round((ta + time.time() - t0) / 2, 3), fr])
        stop.set()
        th.join(10)
        bench["clock"] = clock          # [seconds since the spawn, harness frame counter]
        prev = None
        for n, (tt, img) in enumerate(frames_buf):
            name = "%03d_%06.3f.png" % (n, tt)
            img.save(out / "shots" / name)
            raw = img.tobytes()
            # a frame equal to the one before: the game did not present (a RenderDoc capture being written stalls it)
            bench["shots"].append({"n": n, "file": "shots/" + name, "t": round(tt, 3), "dup": raw == prev})
            prev = raw
        st = gc.hstate()
        bench["unit_end"] = next(([m.get("mx"), m.get("my")] for m in st["mons"] if m.get("id") == int(uid)), None)
        gc.H("kill %s" % uid)
        if not gc.game_alive():
            bad.append("the game died")
    save()
    if gc.game_alive():
        gc.goto(1)
        gc.cheat("god 0")
    note = "%s: %d shots, %d captures in area %d" % (mid, len(bench["shots"]), len(bench["captures"]), area)
    gc.finish("hdfx_bench", not bad, note + ("; PROBLEMS: " + "; ".join(bad) if bad else ""), mark, [], log[-100:])


def lay_overlay():
    """game_ctl.PRE_LAUNCH hook: the OVERLAY folder's files into the slot's mod data, after the run's whole-slot snapshot, so
    the run's restore takes them out again (also when the run fails). Writes overlay.json into OUT."""
    from hdkit.fx.calib import loadtest
    src = Path(env("OVERLAY")).resolve()
    files = {p.relative_to(src).as_posix(): p for p in sorted(src.rglob("*")) if p.is_file()}
    mod = g.game_slots.MOD
    done = loadtest.lay_files(files, Path(g.GAME_DIR) / "mods" / mod / (mod + ".mpq") / "data", g.GAME_DIR)
    Path(env("OUT")).mkdir(parents=True, exist_ok=True)
    (Path(env("OUT")) / "overlay.json").write_text(json.dumps(done, indent=1), encoding="utf-8")
    return "%d test files laid into the slot's mod data: %s" % (len(done), ", ".join(d["logical"] for d in done))


def lay_plugin():
    """game_ctl.PRE_LAUNCH hook (lane hdfx-r3-harness): the PLUGIN file (a dev build of mxl2012-core.dll, e.g. one with new
    harness verbs) over the slot's own plugin DLL, after the run's whole-slot snapshot, so the run's restore puts the slot's
    DLL back (also when the run fails). Writes plugin.json (both SHA-256s) into OUT."""
    from hdfx_calib.slotfiles import lay_plugin_file
    rec = lay_plugin_file(env("PLUGIN"), g.GAME_DIR, g.game_slots.MOD, env("OUT"))
    return "%s laid over the slot's copy (restored after the run)" % Path(rec["plugin"]).name


gc.CHECKS += [("hdfx_bench", check_bench)]

if __name__ == "__main__":
    extra = os.environ.get("HDFX_CALIB_GAME_ENV")     # JSON: added to the game's environment (RenderDoc layer)
    if extra:
        import linux_window
        linux_window.PRIVATE_ENV.update(json.loads(extra))
    if env("OVERLAY"):
        g.PRE_LAUNCH.append(lay_overlay)
    if env("PLUGIN"):
        g.PRE_LAUNCH.append(lay_plugin)
    gc.main()
