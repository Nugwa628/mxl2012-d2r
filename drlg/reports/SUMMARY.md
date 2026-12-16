# DRLG parity run: level parity across all levels, 64 seeds, 3 difficulties (F17 rerun)

Node m2-f17 (DRLG P1 hotfix F16, F17, F18, F19, F22; F17 fallback added), full rerun of the m2-f16 sweep against the pinned commits `d2-server@9a36852` and `d2r-engine@f7748cd`. Server snapshot from `d2-server-drlg` example `drlg_snapshot` (profile fast); engine snapshot from `d2r-map` example `drlg_snapshot` (profile iter), both built from clean trees at the pinned commits. `git diff 60a86f6..9a36852 -- crates/d2-server-drlg` is empty, so the server snapshot code is the F16 one, and the fresh server dumps of both sweeps are byte-identical to the F16 server dumps (`cmp`). Comparator: `tools/drlg/drlg_parity.py`, unchanged. Headless, no game, no GPU. Raw JSONL stays outside the repo.

Seeds `1..64`, difficulties `0..2`, levels `all` (137 levels in the dump; level 0 Null yields no snapshot rows). Per-level tables: `mod_parity_64x3.tsv` (primary sweep, `--data-profile d2r34-extended` with the mod package), `vanilla_parity_8x3.tsv` (reference sweep, `--data-profile d2r34-vanilla`, seeds `1..8`). Both tables were written by `drlg_parity.py` running the two pinned binaries with identical arguments (live mode, `--save-server-jsonl` and `--save-engine-jsonl` for the raw dumps).

## Headline counts: F16 run (before) and F17 run (after)

| sweep | tuples | ok | mismatch | skipped | error |
|---|---|---|---|---|---|
| mod, F16 run (`d2r-engine` 5db9e5b plus F16/F18/F19) | 26304 | 12310 | 13034 | 960 | 0 |
| mod, F17 run (`d2r-engine@f7748cd`) | 26304 | 13270 | 12074 | 960 | 0 |
| vanilla, F16 run | 3288 | 1702 | 1466 | 120 | 0 |
| vanilla, F17 run | 3288 | 1702 | 1466 | 120 | 0 |

The mod sweep gains exactly 960 ok tuples (5 levels x 192); every other row of `mod_parity_64x3.tsv` is unchanged. `vanilla_parity_8x3.tsv` is byte-identical to the F16 table: the fallback only applies where a DS1 header lacks a library the room's `lvltypes` list has, so the fallback has no effect on any vanilla level. Skipped: the town levels 1, 40, 75, 103, 109 on both sides by design (960 mod tuples, 120 vanilla tuples).

Levels that are `ok` in every tuple (non-town, mod sweep): 57 in the F16 run, **62** now (8-12, 14-16, 20, 25-27, 33, 37, 38, 45, 47-51, 54, 61, 65, 73, 74, 81-83, 85-100, 102, 108, 113-116, 118, 119, 124, 126-132, 136); the five new ones are 65, 95, 98, 126, 127. Partly ok (unchanged, 22): 4-6, 39, 55-58, 62, 63, 66-72, 101, 104-106, 121. Never ok: 48 (was 53).

## Finding status

| finding | status | what it was |
|---|---|---|
| F16 (23 levels `error`, 4347 mod tuples) | resolved, both sides `ok` on all 23 levels | see below |
| F18 (room flags, levels 35 and 36 warps) | resolved | flags: see F19; warps: single-room scan rule, see below |
| F19 (room flags `0x80000`, `0x800000`) | resolved | engine snapshot now derives both bits from `lvlprest.txt` |
| F17 (collision hash, missing `lvltypes` x `Dt1Mask` libraries) | missing-library cause resolved (5 remade levels now 192 of 192 ok); the remaining collision mismatches are baseline differences, documented below, F17 is not a claim of full collision parity | no harness bug; the rest is the engine static gate against the server seeded pick, see below |
| F22 (seed 0) | resolved | default seeds `1..64`; `error` rows from `ZeroSeed` are gone |

