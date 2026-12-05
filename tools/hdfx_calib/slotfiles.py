"""Slot file helpers of the hdfx bench that need no game layer (lane hdfx-r3-harness)."""
import hashlib
import json
import shutil
from pathlib import Path


def lay_plugin_file(src, game_dir, mod, out):
    """Copy the plugin DLL `src` over the slot's copy of the same name (<game_dir>/mods/<mod>/d2rloader/plugins/), write
    out/plugin.json with both SHA-256s, return the record. The caller has snapshotted the slot (the run's restore puts the
    slot's own DLL back)."""
    src = Path(src).resolve()
    dst = Path(game_dir) / "mods" / mod / "d2rloader" / "plugins" / src.name
    if not dst.is_file():
        raise RuntimeError("no %s in the slot's plugin folder to replace" % src.name)
    sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()  # noqa: E731
    rec = {"plugin": str(src), "slot_file": str(dst), "slot_sha256": sha(dst), "run_sha256": sha(src)}
    shutil.copyfile(src, dst)
    Path(out).mkdir(parents=True, exist_ok=True)
    (Path(out) / "plugin.json").write_text(json.dumps(rec, indent=1), encoding="utf-8")
    return rec
