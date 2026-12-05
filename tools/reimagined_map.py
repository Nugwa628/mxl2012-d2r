"""Build the approved, map-private repaint overlay on the supplied release data."""
import argparse
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import maps_upscale
import sprite_scene


def main(argv=None, default_map=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, type=Path, help="complete current release data directory")
    parser.add_argument("--out", required=True, type=Path, help="empty staging directory")
    config_root = Path(__file__).parent / "data/reimagined"
    if default_map is None:
        parser.add_argument("map", choices=sorted(p.parent.name for p in config_root.glob("*/atlases.json")))
    args = parser.parse_args(argv)
    stem = default_map or args.map
    if args.out.exists() and any(args.out.iterdir()):
        parser.error("use an empty output directory")
    if not (args.base / "hd/model_lod_desc.bin").is_file():
        parser.error("base must contain the release model index")
    config = config_root / stem
    with TemporaryDirectory() as temp:
        work = Path(temp)
        maps_upscale.fetch(work, config / "atlases.json")
        sprite_scene.OWN_GROUP[stem] = stem
        sprite_scene.main(["build", stem, str(args.out), "--classic", "--base", str(args.base),
                           "--albedo", str(work)])
        if stem != "epicwhiners":
            return
        lighting = work / "lighting"
        subprocess.run([sys.executable, str(config / "apply.py"), "--scene-root", str(args.out),
                        "--asset-root", str(args.base), "--out", str(lighting)], check=True)
        for path in lighting.rglob("*.json"):
            target = args.out / path.relative_to(lighting)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


if __name__ == "__main__":
    main()