### F16: mod DS1 files

Two separate causes, not one:

1. Server (`missing archive member <mod> DS1`): the server snapshot example opened the mod folder only as a table override directory, which serves text tables. Every other member (DS1, DT1) came from the retail archive only, so a mod DS1 was "missing" and a mod DS1 with a retail namesake was read from retail instead. The example now mounts the package's asset overlays through `init_server_mods` (a folder holding `mod.toml` is linked into a private staging folder first), the same path the server uses. The DS1EDIT marker was never the server's problem: the server skips DS1 dependency names without reading them.
2. Engine (`collision gate: tile file DS1EDIT_...`): DS1 header tile file lists of 24 mod DS1 files carry editor metadata as fake entries. The markers are `DS1EDIT_WRKSPC_TILE_X`, `DS1EDIT_WRKSPC_TILE_Y`, `DS1EDIT_WRKSPC_ZOOM`, `DS1EDIT_VERSION` and `DS1EDIT_SAVE_COUNT` (not only `DS1EDIT_WRKSPC_*`). The engine had two copies of the header walk (`floors.rs`, `collision.rs`); both now call one reader in `ds1.rs` that skips every entry starting with `DS1EDIT_` (ASCII case-insensitive).

Tests: `ds1::tests` (markers skipped in any case, look-alike names kept, unterminated name), `collision::source_identity_tests::ds1_editor_markers_are_not_tile_files` (a v18 DS1 through `CollisionReader`), and server `named_loader_accepts_a_ds1_whose_header_lists_editor_markers`.

The 23 levels (13-16, 18, 33, 39, 50, 59, 60, 64, 65, 73, 84, 90, 95, 96, 98, 108, 116, 125-127) are `status ok` on both sides in all 192 tuples each. In the F16 run, 10 of them were fully `ok` (14, 15, 16, 33, 50, 73, 90, 96, 108, 116), 39 was ok in 81 of 192 tuples, and 12 (13, 18, 59, 60, 64, 65, 84, 95, 98, 125, 126, 127) had a collision mismatch in every tuple. After F17, 15 are fully `ok` (the 10 plus 65, 95, 98, 126, 127), and 7 still have a collision mismatch in every tuple (13, 18, 59, 60, 64, 84, 125, see F17 below).

### F19 and F18: room flags and level 35, 36 warps

Engine `drlg_snapshot` ORs `lvlprest.txt` `Outdoors != 0` into `0x80000` and `Populate == 0` into `0x800000` on every room of a preset piece (columns read in `outdoor_official.rs`, `PrestRow.outdoors` and `.populate`). No tuple has a flags-only difference left (every remaining room difference is on levels 7, 107 and 133).

Levels 35 and 36 (and 47, 92): the up and down stair rooms of a maze instance carry warp bits that the engine misses. Cause: for a single-room instance (one DRLG room over the whole DS1) the server collects every scanned warp or waypoint cell of the DS1 into the instance's only room, while the engine looked up cell (0, 0) only, so a stair cell at tile x or y of 8 or more was lost (`warps.rs`, `scanned_bits`, unit test `a_single_room_instance_takes_the_scanned_bits_of_every_cell`). Levels 47 and 92 are fully `ok` now, 35 and 36 have no warp or flag difference left.

### F17: collision hash

Cause fixed: the engine collision gate of a preset piece took its DT1 list from the DS1 header only, while the server takes it from `lvltypes` by the preset's `Dt1Mask`. A wall or floor record whose tile lives in a mask library the header does not list had no candidate, stayed unknown and was counted blocked, where the server walks. `d2r-engine@f7748cd` (`d2r-map: append lvltypes Dt1Mask libraries in preset collision lookup (F17)`, unit test `preset_collision_takes_the_dt1_list_of_lvltypes_by_dt1_mask`) appends the mask libraries the header lacks (`CollisionTables::preset_libs`). The earlier trace on level 13 (header lists two libraries, the room mask selects eight, wall record type 2, style 6, sequence 9 had no candidate) is the case it covers.

