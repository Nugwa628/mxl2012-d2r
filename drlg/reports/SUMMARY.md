# DRLG parity run: level parity across all levels, 64 seeds, 3 difficulties

Node m2-24-run (M2 2.4d). Headless run, no game and no GPU. Server snapshot built from `d2-server-drlg` example `drlg_snapshot` (d2-server dcd8913, profile fast); engine snapshot from `d2r-map` example `drlg_snapshot` (d2r-engine 5db9e5b, profile iter). Comparator: `tools/drlg/drlg_parity.py` (unchanged). No code was changed.

Seeds `0..63`, difficulties `0..2`, levels `all` (137 levels in the dump; `levels.tsv` lists 138 rows, level 0 Null yields no snapshot rows). Per-level tables: `mod_parity_64x3.tsv` (primary sweep), `vanilla_parity_8x3.tsv` (reference sweep). Raw JSONL stays outside the repo.

## Headline counts

| sweep | tuples | ok | mismatch | skipped | error | wall time |
|---|---|---|---|---|---|---|
| mod, `d2r34-extended`, 64 seeds x 3 diffs | 26304 | 6790 | 13811 | 960 | 4743 | 1910 s (server and engine snapshots plus compare) |
| vanilla, `d2r34-vanilla`, 8 seeds x 3 diffs | 3288 | 1068 | 1704 | 120 | 396 | 198 s |

Skipped: 960 mod tuples (town levels 1, 40, 75, 103, 109 across 64 seeds x 3 diffs = 960) are skipped on both sides by design.

## Harness artifact: seed 0

The engine rejects seed 0 (`user seed: ZeroSeed`) on every generated level, so all 396 seed-0 tuples of the 132 generated levels are `error` rows (327 server-ok, 69 where the server also errors on a missing DS1) in the mod sweep and the same 396 in the vanilla sweep. They carry no parity information. Everything below uses seeds 1..63 (and 1..7 for vanilla) only. A rerun with seeds `1..64` would cover seed 64 in place of seed 0.

## Root-cause classes (mod sweep, seeds 1..63, counted per tuple; classes overlap)

Tags: N = `new_ds1`, R = `remade` in `levels.tsv`. "Also in vanilla" says whether the same class shows up for that level in the vanilla sweep (a pre-existing engine/server divergence, not a mod effect).

### A. DS1 errors (new_ds1 / remade levels): 23 levels, 4347 tuples (all 189 per level)

Server and engine both return `error` on every seed and difficulty of these levels. Server: `missing archive member <ds1> declared by lvlprest.bin`. Engine: `collision gate: tile file DS1EDIT_WRKSPC_TILE_X=N` (DS1Edit workspace marker, a DS1 tile-file list entry that is not a real DT1). All 24 listed DS1 files exist in both the compiled mod tree and the source mod tree (`work/mod`), byte-identical in size, and each contains the three DS1Edit workspace marker strings (`DS1EDIT_WRKSPC_TILE_X`, `_TILE_Y` and a third). The other 10 DS1 files in the mod tile tree contain none and generate fine. So the DS1 is present and the failure is the DS1Edit workspace marker (engine gate) and its server-side counterpart (reported as a missing archive member).

| DS1 (path as declared, mod folder shown as `<mod>`) | lvlprest ordinal | level | in compiled mod tree | in source mod tree |
|---|---|---|---|---|
| `DATA/GLOBAL/TILES/<mod>/Act1/Cathedrl/Cathy3.ds1` | 257 | 33 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act1/Caves/CaveRoom4.ds1` | 106 | 15 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act1/Caves/CaveRoom5.ds1` | 107 | 16 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act1/Outdoors/Bivouac.ds1` | 50 | 39 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act2/Maggot/MagQueen.ds1` | 509 | 64 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act2/Palace/Harem2.ds1` | 353 | 50 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act2/Tomb/Duriel.ds1` | 481 | 73 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act3/Jungle/DungRm6A.ds1` | 703 | 90 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act3/Temple/Temple5.ds1` | 750 | 96 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act3/Temple/Temple6.ds1` | 750 | 96 | yes | yes |
| `DATA/GLOBAL/TILES/<mod>/Act4/Diab/Heart.ds1` | 862 | 108 | yes | yes |
| `DATA/GLOBAL/TILES/Act1/Cathedrl/Inarius.ds1` | 105 | 14 | yes | yes |
| `DATA/GLOBAL/TILES/Act2/Arcane/belial.ds1` | 1092 | 65 | yes | yes |
| `DATA/GLOBAL/TILES/Act3/Kurast/excelsior3.ds1` | 1093 | 84 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/MoreWork/epicwhiners.ds1` | 104 | 13 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/dystopic/desertpeak.ds1` | 1098 | 60 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/ghetto/cypherpunk.ds1` | 1099 | 59 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/glados/glados.ds1` | 749 | 95 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/icecave/rockisdead.ds1` | 1094 | 116 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/neonmile/downtown.ds1` | 1097 | 18 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/redsquare/moskvich.ds1` | 1096 | 98 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/terror/borgir.ds1` | 1101 | 126 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/voodoo/macumba.ds1` | 1100 | 125 | yes | yes |
| `DATA/GLOBAL/TILES/expansion/zakarum/charismatic.ds1` | 1095 | 127 | yes | yes |

