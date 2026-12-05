"""Save -> in-game load test, MXL2012 side: an edited effect file in a game slot, the game's pictures of it against the viewer's.

  cd tools && python -m hdfx_calib loadtest EDITED.particles --slot 7 [--tag NAME] [--logical hd/vfx/....particles]
                                         [--ref CALIB_TAG_OR_FOLDER] [--out DIR] [bench options as `run`]
  cd tools && python -m hdfx_calib loadtest --recolour 0.15,1,0.15 --slot 7 [--effect LOGICAL]     the whole chain: the
                                         edit is made first through the stdio MCP server (hdkit.fx.calib.loadtest)

What it does (DIR = /d2work/mxl2012-runs/hdfx/loadtest, DIR/<tag>/ holds the run):
  1. EDITED (a file under a `data` folder, e.g. what fx_export wrote, or an MCP edit session folder) goes to DIR/<tag>/overlay/
     <logical path>.
  2. The reference: --ref names an earlier calib bench (a tag under HDFX_CALIB_ROOT or a folder with bench.json); without it
     the bench runs once with nothing laid (DIR/<tag>/ref).
  3. The bench runs on the slot (`hdfx_bench`, as `run`: ubermephisto pinned, same camera) with the overlay laid into
     <slot>/mods/mxl2012/mxl2012.mpq/data/<logical> by game_ctl.PRE_LAUNCH, after the run's whole-slot snapshot, so the run's
     restore takes it out again (hdfx_calib/gamecheck.py lay_overlay; overlay.json lists the sha256). Seat and slot lock
     come from the game-check framework and are released at the end. After the run the slot's file is checked: it must be
     what it was before (absent).
  4. The viewer renders the same edited file with the same camera and effect times (tools/hdfx_render_sbs.py: --root
     edited=<DIR/<tag>/viewer-root> first, casc second).
  5. DIR/<tag>/pair.jpg (rows: in-game edited | viewer edited | in-game unedited at the same effect age), pair.gif (under
     5 MB), pair4.jpg (the same with the viewer's render of the unedited effect as a fourth column: how far the viewer
     already is from the game without any edit) and loadtest.json with the numbers (tint of the changed pixels per
     image); DIR/pair.jpg, pair.gif and pair4.jpg are copies of the latest run.
  `--pair-only --tag T` redoes steps 4-5 of an earlier run without the game.
"""
import argparse
import json
import os
import shutil
import sys
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))

OUT = Path(os.environ.get("HDFX_LOADTEST_ROOT", "/d2work/mxl2012-runs/hdfx/loadtest"))
LOGICAL = "hd/vfx/particles/character/enemy/mephisto/vfx_mephisto_ambient.particles"
CROP = (230, 300, 230, 100)                     # left, up, right, down of the unit's feet pixel (r4: 834,125,1294,525)


def run_ns(a, tag, root, overlay=""):
    """The namespace hdfx_calib.run() reads, from the loadtest arguments."""
    return argparse.Namespace(tag=tag, slot=a.slot, monster=a.monster, area=a.area, offset=a.offset, secs=a.secs, dt=a.dt,
                              stats=a.stats, rdoc_at="", target="D2RLoader", profile=a.profile, char=a.char, gb=a.gb,
                              root=str(root), overlay=str(overlay), run_name="hdfx-loadtest",
                              runs=os.environ.get("HDFX_LOADTEST_RUNS", "/d2work/runs/hdfx-loadtest/runs"))


def slot_file(slot, logical):
    import game_slots
    mod = game_slots.MOD
    return Path(game_slots.slot_dir(slot)) / "mods" / mod / (mod + ".mpq") / "data" / logical


def find_ref(ref):
    p = Path(ref)
    if not (p / "bench.json").is_file():
        import hdfx_calib.__main__ as cal
        p = cal.ROOT / ref
    if not (p / "bench.json").is_file():
        raise SystemExit("--ref %s: no bench.json there" % ref)
    return p