Result on the mod sweep, F16 run vs this run:

| | F16 run | F17 run |
|---|---|---|
| tuples with a collision mismatch | 12872 | 11912 |
| of them collision-only | 12266 | 11306 |
| by generator: maze, outdoor, preset | 5597, 4422, 2853 | 5597, 4422, 1893 |
| levels with a collision mismatch | 75 | 70 |
| levels fully ok | 57 | 62 |

The 960 tuples that left the list are exactly levels 65, 95, 98, 126, 127 (Act 2 Sewer 2 A, Act 3 Temple 2, Act 3 Temple 5, Act 5 Hell 2, Act 5 Hell 3), all 192 of 192 tuples ok on rooms, warps, flags and collision. The maze and outdoor counts did not move, and the vanilla sweep is identical (1445 collision tuples over 68 levels, 1370 collision-only).

Remaining collision mismatches and why they stay (baseline differences, not a missing library):

- Working explanation (from the gate code and the counts below, not yet diffed per sub-tile): the engine gate is static. A record whose tile has several DT1 candidates (a variant-dependent tile, no `specialTilePicks` or `variantTilePicks1150` pick for it) keeps its 25 sub-tiles unknown, and the snapshot counts unknown as blocked. The server resolves a variant for the same tile and takes that variant's flags. The two would disagree on the sub-tiles where the candidates carry different flags, so the hash differs although rect, rooms and warps agree. This holds in the maze generator (all 5597 maze collision-mismatch tuples have `x_unknown > 0`) and in outdoor and preset pieces.
- `d2-server` is unaffected: `d2-server-drlg` is identical between the F16 commit and `9a36852`, the server dumps are byte-identical to the F16 dumps, and the F17 change is engine-only, so it changes only the engine side of this comparison. The server is the baseline here; a remaining mismatch is the engine closing cells the server walks, not a change in the server collision.
- Not traced per sub-tile: this run measured the walkable counts of seed 1, difficulty 0, only. Server walkable minus engine walkable on the seven levels that still mismatch in every tuple (all remade DS1 levels except 64):

| level | server walkable | engine walkable | difference | engine unknown |
|---|---|---|---|---|
| 13 Cave 2 Treasure | 113785 | 113752 | 33 | 224976 |
| 18 Crypt 1 A | 674511 | 674396 | 115 | 680285 |
| 59 Tomb 1 Treasure | 157457 | 157418 | 39 | 108313 |
| 60 Tomb 2 Treasure | 65732 | 65719 | 13 | 3238 |
| 64 Lair 1 Treasure (not a remade DS1) | 6032 | 6026 | 6 | 1718 |
| 84 Spider 1 | 48624 | 48578 | 46 | 114 |
| 125 Hell 1 | 34167 | 33017 | 1150 | 65547 |

The server walks 6 to 1150 more sub-tiles than the engine on these levels, a small fraction of the covered area (under 0.1 percent on six of them, 1.2 percent on level 125), while the engine's unknown (closed) count is far larger on most of them, so most unknown cells agree with a blocked server cell. The sign (server never walks fewer) is consistent with the closed variant gate, but the sub-tile sets were not diffed in this run and level 125's 1150 is the one worth a per-sub-tile look. Running the engine with `D2R_AGREED_CELLS=0` (every variant-dependent tile closed) changes the hash on all seven and leaves them mismatching, so opening the agreed cells alone does not close them.