Levels: 13 Act 1 - Cave 2 Treasure [NR]; 14 Act 1 - Cave 3 Treasure [NR]; 15 Act 1 - Cave 4 Treasure [NR]; 16 Act 1 - Cave 5 Treasure [NR]; 18 Act 1 - Crypt 1 A [NR]; 33 Act 1 - Cathedral [NR]; 39 Act 1 - Moo Moo Farm [-]; 50 Act 2 - Harem [NR]; 59 Act 2 - Tomb 1 Treasure [NR]; 60 Act 2 - Tomb 2 Treasure [NR]; 64 Act 2 - Lair 1 Treasure [-]; 65 Act 2 - Sewer 2 A [NR]; 73 Act 2 - Duriel's Lair [NR]; 84 Act 3 - Spider 1 [NR]; 90 Act 3 - Dungeon 1 Treasure [NR]; 95 Act 3 - Temple 2 [NR]; 96 Act 3 - Temple 3 [NR]; 98 Act 3 - Temple 5 [NR]; 108 Act 4 - Diablo 1 [-]; 116 Act 5 - Ice Cave 2A [NR]; 125 Act 5 - Hell 1 [NR]; 126 Act 5 - Hell 2 [NR]; 127 Act 5 - Hell 3 [NR].

Twenty of the 23 levels are tagged `new_ds1`=1 and `remade`=1 (13-16, 18, 33, 50, 59, 60, 65, 73, 84, 90, 95, 96, 98, 116, 125-127). Levels 39 (Moo Moo Farm), 64 (Lair 1 Treasure) and 108 (Diablo 1) are not tagged `new_ds1` or `remade` in `levels.tsv` yet reference a marked DS1 (Bivouac, MagQueen, Heart): the manifest misses them. In the vanilla sweep none of these levels errors.

### B. Room set mismatches (`room_geom` / `preset_ds1` / `variant`)

| level | tag | tuples | first seed/diff | what differs | also in vanilla |
|---|---|---|---|---|---|
| 7 Act 1 - Wilderness 6 | - | preset_ds1_variant x189 | seed 1 diff 0 | same room rectangles, different `preset_def`/`ds1`/`variant` on 4 to 10 rooms per tuple (e.g. `corral1` one room over; engine places `cott5a` and `fallcmp8` where the server has non-preset rooms) | yes / no |
| 17 Act 1 - Graveyard | - | preset_ds1_variant x189 | seed 1 diff 0 | one room: server `bord1o` variant 3, engine `bord1oe` variant 4 | yes / no |
| 133 Act 5 - Pandemonium 1 | - | preset_ds1_variant x149, room_geom x40 | seed 1 diff 1 | server and engine swap `crypts`/`crypts2` positions and use `cryptwconsol` vs `cryptw`; also 40 tuples with differing room rectangles | yes / yes |

All three are generator-RNG-path divergences (placement or variant choice), not data differences: the same levels also diverge in the vanilla sweep (levels 7 and 17 preset_ds1_variant in all 21 tuples; level 133 preset_ds1_variant in 16 and room_geom in 5 of 21).

### C. `flags`-only room differences (rect, rooms geometry and preset identical)

| server-only / engine-only bits (per room) | levels | count | notes |
|---|---|---|---|
| server 0x80000 / engine 0x0 | 26, 27, 32, 38, 77, 79, 80, 81, 82, 83, 104, 105, 106, 110, 111, 112, 117, 124, 135, 136 | 20 |  |
| server 0x80000 / engine 0x0 + server 0x880000 / engine 0x0 | 2, 3, 4, 5, 6, 41, 42, 43, 44, 46, 76, 78, 134 | 13 |  |
| server 0x800000 / engine 0x0 | 86, 87, 88, 89, 91 | 5 |  |
| server 0x10 / engine 0x0 | 35, 36 | 2 |  |
| server 0x880000 / engine 0x0 | 45 | 1 |  |
| server 0x20 / engine 0x0 | 47 | 1 |  |
| server 0x10 / engine 0x0 + server 0x20 / engine 0x0 + server 0x80 / engine 0x0 | 92 | 1 |  |
| server 0x80000 / engine 0x0 + server 0x80000 / engine 0x20 | 107 | 1 |  |

