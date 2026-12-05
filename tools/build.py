"""Run the whole data pipeline in order (after the one-time extractions mpq_extract.py and casc_extract.py).

Skeleton of another port's build.py. The steps below are the game-generic ones; a step whose script is not in
tools/ yet is reported as skipped, so the list can run as it is while the lanes add the 2012 versions (docs/PLAN.md phases 1-2).
Not carried over: names/IDs renumbering for another Median XL release (mxl_names.py), D2Sigma-only tables (sigma_tables.py), and the
plugin-header data generators (sigma_data.py, items_data.py, ...): Median XL 2012 has none of them (docs/plugin-plan.md).

  mxl2012_prep.py    the pure v005 MPQ's tables (assets/median) -> work/named/ (UTF-8, normalised, docs/txt-migrate.md)
  tbl2json.py        strings                  -> work/mod/data/local/lng/ (namespace mxl2012, docs/strings.md)
  txt_migrate.py     D2R table layout         -> work/mod/data/global/excel/{base,} (ids: tools/idmap.py, docs/id-mapping.md)
  secret_items.py apply  Median's nine secret uniques drop (data/secret_items.tsv: spawnable, rarity, Lady of Storms'
                     level; the other uniques on their bases x4 / x10 rarity), before chronicle.py
  d2r_adds.py        D2R's own additions (Terror Zones and others) switched off, docs/d2r-additions.md
  shrine_lines.py apply  one extra blue tooltip line per crafting shrine: the stats of its Cube recipes (docs/bugs.md #563)
  chronicle.py       D2R's Chronicle over Median's uniques / sets / runewords: item type UI categories, disableChronicle
                     (docs/d2r-additions.md)
  charm_inv.py apply  (charm inventory `charminv`) CharmInv's tables (bundled D2RLoader plugin): its 10 x 4 grid and Median's
                     charm item types -> data/global/excel/d2rloader/charm-inv/ (docs/bundled-plugins.md "CharmInv")
  warlock_scale.py apply  the Warlock's skills on Median's rules and power (data/warlock_rules.tsv, data/warlock_balance.tsv,
                     docs/warlock-balance.md)
  string_gaps.py     keys no .tbl defines: names and description lines have text in words, blank names get a key (docs/text-audit.md)
  level_entries.py apply  the red "Entering ..." banner (levels LevelEntry, D2R's key) reads the level's Median name: `d2r:`
                     overrides for the levels Median renamed (Duncraig, bug #612); `check` again after the last string merge
  shared_icons.py tables  class-less skills' icons: the shared icon sheet in pairs (IconCel + 1 = the pressed button), class
                     rows an item skill shares split into `<row>~shared`, plan -> work/mod/shared_icons.json (docs/hd-icons.md)
  objstr.py          object ids of the maps vs D2R's ObjPreset, the automap, work/mod/ds1_ids.json (docs/id-mapping.md)
  cube_rules_check.py  every cubemain row: Median's cubemain.bin (what 1.13c ran) vs its .txt, the source vs both built banks
                     by meaning, and what D2R's reader takes otherwise -> work/mod/cube_rules_report.md (docs/median-rules-audit.md)
  strings_check.py   string keys of the migrated tables (--rewritten) + the text audit (tools/text_audit.py: key names, placeholders,
                     empty names, `@key`s in the layouts fail the build)
  merge_string_overrides.py  skill_tab_titles.json (skill_tree_art.py) -> mxl2012/overrides.json; runs after the writer, then
                     strings_check.py again
  art_fix.py         missile CelFiles and overlay Filenames that exist nowhere -> the closest existing art (both banks)
  own_tokens.py tables  own monster tokens (Slayer e9 -> KS): the Code of the split rows (docs/legacy-graphics.md section 6)
  gfx_placeholders.py  D2R graphics for Median-only monsters (until the art port) + hd/character/monsters.json
  art_provenance.py  Median's missile/overlay/monster DCCs matched to D2R's own by image (cache: work/art_provenance)
  hd_monsters.py build --out work/mod/data   donor, scale and colour per monster token (HD units) -> hd/character
  hd_translvl.py build  per-TransLvl colours: the classic palshift.dat level shifts D2R's HD units lack, as variant table
                     entries (docs/hd-monsters.md section 8)
  animdata_merge.py  merge Median animation data into D2R's animdata
  hd_skill_anims.py  HD skill animation data for Median skills (D2R's player state machines: read once from the CASC of
                     MXL_SLOT 2|3 and cached in work/d2r-cache when the baseline extraction lacks them)
  missile_hd.py      HD models for Median's missiles (by CelFile) -> hd/missiles/missiles.json
  missile_looks.py   after effects_hd: rows that fly get a model vanilla uses on rows that travel, rows that stay one that loops, rows with no picture one that draws
  missile_release.py after skill_looks: rows another missile makes (not the caster) get their model without D2R's glide from the hand
  skill_looks.py     every skill's chain (missiles, overlays, states) walked in HD: overlays with no picture get the closest D2R overlay that draws; report of every skill;
                     --check fails a skill that shows something in legacy and nothing in HD (docs/hd-effects.md section 11)
  witch_effects.py rows adds private legacy overlay/state copies for the Witch before effects_hd.py.
  effects_classic.py rows (before effects_hd) + build (after missile_release): the skills of data/hd-effects-classic.json
                     drawn in HD by Median's own classic animation as a particle flipbook with the row's light
                     (docs/hd-effects-classic.md); `rows` adds their private copies of shared missiles.txt rows
  effects_hd.py      every Median missile/overlay row -> exact D2R HD effect, scaled variant or closest stand-in; a
                     recoloured vanilla effect gets a gradient tint (tools/hd_recolour.py, D2R vfx from the shared cache)
                     (also refreshes the committed data/hd-effects-map.tsv); build_effects.py --check-only checks the result
  hd_icons.py baseline + build   skill icon sheets (the shared one from shared_icons.json, + its classic DC6), HD item
                     pictures + hd/items/*.json, both icon checks
                     (MXL2012_HD_OUT=work/mod; the baseline copy is work/d2r-baseline)
  hd_ui.py baseline + build      skill tree pages (the mod's own page art), inventory / cube panels, layouts, ui_check
                     (MXL2012_UI_OUT=work/mod; writes skill_tab_titles.json for merge_string_overrides.py)
  pet_icons.py build  the HD pet icon row's names staggered (hireablespanelhd.json); own pet icons per pettype when
                     tools/data/pet_icons.json is enabled (bug #514, docs/hd-icons.md "Pet icons")
  maps_hd.py build work/mod/data   HD scenes for the maps D2R lacks + Median's tiles with the .ds1 monster ids renumbered
  walls_hd.py build work/mod/data  wall scenes of D2R's own wall models for Median's 17 own maps (docs/maps-hd.md
                     "Walls"; D2R's scenes come from the shared cache, MXL_SLOT=2..5 fills it once)
  sprite_scene.py build --list tools/data/sprite_walls.json  the listed maps' upright tiles from Median's classic art (none
                     listed: nothing)
  sprite_scene.py build --list tools/data/sprite_classic.json --classic  the listed maps all-classic (Median's floors, walls
                     and roofs, black ground, the map's light tuned against classic; docs/maps-hd.md "Classic maps");
                     MXL2012_SPRITE_ALBEDO=DIR gives upscaled atlases (--albedo)
  legacy_art.py      Median's classic (legacy-mode, Alt+G) art files -> work/mod/data/global (docs/legacy-graphics.md)
  invtabs_tables.py build, invtabs_hdart.py build, invtabs_art.py build, invtabs_legacy.py button
                     (charm inventory `invtabs`, after legacy_art.py: the classic panel reuses its tiles) the Inventory Tabs
                     plugin's data: tab type tables, the HD grid cells, the classic panel / tab / button art, and the Charms
                     button in the two classic inventory layouts (docs/invtabs.md "Build wiring")
  ds1_paths.py build  Median's edits of D2R's own maps (.ds1 at a path D2R's CASC has, which D2R would read instead)
                     moved to data/global/tiles/mxl2012/..., their lvlprest cells and HD scenes along (bug #525)
  sounds_port.py     Median's own sounds (the sounds.txt rows on Median-only audio, taunt/*.wav) -> .flac in
                     work/mod/data/global/sfx, their rows' FileName / Channel (both banks; docs/tables-status.md "sounds")
  rotw_stash_legacy.py build  classic layout + art of D2R's RotW Gems / Materials / Runes stash pages, down-rendered from
                     D2R's HD art (docs/legacy-graphics.md section 9); into the mod by default (owner, 2026-10-31);
                     MXL2012_ROTW_LEGACY=0 stages it in work/rotw_stash_legacy instead
  median_tabs.py apply  the stash's MEDIAN / ORBS tabs and the Materials tab's Median page (docs/median-stash-tab.md): 7 tabs in
                     both stash layouts, the slots, the pages' art; needs the plugin part medtab
  pad_ui.py build     the gamepad UI's inventory (Median's 10 x 6, Send to stash) and stash (7 tabs, Median's pages) from the
                     finished PC layouts (docs/controller-support.md)
  sheet_resists.py build  Magic and Physical Resistance rows on the character sheet (PC HD, legacy, gamepad layouts,
                     the HD background, the classic sheet's boxes; plugin part sheetres fills them; docs/hd-ui.md)
  statbook.py book    the Stat Book's book file (pages and All Stats with the built itemstatcost's ids; docs/statbook.md)
  statbook_layout.py build  the Stat Book's folder tabs, page lines and All Stats in the HD sheet layouts (PC, gamepad) and
                     their art from D2R's HD sprites (widget names: docs/statbook-layout.md)
  statbook_legacy.py build  the same book in the legacy sheet layout (wider, a tab strip on top), the classic side panel and
                     their DC6 art from the sheet's classic art and D2R's sprites (docs/statbook-layout.md "Legacy")
  legacy_fonts.py    the clearer classic Latin fonts in data/local/font/latin/clear/ for the in-game setting (plugin part
                     clearfonts), from the local repack archive (MXL2012_LEGACY_FONT_ARCHIVE, default under
                     <MXL2012_RUNS>/extract-merged; MXL2012_LEGACY_FONTS=0 leaves them out); stock dialogue/chat pairs
                     retained; checks classic line-height divisors (docs/legacy-font-research.md)
  m3d_ship.py build  the approved 3D monsters and their authored art (tools/data/m3d_ship.json) from the art store, with their
                     monsters.json and model_lod_desc.bin entries (MXL_ART_STORE; MXL2012_M3D=0 leaves them out)
  witch_effects.py build points the pounce missile row at the authored HD nova from m3d_ship.
  merge_string_overrides.py, strings_check.py   as above, after the writers
  validate.py        D2R schema checks        -> work/mod/validate_report.md

The plugin is built separately: tools/build_plugin.ps1 [-Sdk DIR] [-Release] [-Tests].

(missile_art.py, Median's own missile/overlay animations as HD flipbook effects, is run by hand.)

Before the steps it checks that assets/ (Median XL 2012's files, HD art) is the pack pinned in assets.lock (tools/asset_pack.py):
a missing or different assets/ stops the build (exit 2) and says how to fetch it; a missing one is fetched here when a local
source is given (MXL_ASSETS), when the build PC's pack folder <MXL2012_RUNS>/assetpack/pack has the pinned pack (assets/ becomes
a junction to its unpacked tree, or a copy of the pack), or with --fetch-assets (download); an existing but different one is
never replaced by the build.
MXL_SKIP_ASSET_CHECK=1 builds with a modified assets/ (a pack in the making), with a warning. While no assets.lock exists yet
(no pack published) the check is skipped with a note.

The data tools read D2R's own tables from a game slot's folder (tools/d2r_game.py: MXL_SLOT=1..5, prefer 2 to 5).

A fresh worktree: `py -3 tools/lane_setup.py` first (docs/setup.md, "New worktree"). It writes the git-ignored .mxl-local.json
(tools/localconfig.py) with the defaults below, so no variable has to be set by hand; build.py stops before running anything when
the D2R extraction or the Median tables are missing.

Where the data comes from (env, defaults for the build PC): MXL2012_SRC = the pure v005 MPQ's data/global/excel (default: that of
tools/fxpaths.py's Median tree, i.e. assets/median from the asset pack, else <MXL2012_RUNS>/extract-mpq; the .tbl files are read
from its sibling data/local/lng/eng), MXL_D2R_EXTRACT = D2R 93847's extraction
(casc_extract.py output). --data-only stops after validate.py (skips the art / HD steps and the asset check).

Where Median's files come from for the art steps: tools/fxpaths.py (MXL_EXTRACT > assets/median > <MXL2012_RUNS>/extract-mpq);
the D2R baseline: MXL_D2R_EXTRACT (> extract/d2r/93847 > the machine's extract_dir, read-only). Nothing is written into either.

--keep-going: a failing art step is reported and the build goes on; the summary lists the failed steps and the exit code
is 1. A failing data step always stops the build (the art steps need its tables).
Each step's whole output is in work/build-logs/<n>-<step>.log.

The charm inventory (tools/charm_inventory.py: `charminv` = Dimentio's CharmInv, `invtabs` = our Inventory Tabs plugin) decides
a few steps, because only one plugin can own the custom player page: `charminv` runs charm_inv.py and none of the invtabs steps
(so the classic inventory has no Charms button, which would open nothing); `invtabs` runs the invtabs steps and not
charm_inv.py. Default: charm_inventory.CHARM_INVENTORY; --charm-inventory NAME (or MXL2012_CHARM_INVENTORY) for one build.
package_release.py refuses data built for the other one.

Usage: python tools/build.py [--fetch-assets] [--data-only] [--keep-going] [--charm-inventory charminv|invtabs]
       (exit code = validate.py's: 1 if there are errors)
"""
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import fxpaths  # noqa: E402
import localconfig  # noqa: E402  (.mxl-local.json defaults: written by tools/lane_setup.py; every step inherits them)
import charm_inventory  # noqa: E402  (the one switch between CharmInv and invtabs)
SRC = Path(os.environ.get("MXL2012_SRC") or fxpaths.MXL_EXCEL)
D2R_EXTRACT = Path(os.environ.get("MXL_D2R_EXTRACT") or fxpaths.D2R)
MOD = ROOT / "work" / "mod"
DATA_STEPS = [["mxl2012_prep.py", "--src", str(SRC)],
              ["tbl2json.py", "--tbl-dir", str(SRC.parent.parent / "local" / "lng" / "eng"),
               "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng"), "--excel-dir", str(ROOT / "work" / "named")],
              ["txt_migrate.py"],
              ["secret_items.py", "apply", "--mod", str(MOD)],
              ["d2r_adds.py", "--mod", str(ROOT / "work" / "mod"), "--d2r", str(D2R_EXTRACT)],
              ["shrine_colours.py", "tables", str(MOD / "data")],
              ["elixir_colours.py", "tables", str(MOD / "data")],
              ["shrine_lines.py", "apply", str(MOD / "data"), "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng")],
              ["chronicle.py", "--mod", str(ROOT / "work" / "mod"), "--d2r", str(D2R_EXTRACT)],
              ["warlock_scale.py", "apply", "--mod", str(ROOT / "work" / "mod")],
              ["charm_inv.py", "apply", "--mod", str(MOD)],  # CharmInv's tables: Median's charm types (CHARMINV_STEP below)
              ["stash_retire_data.py"],  # bounded reader widths for the old stash-page cleanup
              ["string_gaps.py", "apply", "--excel-dir", str(ROOT / "work" / "mod" / "data" / "global" / "excel"),
               "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng")],
              ["level_entries.py", "apply", "--mod", str(MOD), "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng")],
              ["shared_icons.py", "tables", "--d2r", str(D2R_EXTRACT)],
              ["objstr.py", "--mod", str(SRC), "--tiles", str(SRC.parent / "tiles")],
              # The same automap rows in both edition banks, with a shared cel plan for Median's own wall tiles. The
              # plan (cells, rows) is read by automap_art.py below (and by automap_void.py, off since 0.1.29)
              ["automap_rows.py", str(MOD / "data" / "global" / "excel" / "automap.txt"), "--d2r", str(D2R_EXTRACT),
               "--both-banks", "--plan", str(MOD / "automap_plan.json")],
              ["cube_rules_check.py", "--src", str(SRC)],
              ["strings_check.py", "--excel-dir", str(ROOT / "work" / "mod" / "data" / "global" / "excel"), "--rewritten", "--warn-missing",
               "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng")]]
