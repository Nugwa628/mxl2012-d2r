"""hdfx calibration bench, MXL2012 side: one game run of check `hdfx_bench` (hdfx_calib/gamecheck.py) on a test slot.

  cd tools && python -m hdfx_calib run TAG --slot 6 [--monster mephisto] [--area 1] [--offset 4,-4] [--secs 8] [--dt 0.1]
                                        [--rdoc-at 3.0,5.0] [--profile visual] [--overlay DIR] [--plugin DLL] [--root DIR]
  cd tools && python -m hdfx_calib run TAG --slot 6 --plan plan.json     missiles fired from a still character (PLAN mode)
  cd tools && python -m hdfx_calib loadtest EDITED.particles --slot 7       an edited effect in the game vs the viewer (loadtest.py)
  cd tools && python -m hdfx_calib jpg TAG [--every 2] [--crop x0,y0,x1,y1]   shots -> JPG series (series-jpg/, repeated
                                        frames left out: a capture being written stalls the game) and a contact sheet

Outputs go to <--root, else HDFX_CALIB_ROOT (default /d2work/mxl2012-runs/hdfx/calib)>/TAG/. --overlay DIR lays DIR's files at their
logical paths (DIR/hd/vfx/...) into the slot's mod data for this run only (gamecheck.lay_overlay; the run's restore removes them). With --rdoc-at the game is started with
RenderDoc's capture layer (env only, hdkit.fx.calib.rdoc.game_env; release in HDFX_RENDERDOC, default
/d2work/build/hdfx-calib/renderdoc_1.47) and a capture is triggered at each time; the .rdc files land in TAG/caps/.
Slots: only the project's test slots (game_slots: 2, 5, 6, 7); the run takes a seat and the slot lock, and releases both.
"""
import argparse
import json
import os
import shlex
import subprocess
import sys
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
ROOT = Path(os.environ.get("HDFX_CALIB_ROOT", "/d2work/mxl2012-runs/hdfx/calib"))
RENDERDOC = os.environ.get("HDFX_RENDERDOC", "/d2work/build/hdfx-calib/renderdoc_1.47")
RD_HOME = os.environ.get("HDFX_RENDERDOC_HOME", "/d2work/build/hdfx-calib/home")
RUNS = os.environ.get("HDFX_CALIB_RUNS", "/d2work/runs/hdfx-calib/runs")
SLOTS = (2, 5, 6, 7)


def run(a):
    if a.slot not in SLOTS:
        raise SystemExit("slot %d is not one of the test slots %s" % (a.slot, SLOTS))
    out = Path(getattr(a, "root", None) or ROOT) / a.tag
    if out.exists() and any(out.iterdir()):
        raise SystemExit("%s exists: pick a new tag" % out)
    out.mkdir(parents=True, exist_ok=True)
    py = sys.executable
    runs = getattr(a, "runs", "") or RUNS
    env = dict(os.environ, MXL_SLOT=str(a.slot), MXL_RUN=getattr(a, "run_name", "") or "hdfx-calib", MXL_RUNS=runs, MXL_CHAR=a.char,
               MXL_CHAR_CLASS="sorceress", MXL_PROFILE=a.profile, HDFX_CALIB_OUT=str(out), HDFX_CALIB_MONSTER=a.monster,
               HDFX_CALIB_AREA=str(a.area), HDFX_CALIB_OFFSET=a.offset, HDFX_CALIB_SECS=str(a.secs),
               HDFX_CALIB_DT=str(a.dt), HDFX_CALIB_STATS=a.stats, PYTHONDONTWRITEBYTECODE="1")
    if getattr(a, "overlay", ""):
        env["HDFX_CALIB_OVERLAY"] = str(Path(a.overlay).resolve())
    if getattr(a, "plugin", ""):
        env["HDFX_CALIB_PLUGIN"] = str(Path(a.plugin).resolve())
    plan = []
    if a.plan:
        plan = json.loads(Path(a.plan).read_text(encoding="utf-8")) if Path(a.plan).is_file() else json.loads(a.plan)
        env["HDFX_CALIB_PLAN"] = json.dumps(plan)
        env.setdefault("HDFX_CALIB_GRID", "0,0")
        (out / "plan.json").write_text(json.dumps(plan, indent=1), encoding="utf-8")
    if a.rdoc_at or any(it.get("rdoc") is not None for it in plan):
        sys.path.insert(0, str(TOOLS))
        from hdkit.fx.calib import rdoc
        caps = out / "caps"
        caps.mkdir(exist_ok=True)
        genv = rdoc.game_env(rdoc.find_root(RENDERDOC), out / "rdwork", str(caps / "d2r"), str(caps / "renderdoc.log"))
        env["HDFX_CALIB_GAME_ENV"] = json.dumps(genv)
        env["HDFX_CALIB_RDOC_AT"] = a.rdoc_at or ""

        trig = [py, "-m", "hdkit.fx.calib", "--renderdoc", RENDERDOC, "--home", RD_HOME, "trigger",
                "--out", str(caps / "trigger.json"), "--target", a.target]
        env["HDFX_CALIB_RDOC_TRIGGER"] = "cd %s && %s" % (shlex.quote(str(TOOLS)), " ".join(shlex.quote(x) for x in trig))
        (out / "game_env.json").write_text(json.dumps(genv, indent=1), encoding="utf-8")
    Path(runs).mkdir(parents=True, exist_ok=True)
    cmd = [py, str(TOOLS / "memwatch.py"), "--gb", str(a.gb), "--", py, str(TOOLS / "hdfx_calib" / "gamecheck.py"),
           "--slot", str(a.slot), "all", "hdfx_bench"]
    with open(out / "run.log", "w") as f:
        rc = subprocess.run(cmd, cwd=str(TOOLS), env=env, stdout=f, stderr=subprocess.STDOUT).returncode
    print("run exit %d; log %s" % (rc, out / "run.log"))
    return rc


