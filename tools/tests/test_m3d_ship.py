"""tools/m3d_ship.py: approved 3D monsters from the art store into the mod build."""
import json
import os
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401
import m3d_ship  # noqa: E402
import model_lod_desc  # noqa: E402

BUILT_LOD = TOOLS.parent / "work" / "mod" / "data" / "hd" / "model_lod_desc.bin"
DONOR = "data/hd/character/enemy/mummy1/torso.model"
NEW = "data/hd/character/enemy/mxl/m3d/test/torso.model"


def stage(root: Path, files: dict, u=0.5) -> Path:
    s = root / "stage"
    for rel, data in files.items():
        (s / "overlay" / rel).parent.mkdir(parents=True, exist_ok=True)
        (s / "overlay" / rel).write_bytes(data)
    (s / "build.json").write_text(json.dumps({"unit": "mxl_m3d_test", "model": NEW, "donor_model": DONOR, "u": u,
                                              "bounds": [[-2, 0, -2], [2, 8, 2]]}), encoding="utf-8")
    return s


class StoreAndBuild(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.store = self.tmp / "store"
        self.store.mkdir()
        (self.store / "README.md").write_text("store\n", encoding="utf-8")
        self.manifest = self.tmp / "m3d_ship.json"
        self.files = {"hd/character/enemy/mxl_m3d_test.json": b"{}", "hd/character/enemy/mxl/m3d/test/torso_lod0.model": b"m0"}
        m3d_ship.store(stage(self.tmp, self.files), ["test1", "test2"], self.manifest, self.store, log=lambda *_: None)
        self.data = self.tmp / "mod" / "data"
        (self.data / "hd" / "character").mkdir(parents=True)
        (self.data / m3d_ship.MONSTERS).write_text(json.dumps({"test1": "old_unit", "test2": "old_unit", "other": "x"}), encoding="utf-8")
        (self.data / m3d_ship.LOD_DESC).write_bytes(b"table")

    def test_store_writes_objects_and_entry(self):
        doc = json.loads(self.manifest.read_text(encoding="utf-8"))
        (m,) = doc["monsters"]
        self.assertEqual((m["ids"], m["unit"], m["model"], m["donor_model"]), (["test1", "test2"], "mxl_m3d_test", NEW, DONOR))
        self.assertEqual(m["bounds"], [[-1, 0, -1], [1, 4, 1]])     # times u, as g6_gamerun lays them
        self.assertEqual(sorted(f["path"] for f in m["files"]), sorted(self.files))
        for f in m["files"]:
            self.assertEqual(m3d_ship._object(self.store, f["sha256"]).read_bytes(), self.files[f["path"]])
        self.assertTrue((self.store / "manifests" / "m3d" / self.manifest.name).is_file())

    def test_build_lays_files_and_edits_both_indexes(self):
        calls = []
        with mock.patch.object(model_lod_desc, "add", lambda d, n2d, b: calls.append((d, n2d, b)) or d + b"+"):
            n = m3d_ship.build(self.data, self.manifest, self.store, log=lambda *_: None)
        self.assertEqual(n, 2)
        for rel, data in self.files.items():
            self.assertEqual((self.data / rel).read_bytes(), data)
        self.assertEqual(json.loads((self.data / m3d_ship.MONSTERS).read_text(encoding="utf-8")),
                         {"test1": "mxl_m3d_test", "test2": "mxl_m3d_test", "other": "x"})
        self.assertEqual(calls, [(b"table", {NEW: DONOR}, {NEW: ((-1, 0, -1), (1, 4, 1))})])
        self.assertEqual((self.data / m3d_ship.LOD_DESC).read_bytes(), b"table+")

    def test_build_stops_on_a_changed_object(self):
        doc = json.loads(self.manifest.read_text(encoding="utf-8"))
        m3d_ship._object(self.store, doc["monsters"][0]["files"][0]["sha256"]).write_bytes(b"changed")
        with self.assertRaises(SystemExit):
            m3d_ship.build(self.data, self.manifest, self.store, log=lambda *_: None)

    def test_build_stops_on_an_unknown_monster(self):
        (self.data / m3d_ship.MONSTERS).write_text(json.dumps({"test1": "old_unit", "other": "x"}), encoding="utf-8")
        with self.assertRaises(SystemExit):
            m3d_ship.build(self.data, self.manifest, self.store, log=lambda *_: None)

    def test_store_refuses_index_files_in_the_overlay(self):
        with self.assertRaises(SystemExit):
            m3d_ship.store(stage(self.tmp / "b", {m3d_ship.MONSTERS: b"{}"}), ["x"], self.manifest, self.store,
                           log=lambda *_: None)

    def test_off_switch(self):
        with mock.patch.dict(os.environ, {"MXL2012_M3D": "0"}), mock.patch.object(m3d_ship, "build") as b:
            self.assertEqual(m3d_ship.main(["build", str(self.data)]), 0)
        b.assert_not_called()


class Shipped(unittest.TestCase):
    def test_manifest_lists_the_fungus(self):
        doc = json.loads(m3d_ship.MANIFEST.read_text(encoding="utf-8"))
        m = next(m for m in doc["monsters"] if m["unit"] == "mxl_m3d_fungus")
        self.assertEqual((m["ids"], m["unit"]), (["fungus1", "fungus2", "glowingfs", "sumelite_1272"], "mxl_m3d_fungus"))
        paths = {f["path"] for f in m["files"]}
        self.assertIn("hd/character/enemy/mxl_m3d_fungus.json", paths)
        self.assertEqual(sum(p.endswith(".model") for p in paths), 5)   # LODs 0-4
        self.assertFalse(paths & {m3d_ship.MONSTERS, m3d_ship.LOD_DESC})

    def test_familiar_maps_token_to_five_skinned_lods(self):
        units = json.loads(m3d_ship.MANIFEST.read_text())["monsters"]
        token = json.loads((TOOLS / "data/hd_monster_tokens.json").read_text())["tokens"]["8$"]
        pin = json.loads((TOOLS / "data/hd_monster_pins.json").read_text())["tokens"]["8$"]
        self.assertEqual(token["ship_unit"], pin["ship_unit"])
        familiar, = [u for u in units if set(u["ids"]) & set(token["monsters"])]
        self.assertEqual(familiar["unit"], token["ship_unit"])
        self.assertCountEqual(familiar["ids"], token["monsters"])
        stem = familiar["model"].removeprefix("data/").removesuffix(".model")
        files = {f["path"] for f in familiar["files"]}
        self.assertEqual({p for p in files if p.endswith(".model")}, {f"{stem}_lod{i}.model" for i in range(5)})
        self.assertTrue(any(p.endswith("/combined.timelines") for p in files))
        self.assertTrue(any(p.endswith("/combined.animations") for p in files))
        empty = struct.pack("<6i", 0, 20, 0, 12, 0, 4)
        data = model_lod_desc.add_own(empty, {familiar["model"]: {**familiar["lod"], "bounds": familiar["bounds"]}})
        lod = model_lod_desc.records(data, familiar["model"])
        self.assertEqual((lod["mask"], lod["model_type"], len(lod["lods"])), (0x3e, 256, 5))
        for level in lod["lods"]:
            mesh, = level["meshes"]
            self.assertEqual((level["flipbook"], mesh["layer"], mesh["bones"], mesh["format"]), (0, 1, 37, 4))

    def test_familiar_native_lod_and_animation_bindings(self):
        from hdkit.view import gr2

        units = json.loads(m3d_ship.MANIFEST.read_text())["monsters"]
        familiar = next(u for u in units if u["unit"] == "mxl_m3d_familiar")
        try:
            root = m3d_ship.store_root()
        except SystemExit:
            self.skipTest("art store unavailable")
        assets = {Path(f["path"]).name: m3d_ship._object(root, f["sha256"]) for f in familiar["files"]}
        if not all(obj.is_file() for obj in assets.values()):
            self.skipTest("Familiar art unavailable")
        rig = gr2.Skeleton(gr2.load_tree(assets["familiar.skeleton"].read_bytes())[1]["Skeletons"][0])
        for lod in range(5):
            tree = gr2.load_tree(assets[f"torso_lod{lod}.model"].read_bytes())[1]
            self.assertEqual(tree["Models"][0]["ExtendedData"].obj["lodLevel"], lod)
            for model in tree["Models"]:
                embedded = gr2.Skeleton(model["Skeleton"])
                self.assertEqual((model["Name"], embedded.names), (rig.name, rig.names))
                self.assertTrue((embedded.iwt == rig.iwt).all())
        modes = {0: "death", 1: "neutral", 2: "walk", 3: "gethit", 4: "attack1", 5: "attack2",
                 7: "cast", 12: "dead", 13: "knockback", 15: "run"}
        state = json.loads(assets["familiar_state_machine.json"].read_bytes())
        self.assertEqual({s["modeId"]: s["animationBindings"] for s in state["states"]},
                         {k: {"hth": [v]} for k, v in modes.items()})
        self.assertCountEqual((a["name"] for a in state["animations"]), modes.values())
        tree = gr2.load_tree(assets["combined.animations"].read_bytes())[1]
        self.assertCountEqual((a["Name"] for a in tree["Animations"]), modes.values())
        for clip in tree["Animations"]:
            group, = clip["TrackGroups"]
            self.assertEqual(group["Name"], rig.name)
            self.assertIn(group, tree["TrackGroups"])

    def test_familiar_release_and_sound_share_classic_hit_frame(self):
        units = json.loads(m3d_ship.MANIFEST.read_text())["monsters"]
        familiar = next(u for u in units if u["unit"] == "mxl_m3d_familiar")
        entry = next(f for f in familiar["files"] if f["path"].endswith("/combined.timelines"))
        try:
            root = m3d_ship.store_root()
        except SystemExit:
            self.skipTest("art store unavailable")
        obj = m3d_ship._object(root, entry["sha256"])
        if not obj.is_file():
            self.skipTest("Familiar timelines unavailable in the art store")
        timelines = json.loads(obj.read_bytes())["timelines"]
        for clip in ("attack1", "attack2", "cast"):
            at_hit = {e["type"] for e in timelines[clip]["animationEvents"] if e["eventTimestamp"] == 10 / 25}
            self.assertEqual(at_hit, {"AnimationReleasePoint", "PlaySoundByCategory"})
        for clip in ("walk", "run"):
            self.assertTrue(any(e["type"] == "PlaySoundByCategory" for e in timelines[clip]["animationEvents"]))

    def test_witch_manifest_builds_all_token_ids_with_own_lods(self):
        doc = json.loads(m3d_ship.MANIFEST.read_text(encoding="utf-8"))
        witch = next(m for m in doc["monsters"] if m["unit"] == "mxl_m3d_witch")
        tokens = json.loads((TOOLS / "data" / "hd_monster_tokens.json").read_text(encoding="utf-8"))
        token = tokens["tokens"]["@1"]
        self.assertEqual(witch["unit"], token["ship_unit"])
        self.assertEqual(set(witch["ids"]), set(token["monsters"]))
        self.assertEqual(len(witch["ids"]), token["ids"])
        files = {f["path"] for f in witch["files"]}
        self.assertIn(f"hd/character/enemy/{witch['unit']}.json", files)
        stem = witch["model"].removeprefix("data/").removesuffix(".model")
        self.assertEqual({f"{stem}_lod{i}.model" for i in range(5)}, {p for p in files if p.endswith(".model")})
        for name in ("mxl_witch_slayercloud", "witchaura_ping", "witchpouncewindup"):
            self.assertIn(f"hd/overlays/common/{name}.json", files)
        self.assertIn("hd/missiles/mxl_fx_witchpouncenova.json", files)

        with tempfile.TemporaryDirectory() as td:
            data = Path(td)
            manifest = data / "manifest.json"
            # The content hashing and copy are exercised by StoreAndBuild.
            manifest.write_text(json.dumps({"monsters": [{**witch, "files": []}]}), encoding="utf-8")
            table = data / m3d_ship.MONSTERS
            table.parent.mkdir(parents=True)
            table.write_text(json.dumps(dict.fromkeys(witch["ids"], "mxl_wraith1_7deee89")), encoding="utf-8")
            lod = data / m3d_ship.LOD_DESC
            lod.write_bytes(struct.pack("<6i", 0, 20, 0, 12, 0, 4))
            m3d_ship.build(data, manifest, root=data, log=lambda *_: None)
            self.assertEqual(json.loads(table.read_text()), dict.fromkeys(witch["ids"], witch["unit"]))
            records = model_lod_desc.records(lod.read_bytes(), witch["model"])
            self.assertEqual(records["mask"], 0x3e)
            self.assertEqual(records["model_type"], 256)
            self.assertEqual(len(records["lods"]), 5)
            for record in records["lods"]:
                mesh, = record["meshes"]
                self.assertEqual((record["flipbook"], mesh["layer"], mesh["bones"], mesh["format"]), (0, 1, 36, 4))

    def test_witch_body_is_scene_lit(self):
        """The Witch is the native lit body only: the unlit silver object-effect pass drew her self-lit white (lane
        witch-hd-bright), so neither it nor its silver/mask textures ship."""
        doc = json.loads(m3d_ship.MANIFEST.read_text(encoding="utf-8"))
        witch = next(m for m in doc["monsters"] if m["unit"] == "mxl_m3d_witch")
        paths = {f["path"] for f in witch["files"]}
        self.assertFalse({p for p in paths if p.endswith(".particles") and "/witch_silver_r02/" in p})
        self.assertFalse({p for p in paths if p.endswith(("witch_body_silver.texture", "witch_body_alpha.texture"))})
        try:
            root = m3d_ship.store_root()
        except SystemExit:
            self.skipTest("no art store")
        entry = next(f for f in witch["files"] if f["path"] == f"hd/character/enemy/{witch['unit']}.json")
        obj = m3d_ship._object(root, entry["sha256"])
        if not obj.is_file():
            self.skipTest("unit not in this art store")
        unit = json.loads(obj.read_text(encoding="utf-8"))
        self.assertEqual(unit["dependencies"]["objecteffects"], [])
        comps = [c for e in unit["entities"] for c in e["components"]]
        self.assertFalse([c for c in comps if c["type"] == "ObjectEffectDefinitionComponent"])
        models = [c for c in comps if c["type"] == "ModelDefinitionComponent"]
        self.assertEqual([(c["filename"], c["lightMask"]) for c in models], [(witch["model"], 19)])

    @unittest.skipUnless(BUILT_LOD.is_file(), "needs a built mod")
    def test_real_table_takes_the_entry(self):
        doc = json.loads(m3d_ship.MANIFEST.read_text(encoding="utf-8"))
        m = doc["monsters"][0]
        data = BUILT_LOD.read_bytes()
        entries = model_lod_desc.parse(data)[0]
        self.assertIsNotNone(model_lod_desc.find(entries, m["donor_model"]))
        out = model_lod_desc.add(data, {m["model"]: m["donor_model"]}, {m["model"]: m["bounds"]})
        self.assertIsNotNone(model_lod_desc.find(model_lod_desc.parse(out)[0], m["model"]))


if __name__ == "__main__":
    unittest.main()