STRING_MERGE = [["merge_string_overrides.py"], DATA_STEPS[-1]]
# after the last override merge: every level's red "Entering ..." banner reads its Median name (bug #612)
LEVEL_ENTRY_CHECK = ["level_entries.py", "check", "--mod", str(MOD), "--d2r-lng", str(D2R_EXTRACT / "data" / "local" / "lng")]
# The hand-built maps drawn as flat HD maps (tools/maps_flat.py, docs/maps-hd-method.md "Flat maps"): each built in place
# from the scene walls_cache.py wrote, its painted models added to the mod's model_lod_desc.bin
FLAT_MAPS = ("expansion/ghetto/cypherpunk", "expansion/morework/epicwhiners", "expansion/dystopic/desertpeak",
             "expansion/glados/glados", "expansion/neonmile/downtown", "expansion/redsquare/moskvich",
             "expansion/voodoo/macumba", "expansion/terror/borgir", "expansion/zakarum/charismatic")
FLAT_STEPS = [["maps_flat.py", "--lod-base", str(MOD / "data" / "hd" / "model_lod_desc.bin"), "build", m.rsplit("/", 1)[1],
               str(MOD / "data" / "hd" / "env" / "preset" / (m + ".json")), str(MOD / "data")] for m in FLAT_MAPS]
