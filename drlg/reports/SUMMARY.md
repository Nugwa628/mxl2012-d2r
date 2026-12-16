# DRLG parity run: level parity across all levels, 64 seeds, 3 difficulties (P1 hotfix rerun)

Node m2-f16 (DRLG P1 hotfix F16, F17, F18, F19, F22), rerun of the m2-24 sweep. Server snapshot from `d2-server-drlg` example `drlg_snapshot` (branch `m2/f16-ds1` off d2-server db0b048, profile fast); engine snapshot from `d2r-map` example `drlg_snapshot` (branch `m2/f16-ds1` off d2r-engine 5db9e5b, profile iter). Comparator: `tools/drlg/drlg_parity.py` (only the default `--seeds` changed). Headless, no game, no GPU. Raw JSONL stays outside the repo. The changes are uncommitted in the two worktrees.

Seeds `1..64`, difficulties `0..2`, levels `all` (137 levels in the dump; level 0 Null yields no snapshot rows). Per-level tables: `mod_parity_64x3.tsv` (primary sweep), `vanilla_parity_8x3.tsv` (reference sweep, seeds `1..8`). The server and engine dumps of the mod sweep came from the two binaries run side by side with the same arguments; the comparison and both tables come from `drlg_parity.py` in offline mode over those dumps.

## Headline counts: before and after

| sweep | tuples | ok | mismatch | skipped | error |
|---|---|---|---|---|---|
| mod, before (seeds 0..63) | 26304 | 6790 | 13811 | 960 | 4743 |
| mod, after (seeds 1..64) | 26304 | 12310 | 13034 | 960 | 0 |
| vanilla, before (seeds 0..7) | 3288 | 1068 | 1704 | 120 | 396 |
| vanilla, after (seeds 1..8) | 3288 | 1702 | 1466 | 120 | 0 |

Skipped: the town levels 1, 40, 75, 103, 109 on both sides by design (960 mod tuples, 120 vanilla tuples).

Levels that are `ok` in every tuple (non-town): 31 before, 57 after (8-12, 14-16, 20, 25-27, 33, 37, 38, 45, 47-51, 54, 61, 73, 74, 81-83, 85-94, 96, 97, 99, 100, 102, 108, 113-116, 118, 119, 124, 128-132, 136). Partly ok: 4-6, 39, 55-58, 62, 63, 66-72, 101, 104-106, 121. The other 53 levels never reach `ok`.

## Finding status

| finding | status | what it was |
|---|---|---|
| F16 (23 levels `error`, 4347 mod tuples) | resolved, both sides `ok` on all 23 levels | see below |
| F18 (room flags, levels 35 and 36 warps) | resolved | flags: see F19; warps: single-room scan rule, see below |
| F19 (room flags `0x80000`, `0x800000`) | resolved | engine snapshot now derives both bits from `lvlprest.txt` |
| F17 (collision hash, maze and preset) | partly explained, not resolved | no coordinate or coverage bug in the harness; the rest is engine static-gate behaviour, see below |
| F22 (seed 0) | resolved | default seeds `1..64`; `error` rows from `ZeroSeed` are gone |

### F16: mod DS1 files

Two separate causes, not one:

1. Server (`missing archive member <mod> DS1`): the server snapshot example opened the mod folder only as a table override directory, which serves text tables. Every other member (DS1, DT1) came from the retail archive only, so a mod DS1 was "missing" and a mod DS1 with a retail namesake was read from retail instead. The example now mounts the package's asset overlays through `init_server_mods` (a folder holding `mod.toml` is linked into a private staging folder first), the same path the server uses. The DS1EDIT marker was never the server's problem: the server skips DS1 dependency names without reading them.
2. Engine (`collision gate: tile file DS1EDIT_...`): DS1 header tile file lists of 24 mod DS1 files carry editor metadata as fake entries. The markers are `DS1EDIT_WRKSPC_TILE_X`, `DS1EDIT_WRKSPC_TILE_Y`, `DS1EDIT_WRKSPC_ZOOM`, `DS1EDIT_VERSION` and `DS1EDIT_SAVE_COUNT` (not only `DS1EDIT_WRKSPC_*`). The engine had two copies of the header walk (`floors.rs`, `collision.rs`); both now call one reader in `ds1.rs` that skips every entry starting with `DS1EDIT_` (ASCII case-insensitive).

Tests: `ds1::tests` (markers skipped in any case, look-alike names kept, unterminated name), `collision::source_identity_tests::ds1_editor_markers_are_not_tile_files` (a v18 DS1 through `CollisionReader`), and server `named_loader_accepts_a_ds1_whose_header_lists_editor_markers`.

The 23 levels (13-16, 18, 33, 39, 50, 59, 60, 64, 65, 73, 84, 90, 95, 96, 98, 108, 116, 125-127) are `status ok` on both sides in all 192 tuples each. Of them, 10 are fully `ok` (14, 15, 16, 33, 50, 73, 90, 96, 108, 116), 39 is ok in 81 of 192 tuples, and 12 (13, 18, 59, 60, 64, 65, 84, 95, 98, 125, 126, 127) have a collision mismatch in every tuple.

### F19 and F18: room flags and level 35, 36 warps