def loadtest(a):
    import hdfx_calib.__main__ as cal
    from hdkit.fx.calib import loadtest as lt
    base = Path(a.out) / a.tag
    if base.exists() and any(base.iterdir()):
        raise SystemExit("%s exists: pick a new --tag" % base)
    base.mkdir(parents=True)
    info = {"tag": a.tag, "slot": a.slot}
    if a.recolour:
        rgb = [float(v) for v in a.recolour.split(",")]
        res = lt.mcp_recolour(a.effect, rgb, base / "mcp", TOOLS, roots=a.mcp_roots)
        edited = Path(res["file"])
        info["mcp"] = {k: res[k] for k in ("file", "logical", "sha256", "streams", "validate", "export_missing")}
        info["mcp"]["rgb"] = rgb
    else:
        if not a.edited:
            raise SystemExit("give EDITED.particles or --recolour R,G,B")
        edited = Path(a.edited).resolve()
    logical = a.logical or lt.logical_of_file(edited)
    src = next(edited.glob("*.particles")) if edited.is_dir() else edited     # an edit session folder: its working file
    overlay = base / "overlay"
    (overlay / logical).parent.mkdir(parents=True)
    shutil.copyfile(src, overlay / logical)
    vroot = base / "viewer-root" / "data"                       # the viewer's root: <root>/<logical> as in the mod's data
    (vroot / logical).parent.mkdir(parents=True)
    shutil.copyfile(src, vroot / logical)
    info.update(edited=str(src), logical=logical, sha256=lt.sha256(src))
    before = slot_file(a.slot, logical)
    info["slot_file_before"] = lt.sha256(before) if before.is_file() else None
    # 2. the unedited reference run
    if a.ref:
        ref = find_ref(a.ref)
    else:
        print("reference run (nothing laid) ...", flush=True)
        ref = base / "ref"
        rc = cal.run(run_ns(a, "run", base / "ref-root"))
        shutil.move(str(base / "ref-root" / "run"), str(ref))
        (base / "ref-root").rmdir()
        if rc or not (ref / "bench.json").is_file():
            raise SystemExit("reference run failed (see %s/run.log)" % ref)
    info["ref"] = str(ref)
    # 3. the edited run
    print("edited run (overlay %s) ..." % logical, flush=True)
    rc = cal.run(run_ns(a, "run", base / "edit-root", overlay))
    edit = base / "edit"
    shutil.move(str(base / "edit-root" / "run"), str(edit))
    (base / "edit-root").rmdir()
    after = slot_file(a.slot, logical)
    info["slot_file_after"] = lt.sha256(after) if after.is_file() else None
    info["slot_restored"] = info["slot_file_after"] == info["slot_file_before"]
    info["run_exit"] = rc
    ov = edit / "overlay.json"
    info["laid"] = json.loads(ov.read_text()) if ov.is_file() else None
    (base / "loadtest.json").write_text(json.dumps(info, indent=1), encoding="utf-8")
    if rc or not (edit / "bench.json").is_file() or not info["laid"]:
        raise SystemExit("edited run failed (see %s/run.log): %s" % (edit, base / "loadtest.json"))
    return render_pair(a, base, info, res if a.recolour else None)