- Vanilla: the same four mod levels 18, 60, 64, 125 also mismatch in vanilla (24, 6, 24 and 24 of 24 tuples, cause not traced separately); 13, 59 and 84 match in vanilla (the mod uses new DS1 files there). Levels 126 and 127 mismatch in vanilla and match in the mod sweep now.
- The other collision levels (outdoor and desert 41-44, 46, 106, 111, 112, 117, 134, the small-difference levels 32, 34-36, 52, 53, 120, 137, and the mixed group 2-7, 19, 21-24, 28-31, 55-58, 62-72, 79, 80, 101, 121-123, 133, 135) are unchanged by F17 and keep the classes of the F16 report: engine unknown where the server walks (868 to 12723 sub-tiles per tuple on the outdoor group), 3 to 50 sub-tiles per tuple on the small group, tens to a few thousand in both directions on the mixed group. Not traced individually.

Status: F17 missing-library cause closed; the collision baseline difference (static gate vs seeded variant) stays open as a documented limit, 70 mod levels and 68 vanilla levels.

## Remaining non-collision mismatches (mod sweep, seeds 1..64, per tuple)

| level | tuples | difference |
|---|---|---|
| 7 Act 1 - Wilderness 6 | 192 | room geometry in all 192 tuples (24 rooms in the first one) and preset or variant differences in 93; also in vanilla |
| 17 Act 1 - Graveyard | 192 | one room's `preset_def`, `ds1` or `variant` differs (153 tuples) or the same plus collision (39); also in vanilla |
| 107 Act 4 - Lava 1 (River of Flame) | 192 | engine puts warp bit `0x20` on every room (walkable seam to level 108) and gives the warp at one room the destination 108; the server RoF builder sets neither; 183 tuples also differ in collision. Not touched here |
| 133 Act 5 - Pandemonium 1 | 192 | preset swaps (`crypts`, `crypts2`, `cryptw`) in all 192, room geometry in 41, warps in 18; also in vanilla |

No tuple differs in rect or `drlg_type`; no tuple is one-sided.

## Verification

F17 rerun (pinned `d2-server@9a36852`, `d2r-engine@f7748cd`, clean trees):

- Engine: `cargo build --profile iter -p d2r-map --example drlg_snapshot` from `d2r-engine` at f7748cd (own target dir). Server: `cargo build --profile fast -p d2-server-drlg --example drlg_snapshot` from the F16 worktree (`d2-server-drlg` identical to 9a36852: `git diff 60a86f6..9a36852 -- crates/d2-server-drlg` is empty), already up to date.
- Mod sweep: `drlg_parity.py --data-profile d2r34-extended --levels all --seeds 1..64 --diffs 0..2` with the mod package as `--mods-dir`; vanilla sweep: `--data-profile d2r34-vanilla --seeds 1..8 --diffs 0..2`. Both with `--save-server-jsonl` and `--save-engine-jsonl`; `error` is 0 in both.
- `cmp` of the fresh server dumps against the F16 server dumps: identical (mod and vanilla). `diff` of the vanilla table against the F16 table: identical. Mod table: 5 rows changed (65, 95, 98, 126, 127), all to 192 of 192 ok.
- Counts in this file come from `mod_parity_64x3.tsv` and from `drlg_parity.py` (`compare_dumps`) over the raw dumps; the walkable counts come from the `x_walkable` and `x_unknown` fields of the dumps, seed 1, difficulty 0.
- Tests of the F16 to F19 changes (kept from the F16 run): `cargo test --profile fast -p d2-server-drlg`: lib 112 passed, 52 ignored (the example's own tests: 9 passed). `cargo test --profile iter -p d2r-map --example drlg_snapshot`: 13 passed. `cargo test --profile iter -p d2r-map --lib`: 463 passed, 69 ignored (needs the installed game for 47 tests). `python3 -I -B -m unittest discover -s drlg -p 'test_*.py'`: 20 tests OK. These were not rerun for this report; the F17 unit test is in the engine commit.
- This folder is clean of the mod name, home and work-volume paths (grep); DS1 paths in older notes use the `<mod>` placeholder.