Bit reference: 0x80000 and 0x800000 are, per the brief, the `lvlprest.Outdoors` / `Populate` bits (not verified against the lvlprest columns in this node); 0x10, 0x20 and 0x80 occur only on levels that also have a warps mismatch (section D). In all these cases the bit is present on the server side only, apart from level 107 (server 0x80000, engine 0x20 on `lavax` rooms). Whole-level counts: all 189 tuples of each listed level are affected (levels 35 and 36: only the 18 and 69 tuples that also have a warps mismatch).

Also in vanilla: the 0x80000 / 0x880000 / 0x800000 flag classes appear for the same levels in the vanilla sweep, except level 91 (Dungeon 2 Treasure, remade): flags in the mod sweep only, and level 132 (World Stone) where vanilla has flags but the mod sweep is clean.

### D. `warps` mismatches

| level | tag | tuples | first seed/diff | server warps vs engine warps | notes |
|---|---|---|---|---|---|
| 35 Act 1 - Catacombs 2 | R | 18 | seed 7 diff 0 | 3 vs 2 | server has an extra warp (3 vs 2) in 18 of 189 tuples |
| 36 Act 1 - Catacombs 3 | R | 69 | seed 10 diff 0 | 2 vs 1 | server has an extra warp (2 vs 1) in 69 of 189 tuples |
| 47 Act 2 - Sewer 1 A | - | 189 | seed 1 diff 0 | 3 vs 2 | server 3 warps (one `dest` 40 at 7830,5270), engine 2; also room flag 0x20 only on server (`sewnsdock` room) |
| 92 Act 3 - Sewer 1 | - | 189 | seed 1 diff 0 | 5 vs 2 | server 5 warps, engine 2; rooms `sewerne_warp`, `sewersw_warp`, `sewernw_warp` carry flags 0x10, 0x80, 0x20 on the server only |
| 107 Act 4 - Lava 1 | - | 189 | seed 1 diff 0 | 2 vs 2 | same count (2 vs 2) but warp at 7800,5900 has `dest` -1 on the server and 108 on the engine; rooms `lavax` flags 0x80000 (server) vs 0x20 (engine) |
| 133 Act 5 - Pandemonium 1 | - | 18 | seed 1 diff 1 | 1 vs 1 | 1 vs 1 warp in 18 tuples; coincides with room-set mismatch of section B |

All six levels also show a warps mismatch in the vanilla sweep (levels 35 and 36 in 6 and 3 of 21 tuples, the other four in all 21).

### E. `collision_fnv1a64` mismatches

10301 tuples carry a collision hash mismatch (server walkable minus engine walkable: zero in 189, median 4, mean 1364, min -1890, max 42697; absolute delta p50 25, p90 2369, p99 30348). 5219 of them have no other differing field (collision-only).

Collision-only tuples by level type: maze (drlg_type 1) 4679 (server-walkable greater in 2590, smaller in 1972, equal in 117), preset (drlg_type 2) 540 (greater 81, smaller 447, equal 12). In every maze tuple with a collision mismatch the engine snapshot reports unknown cells (`x_unknown` > 0).