Engine `drlg_snapshot` ORs `lvlprest.txt` `Outdoors != 0` into `0x80000` and `Populate == 0` into `0x800000` on every room of a preset piece (columns read in `outdoor_official.rs`, `PrestRow.outdoors` and `.populate`). No tuple has a flags-only difference left (every remaining room difference is on levels 7, 107 and 133).

Levels 35 and 36 (and 47, 92): the up and down stair rooms of a maze instance carry warp bits that the engine misses. Cause: for a single-room instance (one DRLG room over the whole DS1) the server collects every scanned warp or waypoint cell of the DS1 into the instance's only room, while the engine looked up cell (0, 0) only, so a stair cell at tile x or y of 8 or more was lost (`warps.rs`, `scanned_bits`, unit test `a_single_room_instance_takes_the_scanned_bits_of_every_cell`). Levels 47 and 92 are fully `ok` now, 35 and 36 have no warp or flag difference left.

### F17: collision hash

- No harness bug found in the coordinate or coverage mapping: on every inspected level (all 75 collision levels, seed 1, difficulty 0) the rect, subtile origin and covered area agree, and the differing subtiles form small, localised sets rather than a shifted or scaled map (the gate origin of piece 0 is 0).
- The old reading "every maze mismatch had `x_unknown > 0`" still holds (5597 of 5597 maze tuples with a collision mismatch). It is a property of the engine static gate, not of the snapshot: the gate marks a subtile unknown where a record has no resolved tile (no DT1 candidate, or a variant-dependent tile without a resolved pick), and the snapshot counts unknown subtiles as blocked.
- 12872 tuples now have a collision mismatch (12266 of them collision-only): maze 5597, outdoor 4422, preset 2853, over 75 levels. 2304 of them are on the 12 levels that used to `error` (F16); the other levels were already collision mismatches before (10301 in the old seeds 1..63 sweep), so the F16 fixes did not change the collision picture there.

Residual collision classes (from a per-subtile diff of seed 1, difficulty 0 per level; a class is the dominant difference of that level):

| class | levels | observation |
|---|---|---|
| engine gate has no tile for a wall record | 13, 18, 59, 60, 95, 98, 125, 126, 127 | server walkable and engine unknown on 8 thousand to 523 thousand subtiles. Verified on level 13: the DS1 header lists only two libraries (warp and cave) while the room's `lvltypes` mask selects eight, and the wall record (type 2, style 6, sequence 9) has 0 candidates among the two. The server takes its DT1 list from `lvltypes` by the preset's `Dt1Mask`, the engine gate takes it from the DS1 header list. The other eight levels show the same signature (all are DS1Edit-authored levels) but were not traced individually |
| engine unknown where the server walks, outdoor and desert | 41-44, 46, 106, 111, 112, 117, 134 | 868 to 12723 subtiles per tuple (level 41: 10017); cause not traced, the gate leaves cells of variant-dependent tiles unknown when no pick is resolved (see the gate header comment) |
| few subtiles, engine open where the server is blocked | 32, 34-36, 52, 53, 120, 137 and others | 3 to 50 subtiles per tuple; in levels 35 and 36 a run of 3 subtiles next to the stair tile in every tuple checked (seeds 1 to 3); not traced |
| mixed small differences in both directions | 2-7, 19, 21-24, 28-31, 55-58, 62-72, 79, 80, 84, 101, 121-123, 133, 135 | tens to a few thousand subtiles |

The first row is the only class with a likely single fix (give the preset gate the room's `lvltypes` list by `Dt1Mask`, as the server does); it changes the gate rule that the golden collision checks were written against, so it is left for a decision.

## Remaining non-collision mismatches (mod sweep, seeds 1..64, per tuple)

| level | tuples | difference |
|---|---|---|
| 7 Act 1 - Wilderness 6 | 192 | room geometry in all 192 tuples (24 rooms in the first one) and preset or variant differences in 93; also in vanilla |
| 17 Act 1 - Graveyard | 192 | one room's `preset_def`, `ds1` or `variant` differs (153 tuples) or the same plus collision (39); also in vanilla |
| 107 Act 4 - Lava 1 (River of Flame) | 192 | engine puts warp bit `0x20` on every room (walkable seam to level 108) and gives the warp at one room the destination 108; the server RoF builder sets neither; 183 tuples also differ in collision. Not touched here |
| 133 Act 5 - Pandemonium 1 | 192 | preset swaps (`crypts`, `crypts2`, `cryptw`) in all 192, room geometry in 41, warps in 18; also in vanilla |

No tuple differs in rect or `drlg_type`; no tuple is one-sided.

## Verification

- `cargo test --profile fast -p d2-server-drlg`: lib 112 passed, 52 ignored (the example's own tests, `--example drlg_snapshot`: 9 passed).
- `cargo test --profile iter -p d2r-map --example drlg_snapshot`: 13 passed. `cargo test --profile iter -p d2r-map --lib`: 463 passed, 69 ignored (needs `D2R_GAME` set to the installed game; without it 47 tests that read the installed files fail at start).
- `python3 -I -B -m unittest discover -s drlg -p 'test_*.py'`: 20 tests OK (includes the new default-seeds test).
- This folder is clean of the mod name, home and work-volume paths (grep); DS1 paths in older notes use the `<mod>` placeholder.