# [script, args..., {env}]: a trailing dict is extra environment for that step
ART_STEPS = [["art_fix.py"], ["own_tokens.py", "tables"], ["gfx_placeholders.py"], ["art_provenance.py"],
             ["hd_monsters.py", "build", "--d2r", str(D2R_EXTRACT), "--out", str(MOD / "data")],
             ["hd_translvl.py", "build", "--d2r", str(D2R_EXTRACT)],
             ["witch_effects.py", "rows", str(MOD / "data")],  # private classic rows for the Witch's HD flipbooks
             ["effects_classic.py", "rows"],  # before effects_hd: the private rows of data/hd-effects-classic.json exist for every later step
             ["animdata_merge.py"], ["hd_skill_anims.py"], ["missile_hd.py"], ["effects_hd.py"], ["missile_looks.py"], ["skill_looks.py"], ["missile_release.py"],
             ["effects_classic.py", "build"],  # after missile_release: those rows drawn by their classic animation, whatever the steps above chose
             ["build_effects.py", "--check-only"],
             ["hd_icons.py", "baseline", str(D2R_EXTRACT)], ["hd_icons.py", "build", {"MXL2012_HD_OUT": str(MOD)}],
             ["hd_ui.py", "baseline", str(D2R_EXTRACT)], ["hd_ui.py", "build", {"MXL2012_UI_OUT": str(MOD)}],
             ["pet_icons.py", "build", "--mod", str(MOD)],
             ["menu_credit.py"],
             ["maps_hd.py", "build", str(MOD / "data"), "--d2r", str(D2R_EXTRACT), "--out", str(MOD / "maps_hd")],
             ["walls_cache.py", "build", str(MOD / "data"), "--d2r", str(D2R_EXTRACT)],  # after maps_hd: replaces its 17 minimal scenes
             *FLAT_STEPS,  # after walls_cache: its scenes are the flat build's input
             # sprite walls for the maps on sprite_walls.json (none by default: the step does nothing then), merged into their scenes
             ["sprite_scene.py", "build", "--list", str(ROOT / "tools" / "data" / "sprite_walls.json"), str(MOD / "data")],
             # the maps on sprite_classic.json all-classic (sprite_scene --classic: Median's own art, black ground, the map's
             # light tuned against classic); a map not listed keeps its scene. MXL2012_SPRITE_ALBEDO=DIR: upscaled atlases
             ["sprite_scene.py", "build", "--list", str(ROOT / "tools" / "data" / "sprite_classic.json"), "--classic", str(MOD / "data"),
              *(["--albedo", os.environ["MXL2012_SPRITE_ALBEDO"]] if os.environ.get("MXL2012_SPRITE_ALBEDO") else [])],
             ["legacy_art.py", "build", "--d2r", str(D2R_EXTRACT), "--out", str(MOD / "data")],  # after the tiles: it checks them
             ["shrine_colours.py", "art", str(MOD / "data")],  # needs HD jbscross; preserve the ground/drop art
             ["elixir_colours.py", "art", str(MOD / "data")],
             # the automap: brighter legacy cels for automap_rows.py's rows (after the tile and scene writers above)
             ["automap_art.py", "build", str(MOD / "data"), "--d2r", str(D2R_EXTRACT),
              "--objects", str(MOD / "data" / "global" / "excel" / "objects.txt"), "--plan", str(MOD / "automap_plan.json")],
             # automap_void.py (walls no player reaches moved to tile keys without a row) is OFF since 0.1.29 (owner,
             # 2026-11-22): its tile copies crash legacy graphics after several Median areas in one session (BC_ASSERT
             # n < m_size, n 29423, m_size 2048; lane rel0129, /d2work/mxl2012-runs/rel0129/REPORT.md). Back in once fixed:
             # ["automap_void.py", "build", str(MOD / "data"), "--plan", str(MOD / "automap_plan.json")],
             ["ds1_paths.py", "build", "--mod", str(MOD / "data"), "--d2r", str(D2R_EXTRACT)],  # after every tile / scene writer
             ["sounds_port.py", "build", "--d2r", str(D2R_EXTRACT), "--mod", str(MOD / "data")],
             # after legacy_art: its item pictures. In the mod by default (owner, 2026-10-31): the plugin's rotwstash part keeps
             # it from crashing without RotW (docs/legacy-graphics.md 9.6). MXL2012_ROTW_LEGACY=0 stages it outside the mod
             ["rotw_stash_legacy.py", "build", "--d2r", str(D2R_EXTRACT), "--mod", str(MOD / "data"), "--out",
              str(MOD / "data" if os.environ.get("MXL2012_ROTW_LEGACY", "1") != "0" else ROOT / "work" / "rotw_stash_legacy" / "data")],
             # after rotw_stash_legacy: the 7 stash tabs and the Median pages into both stash layouts (they need the plugin's medtab)
             ["median_tabs.py", "apply", str(MOD / "data")],
             # after median_tabs: the gamepad UI's inventory and stash from the finished PC layouts (bugs #556, #557)
             ["pad_ui.py", "build", str(MOD / "data")],
             # after legacy_art: the character sheet's Magic / Physical Resistance rows (layouts, HD background, invchar6.dc6 set 0)
             ["sheet_resists.py", "build", "--d2r", str(D2R_EXTRACT), "--mod", str(MOD / "data")],
             # the Stat Book's pages and All Stats list for the built itemstatcost (plugin statbook reads it from the mod)
             ["statbook.py", "book", "--isc", str(MOD / "data" / "global" / "excel" / "itemstatcost.txt"),
              "--out", str(MOD / "data" / "statbook" / "statbook.txt")],
             # after statbook.py book: the Stat Book's tabs, pages and All Stats in the sheet layouts, and their art
             ["statbook_layout.py", "build", "--d2r", str(D2R_EXTRACT), "--mod", str(MOD / "data")],
             # after statbook_layout.py: the same book in the legacy sheet layout and the classic side panel (DC6 art)
             ["statbook_legacy.py", "build", "--d2r", str(D2R_EXTRACT), "--mod", str(MOD / "data")],
             ["legacy_fonts.py", "--mod", str(MOD)],  # the clear set beside the stock names; unsafe dialogue/chat pairs excluded
             # last of the art: the approved 3D monsters (tools/data/m3d_ship.json, files from the art store) with their
             # monsters.json and model_lod_desc.bin entries, after every writer of those two files; MXL2012_M3D=0 leaves them out
             ["m3d_ship.py", "build", str(MOD / "data")],
             ["witch_effects.py", "build", str(MOD / "data")]]  # point the pounce lookup at the shipped nova