| level | tag | drlg_type | tuples with collision diff (of 189) | also in vanilla |
|---|---|---|---|---|
| 2 Act 1 - Wilderness 1 | - | 3 | 189 | yes |
| 3 Act 1 - Wilderness 2 | - | 3 | 189 | yes |
| 4 Act 1 - Wilderness 3 | - | 3 | 186 | yes |
| 5 Act 1 - Wilderness 4 | - | 3 | 135 | yes |
| 6 Act 1 - Wilderness 5 | - | 3 | 156 | yes |
| 7 Act 1 - Wilderness 6 | - | 3 | 189 | yes |
| 17 Act 1 - Graveyard | - | 3 | 39 | no |
| 19 Act 1 - Crypt 2 A | R | 1 | 189 | yes |
| 21 Act 1 - Crypt 3 A | R | 1 | 189 | yes |
| 22 Act 1 - Crypt 3 B | R | 1 | 189 | yes |
| 23 Act 1 - Crypt 3 C | R | 1 | 189 | yes |
| 24 Act 1 - Crypt 3 D | R | 1 | 189 | yes |
| 28 Act 1 - Barracks | R | 1 | 189 | yes |
| 29 Act 1 - Jail 1 | R | 1 | 189 | yes |
| 30 Act 1 - Jail 2 | R | 1 | 189 | yes |
| 31 Act 1 - Jail 3 | R | 1 | 189 | yes |
| 32 Act 1 - Courtyard 2 | - | 2 | 189 | yes |
| 34 Act 1 - Catacombs 1 | R | 1 | 189 | yes |
| 35 Act 1 - Catacombs 2 | R | 1 | 189 | yes |
| 36 Act 1 - Catacombs 3 | R | 1 | 189 | yes |
| 41 Act 2 - Desert 1 | - | 3 | 189 | yes |
| 42 Act 2 - Desert 2 | - | 3 | 189 | yes |
| 43 Act 2 - Desert 3 | - | 3 | 189 | yes |
| 44 Act 2 - Desert 4 | - | 3 | 189 | yes |
| 46 Act 2 - Valley of the Kings | - | 3 | 189 | yes |
| 52 Act 2 - Basement 1 | R | 1 | 189 | yes |
| 53 Act 2 - Basement 2 | R | 1 | 189 | yes |
| 55 Act 2 - Tomb 1 A | R | 1 | 119 | yes |
| 56 Act 2 - Tomb 2 A | - | 1 | 153 | yes |
| 57 Act 2 - Tomb 2 B | - | 1 | 69 | yes |
| 58 Act 2 - Tomb 3 A | - | 1 | 159 | yes |
| 62 Act 2 - Lair 1 A | - | 1 | 180 | yes |
| 63 Act 2 - Lair 1 B | - | 1 | 171 | yes |
| 66 Act 2 - Tomb Tal 1 | - | 1 | 129 | yes |
| 67 Act 2 - Tomb Tal 2 | - | 1 | 147 | yes |
| 68 Act 2 - Tomb Tal 3 | - | 1 | 111 | yes |
| 69 Act 2 - Tomb Tal 4 | - | 1 | 120 | yes |
| 70 Act 2 - Tomb Tal 5 | - | 1 | 126 | yes |
| 71 Act 2 - Tomb Tal 6 | - | 1 | 99 | yes |
| 72 Act 2 - Tomb Tal 7 | - | 1 | 153 | yes |
| 76 Act 3 - Jungle 1 | - | 3 | 189 | yes |
| 77 Act 3 - Jungle 2 | - | 3 | 189 | yes |
| 78 Act 3 - Jungle 3 | - | 3 | 189 | yes |
| 79 Act 3 - Kurast 1 | - | 3 | 189 | yes |
| 80 Act 3 - Kurast 2 | - | 3 | 189 | yes |
| 101 Act 3 - Mephisto 2 | R | 1 | 6 | no |
| 104 Act 4 - Mesa 1 | - | 3 | 108 | yes |
| 105 Act 4 - Mesa 2 | - | 3 | 114 | yes |
| 106 Act 4 - Mesa 3 | - | 3 | 108 | yes |
| 107 Act 4 - Lava 1 | - | 1 | 180 | yes |
| 110 Act 5 - Siege 1 | - | 3 | 189 | yes |
| 111 Act 5 - Barricade 1 | - | 3 | 189 | yes |
| 112 Act 5 - Barricade 2 | - | 3 | 189 | yes |
| 117 Act 5 - Barricade Snow | - | 3 | 189 | yes |
| 120 Act 5 - Mountain Top | - | 2 | 189 | yes |
| 121 Act 5 - Temple Entrance | - | 2 | 162 | yes |
| 122 Act 5 - Temple 1 | R | 1 | 189 | yes |
| 123 Act 5 - Temple 2 | R | 1 | 189 | yes |
| 133 Act 5 - Pandemonium 1 | - | 1 | 189 | yes |
| 134 Act 5 - Pandemonium 2 | - | 3 | 189 | yes |
| 135 Act 5 - Pandemonium 3 | - | 1 | 189 | yes |
| 137 Act 5 - Colossal Summit | - | 2 | 189 | yes |

## Differences that exist only in the mod sweep (not in vanilla)

- Level 17 Act 1 - Graveyard: collision mismatch added (39 of 189 tuples) on top of the vanilla preset_ds1_variant mismatch.
- Level 91 Act 3 - Dungeon 2 Treasure (remade): `flags` 0x800000 on the server only; vanilla clean.
- Level 101 Act 3 - Mephisto 2 (remade): collision mismatch in 6 of 189 tuples; vanilla clean.
- Level 132 Act 5 - World Stone: mod clean, vanilla has flags. Level 133 Pandemonium 1 room_geom pattern is the same in both.
- Section A (23 DS1-error levels) is mod-only: the vanilla sweep generates every one of them.

## Level status overview (mod sweep, seeds 1..63)

Fully ok: 31 levels (8, 9, 10, 11, 12, 20, 25, 37, 48, 49, 51, 54, 61, 74, 85, 93, 94, 97, 99, 100, 102, 113, 114, 115, 118, 119, 128, 129, 130, 131, 132).
Skipped (towns): 1, 40, 75, 103, 109.

## Verification notes

- No mod name, home or work-volume paths appear in this folder (grep clean); DS1 paths are shown with the mod folder replaced by `<mod>`.
- Raw JSONL and the build products live in the cache outside the repo.