def render_pair(a, base, info, res=None):
    """The viewer's side and the pictures, from the folders of the game runs (base/edit, info["ref"]): the viewer renders the
    edited file and, as a check on the viewer itself, the unedited effect, both at the shots' effect ages."""
    from hdkit import gpugate
    from hdkit.fx.calib import loadtest as lt
    from hdkit.view import camera
    import hdfx_render_sbs
    edit, ref, logical = base / "edit", Path(info["ref"]), info["logical"]
    vroot = base / "viewer-root" / "data"
    bench = json.loads((edit / "bench.json").read_text())
    fx, fy = camera.unit_pixel(*bench["unit_rel"], 900)
    crop = (int(fx - CROP[0]), int(fy - CROP[1]), int(fx + CROP[2]), int(fy + CROP[3]))
    gpugate.wait_free(every=20.0, most=3600.0)               # the viewer renders only while no game holds a lock
    common = [str(edit), "--feet", "%g,%g" % (fx, fy), "--crop", ",".join(map(str, crop)), "--effect", "data/" + logical,
              "--every", "10"]
    sbs, sbs0 = base / "sbs", base / "sbs-unedited"
    hdfx_render_sbs.main(common + ["--out", str(sbs), "--root", "edited=%s" % vroot, "--root", "casc"])
    hdfx_render_sbs.main(common + ["--out", str(sbs0), "--root", "casc"])         # the same camera and times, game files only
    if res is not None and not a.no_mcp_render:
        info.setdefault("mcp", {})["renders"] = lt.mcp_renders(a.effect, res["session"], base / "mcp", TOOLS, roots=a.mcp_roots)
    pair = lt.build_pair(edit, ref, sbs / "viewer", crop, base / "pair.jpg", base / "pair.gif", rows=a.rows,
                         min_age=a.min_age, viewer_ref_dir=sbs0 / "viewer")
    info["pair"] = pair
    info["crop"] = list(crop)
    (base / "loadtest.json").write_text(json.dumps(info, indent=1), encoding="utf-8")
    for name in ("pair.jpg", "pair.gif", "pair4.jpg"):
        shutil.copyfile(base / name, Path(a.out) / name)
    print("pair:", Path(a.out) / "pair.jpg", "| slot restored:", info.get("slot_restored"))
    return 0


def pair_only(a):
    """Redo the viewer renders and the pictures of an earlier run (a.tag) without the game."""
    base = Path(a.out) / a.tag
    info = json.loads((base / "loadtest.json").read_text(encoding="utf-8"))
    return render_pair(a, base, info)


def add_args(p):
    p.add_argument("edited", nargs="?", default="", help="the edited .particles (under a data folder) or an edit session folder")
    p.add_argument("--slot", type=int, default=0, help="the test slot (2, 5, 6 or 7)")
    p.add_argument("--tag", default="run")
    p.add_argument("--pair-only", action="store_true", help="redo the viewer renders and pair.jpg of the run --tag (no game)")
    p.add_argument("--out", default=str(OUT))
    p.add_argument("--logical", default="")
    p.add_argument("--ref", default="", help="an earlier calib bench (tag or folder) as the unedited reference; else one runs")
    p.add_argument("--recolour", default="", help="R,G,B: make the edit first through the stdio MCP server (green: 0.15,1,0.15)")
    p.add_argument("--effect", default=LOGICAL, help="with --recolour: the logical path of the effect to edit")
    p.add_argument("--mcp-roots", nargs="*", default=["casc"])
    p.add_argument("--no-mcp-render", action="store_true", help="with --recolour: skip the MCP fx_render before/after stills")
    p.add_argument("--rows", type=int, default=4)
    p.add_argument("--min-age", type=float, default=2.0, help="skip shots of an effect younger than this (s)")
    p.add_argument("--monster", default="ubermephisto")
    p.add_argument("--area", type=int, default=1)
    p.add_argument("--offset", default="4,-4")
    p.add_argument("--secs", type=float, default=8)
    p.add_argument("--dt", type=float, default=0.1)
    p.add_argument("--stats", default="67=-100")
    p.add_argument("--profile", default="visual")
    p.add_argument("--char", default="HdfxCalib")
    p.add_argument("--gb", type=float, default=9)


def main(argv=None):
    ap = argparse.ArgumentParser(prog="hdfx_calib loadtest")
    add_args(ap)
    a = ap.parse_args(argv)
    if a.pair_only:
        return pair_only(a)
    if not a.slot:
        ap.error("--slot is required")
    return loadtest(a)


if __name__ == "__main__":
    sys.exit(main())