# The steps that depend on the charm inventory (tools/charm_inventory.py). DATA_STEPS / ART_STEPS above are the `charminv` build.
CHARMINV_STEP = ["charm_inv.py", "apply", "--mod", str(MOD)]
INVTABS_STEPS = [["invtabs_tables.py", "build", "--out", str(MOD)],  # tabs.txt, types_<tab>.txt from invtabs/invtabs.toml
                 ["invtabs_hdart.py", "build", "--out", str(MOD / "data")],  # the HD grid cells, from D2R's stash panel
                 ["invtabs_art.py", "build", "--d2r", str(D2R_EXTRACT), "--out", str(MOD / "data")],  # classic panel, tab, button
                 # the classic inventory's Charms button into the two layouts hd_ui.py wrote (checked: once each, never in HD)
                 ["invtabs_legacy.py", "button", "--out", str(MOD / "data")]]
INVTABS_AFTER = "legacy_art.py"  # the classic panel art reuses Median's classic tiles, which that step writes and checks


def steps_for(charm_inv: str, data_only: bool = False) -> list:
    """The build's steps for a charm inventory: `charminv` is the lists above as they are; `invtabs` leaves out CharmInv's
    tables and adds the invtabs steps after legacy_art.py."""
    data, art = list(DATA_STEPS), list(ART_STEPS)
    if charm_inv == "invtabs":
        data.remove(CHARMINV_STEP)
        at = next(i for i, s in enumerate(art) if s[0] == INVTABS_AFTER) + 1
        art[at:at] = INVTABS_STEPS
    elif charm_inv != "charminv":
        raise SystemExit(f"charm inventory {charm_inv!r}: one of {', '.join(charm_inventory.CHARM_INVENTORIES)}")
    if data_only:
        return [*data, STRING_MERGE[0], LEVEL_ENTRY_CHECK, ["devmenu_catalog.py"], ["wikipanel_export.py"], ["validate.py"]]
    return [*data, *art, *STRING_MERGE, LEVEL_ENTRY_CHECK, ["devmenu_catalog.py"], ["wikipanel_export.py"], ["validate.py"]]