def jpg(a):
    from PIL import Image
    out = ROOT / a.tag
    b = json.loads((out / "bench.json").read_text(encoding="utf-8"))
    dst = out / "series-jpg"
    dst.mkdir(exist_ok=True)
    if any("dup" not in s for s in b["shots"]):          # runs before the gamecheck flagged repeated frames
        prev = None
        for s in b["shots"]:
            raw = Image.open(out / s["file"]).convert("RGB").tobytes()
            s["dup"], prev = raw == prev, raw
        (out / "bench.json").write_text(json.dumps(b, indent=1), encoding="utf-8")
    picks = [s for s in b["shots"] if not s["dup"]][::a.every]
    thumbs = []
    for s in picks:
        im = Image.open(out / s["file"]).convert("RGB")
        im.save(dst / (Path(s["file"]).stem + ".jpg"), quality=88)
        if a.crop:
            x0, y0, x1, y1 = (int(v) for v in a.crop.split(","))
            thumbs.append((s["t"], im.crop((x0, y0, x1, y1))))
    if thumbs:
        from PIL import ImageDraw
        w, h = thumbs[0][1].size
        cols = min(6, len(thumbs))
        rows = (len(thumbs) + cols - 1) // cols
        sheet = Image.new("RGB", (cols * w, rows * h), (0, 0, 0))
        for i, (t, im) in enumerate(thumbs):
            sheet.paste(im, ((i % cols) * w, (i // cols) * h))
            ImageDraw.Draw(sheet).text(((i % cols) * w + 6, (i // cols) * h + 6), "t=%.2f s" % t, fill=(255, 255, 0))
        if sheet.width > 3000:
            sheet = sheet.resize((3000, int(sheet.height * 3000 / sheet.width)))
        sheet.save(out / "sheet.jpg", quality=85)
    print("%d JPGs in %s" % (len(picks), dst))


def main(argv=None):
    ap = argparse.ArgumentParser(prog="hdfx_calib")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("tag")
    r.add_argument("--slot", type=int, required=True)
    r.add_argument("--monster", default="ubermephisto")
    r.add_argument("--area", type=int, default=1)
    r.add_argument("--offset", default="4,-4")
    r.add_argument("--secs", type=float, default=8)
    r.add_argument("--dt", type=float, default=0.1)
    r.add_argument("--stats", default="67=-100")
    r.add_argument("--rdoc-at", default="")
    r.add_argument("--plan", default="", help="JSON list (or a file of it): missiles fired by the still character instead "
                                             "of a spawned unit, [{name, row, dx, dy, secs, rdoc, skill, level}] "
                                             "(gamecheck.plan_series)")
    r.add_argument("--target", default="D2RLoader")
    r.add_argument("--profile", default="visual")
    r.add_argument("--char", default="HdfxCalib")
    r.add_argument("--gb", type=float, default=9)
    r.add_argument("--overlay", default="", help="a folder of test files at their logical paths, laid into the slot's mod data for this run")
    r.add_argument("--root", default="", help="output root (default HDFX_CALIB_ROOT)")
    r.add_argument("--plugin", default="", help="a plugin DLL (dev mxl2012-core.dll) laid over the slot's copy for this run only")
    j = sub.add_parser("jpg")
    j.add_argument("tag")
    j.add_argument("--every", type=int, default=1)
    j.add_argument("--crop", default="")
    sub.add_parser("loadtest", add_help=False, help="see hdfx_calib/loadtest.py")
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["loadtest"]:
        from hdfx_calib import loadtest
        return loadtest.main(argv[1:])
    a = ap.parse_args(argv)
    return {"run": run, "jpg": jpg}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