STEPS = steps_for("charminv")
LOGS = ROOT / "work" / "build-logs"


def run(step: list, n: int = 0) -> int:
    env = dict(os.environ, PYTHONIOENCODING="utf-8")  # the steps' output is read as UTF-8 whatever the console's code page
    if step and isinstance(step[-1], dict):
        env.update(step[-1])
        step = step[:-1]
    script = ROOT / "tools" / step[0]
    if not script.exists():
        print(f"== {' '.join(step)}: skipped (tools/{step[0]} is not in this repository yet)", flush=True)
        return 0
    print(f"== {' '.join(step)}", flush=True)
    r = subprocess.run([sys.executable, str(script), *step[1:]], cwd=ROOT, env=env,
                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    sub = f"-{step[1]}" if len(step) > 1 and step[1].isalpha() else ""
    LOGS.mkdir(parents=True, exist_ok=True)
    (LOGS / f"{n:02d}-{Path(step[0]).stem}{sub}.log").write_text(r.stdout, encoding="utf-8")
    print("\n".join(f"   {line}" for line in r.stdout.strip().splitlines()[-4:]))
    return r.returncode


def ensure_assets(download: bool) -> int:
    """0 when assets/ is the pinned pack; otherwise fetch it if allowed, else say what to do. Never builds without it."""
    sys.path.insert(0, str(ROOT / "tools"))
    import asset_pack
    if not asset_pack.LOCK.exists():
        print("== assets.lock does not exist yet (no asset pack published): asset check skipped", flush=True)
        return 0
    ok, why = asset_pack.assets_ok()
    if ok:
        print(f"== assets/: {why}", flush=True)
        return 0
    if os.environ.get("MXL_SKIP_ASSET_CHECK") == "1":
        print(f"WARNING: assets/ does not match assets.lock ({why}); building anyway because MXL_SKIP_ASSET_CHECK=1", flush=True)
        return 0
    print(f"== assets/ is not the pack pinned in assets.lock: {why}", flush=True)
    present = asset_pack.ASSETS.exists() or asset_pack.is_link(asset_pack.ASSETS)
    local = asset_pack.local_source(asset_pack.read_lock(), prefer_tree=True)
    if (os.environ.get("MXL_ASSETS") or download or local) and not present:
        if asset_pack.main(["fetch", "--link"] if local and not os.environ.get("MXL_ASSETS") else ["fetch"]) == 0:
            return 0
    else:
        hint = ("assets/ exists, so add --force to replace it (changes in it are lost)." if present
                else "or run `tools/build.py --fetch-assets` to download it now.")
        print("   fetch it:  py -3 tools/asset_pack.py fetch              (downloads the pack named in assets.lock)")
        print("              py -3 tools/asset_pack.py fetch --from PATH   (a local pack file, folder or unpacked tree; or set MXL_ASSETS)")
        print(f"   {hint} docs/setup.md has the details.")
    return 2


def preflight() -> None:
    """The inputs every step needs, checked before anything is deleted or run: a missing one used to show up as a step that
    silently wrote nothing."""
    localconfig.require_d2r_extract(D2R_EXTRACT, "build")
    if not (SRC / "skills.txt").exists():
        raise SystemExit(f"build: Median XL 2012's extracted tables are not at {SRC} (MXL2012_SRC); {localconfig.SETUP_HINT}")


def charm_inventory_arg(argv: list) -> str:
    """--charm-inventory NAME / --charm-inventory=NAME from the command line, else the environment, else the default."""
    value = None
    for i, a in enumerate(argv):
        if a == "--charm-inventory":
            if i + 1 >= len(argv):
                raise SystemExit("--charm-inventory needs a name: " + ", ".join(charm_inventory.CHARM_INVENTORIES))
            value = argv[i + 1]
        elif a.startswith("--charm-inventory="):
            value = a.split("=", 1)[1]
    return charm_inventory.chosen(value)


def main() -> int:
    sys.stdout.reconfigure(errors="replace")  # a console code page (cp932, cp1252) without some of the steps' characters
    data_only = "--data-only" in sys.argv[1:]
    charm_inv = charm_inventory_arg(sys.argv[1:])  # before anything is deleted
    preflight()
    keep_going = "--keep-going" in sys.argv[1:]
    rc = 0 if data_only else ensure_assets("--fetch-assets" in sys.argv[1:])
    if rc:
        return rc
    for d in (MOD, LOGS):
        shutil.rmtree(d, ignore_errors=True)
    rc = 0
    failed = []
    steps = steps_for(charm_inv, data_only)
    print(f"== charm inventory: {charm_inv}", flush=True)
    for n, step in enumerate(steps, 1):
        rc = run(step, n)
        if rc and step[0] != "validate.py":
            if not keep_going or step in DATA_STEPS:  # the art steps need the migrated tables
                print(f"step failed ({rc}); its output: {LOGS}")
                return rc
            print(f"   step FAILED ({rc}); going on (--keep-going)")
            failed.append(" ".join(a for a in step if isinstance(a, str)))
    if failed:
        print(f"== {len(failed)} step(s) failed (logs in {LOGS}):")
        for f in failed:
            print(f"   {f}")
        return rc or 1
    return rc


if __name__ == "__main__":
    sys.exit(main())
