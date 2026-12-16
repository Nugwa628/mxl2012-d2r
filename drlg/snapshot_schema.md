# DRLG snapshot schema (v1)

One canonical JSONL format that both `d2-server-drlg` (`examples/drlg_snapshot.rs`) and `d2r-map`
(engine dump) emit, so a compare tool can diff the two line by line. One JSON object per line, one
line per `(level, seed, diff)`, UTF-8, `\n` line ends, no pretty printing, no spaces after `:` or `,`.

## Line

```json
{"level":2,"seed":1,"diff":0,"status":"ok","rect":[x,y,w,h],"drlg_type":3,"rooms":[{"x":0,"y":0,"w":8,"h":8,"flags":0,"preset_def":1,"ds1":"data/global/tiles/act1/outdoors/example.ds1","variant":0}],"warps":[{"x":0,"y":0,"dest":3}],"collision_fnv1a64":"0123456789abcdef"}
```

| key | type | meaning |
|---|---|---|
| `level` | int | Levels.txt id |
| `seed` | int | map seed, `u32` (the act seed handed to the generator) |
| `diff` | int | 0 Normal, 1 Nightmare, 2 Hell |
| `status` | string | `"ok"`, `"skipped"` (town or a level with no generator) or `"error"` (generation failed) |
| `error` | string | only when `status != "ok"`: one-line reason; no other keys except `x_*` |
| `rect` | `[x,y,w,h]` | level rectangle in **act tiles** (origin + size from the level placement) |
| `drlg_type` | int | `leveldefs` DrlgType: 1 maze, 2 preset, 3 outdoor |
| `rooms` | array | see below |
| `warps` | array | see below |
| `collision_fnv1a64` | string | 16 lowercase hex digits, see below |

Non-`ok` lines carry only `level`, `seed`, `diff`, `status`, `error` (plus optional `x_*`). A consumer
treats `skipped` as "not comparable", `error` as "generator failed on this side".

## Units and origin

* Tile = one DRLG tile, **act coordinates**: the origin is the act's world grid origin (the same
  frame as `LevelDefs` placement and `d2r-map` `SeedLevel.origin_tiles`), not level-local.
* Subtile = 1/5 tile (5 x 5 per tile); `subtile = tile * 5`. Only `warps` and the collision grid use
  subtiles.
* `rect`, `rooms[].x,y,w,h` are tiles. `warps[].x,y` are act subtiles.

## `rooms[]`

A room is one DRLG room: an 8 x 8 outdoor cell room or a maze/preset room (whatever the generator
allocates; sizes are not forced to 8).

| key | type | meaning |
|---|---|---|
| `x`,`y`,`w`,`h` | int | origin and size in act tiles |
| `flags` | int | room flags, decimal. Exit slot `k` is bit `0x10 << k` (`k` 0..7, see `vis`), `0x30000` marks a waypoint room |
| `preset_def` | int or null | `lvlprest` Def of the preset the room was cut from; `null` for a plain terrain room |
| `ds1` | string or null | DS1 path of that preset's committed file slot, lower case, `/` separators, `data/global/tiles/` prefix (the engine's `preset_ds1`); `null` when `preset_def` is null |
| `variant` | int or null | committed `lvlprest` file slot (0-based, the engine's `file_index`); `null` when `preset_def` is null |

**Sorting:** `rooms` sorted ascending by `(x, y, w, h, preset_def, ds1, variant, flags)`; `null`
sorts before any value, strings compare bytewise. This makes the array independent of generation
order.

## `warps[]`

One entry per room that holds a level warp: a room with flag `0x30000`, or a room whose flags set an
exit slot `0x10 << k` whose `Vis[k]` level is not `-1`.

* `x`,`y` = act subtiles of the room centre: `((room.x + room.w / 2) * 5, (room.y + room.h / 2) * 5)`
  (integer division), the same formula as `d2r-map` `WarpPoint.subtile`.
* `dest` = `Vis[k]` for the lowest set exit slot `k` with `Vis[k] != -1`; `-1` when only `0x30000`
  applies.

**Sorting:** ascending `(x, y, dest)`. Duplicate entries are kept.

## `collision_fnv1a64`

Static collision of the whole level on one grid, independent of room boundaries.

1. Grid = every subtile of `rect`: for `sy` in `rect.y*5 .. (rect.y+rect.h)*5`, for `sx` in
   `rect.x*5 .. (rect.x+rect.w)*5` (rows ascending, columns ascending inside a row; `sx`,`sy` are act
   subtiles). Cells outside `rect` are never hashed.
2. One byte per cell: `2` if no generated room covers the subtile (or the covering room has no tiles, so no collision grid), else `0` when the cell's
   collision flags `& 0x09 == 0` (walkable; the engine's `flags & 9 == 0` with `known != 0`), else `1`.
   The covering room is the room with `room.x*5 <= sx < (room.x+room.w)*5` and the same for `y`.
3. Hash the byte stream with FNV-1a 64: `h = 0xcbf29ce484222325`; for every byte `b`:
   `h ^= b; h = h.wrapping_mul(0x100000001b3)`. No length prefix, no header, no terminator.
4. Print `h` as 16 lowercase hex digits, zero padded.

Server note: the dump activates every room in stage order before reading cells, so the grid holds
the static DT1 collision of all rooms stamped across neighbours, before any object or monster
touches it.

## Optional `x_` fields

Any key starting `x_` is producer-specific extra data and is ignored by the comparison. Used so far
(server): `x_walkable` (count of `0` cells), `x_cells` (grid size), `x_collision_raw_fnv1a64`
(FNV-1a 64 over the raw `u16` collision flags of the same traversal, little endian, `0xffff` for
no-room cells), `x_generator` (name of the generator path used).

## Producer CLI (`drlg_snapshot`)

```
cargo run --profile fast -p d2-server-drlg --example drlg_snapshot -- \
    [--game-dir DIR] [--mods-dir DIR] [--data-profile P] [--levels list|all|1,2,3] [--seeds A..B|N] [--diff A..B|N]
```

| flag | default | meaning |
|---|---|---|
| `--game-dir` | env `D2_SERVER_TEST_DATA_D2R` | game install or extraction (first path of the env list) |
| `--mods-dir` | env `D2R_MOD_DIR`, else none | table override directory (the mod's loose files) |
| `--data-profile` | `data_profile` of `<mods-dir>/mod.toml`, else `d2r34-vanilla` | `d2r34-vanilla` or `d2r34-extended` (a mod with extended tables needs the second) |
| `--levels` | `all` | `list` prints one `{"level":N,"drlg_type":T,"generator":"..."}` line per level and exits; `all` = every level of `leveldefs`; or ids `2,3,0x08,10..12` (decimal or `0x` hex, ranges allowed) |
| `--seeds` | `1` | single seed `N` or inclusive range `A..B` |
| `--diff` | `0` | single value or inclusive range `A..B` within `0..=2` |

A level whose preset DS1 is not in the opened data (a mod folder that holds only tables) is an
`error` line (`missing archive member ...`), not a crash. `drlg_type` 3 levels with no generator
and the five towns (1, 40, 75, 103, 109) are `skipped`.

Output order: ascending `level`, then `seed`, then `diff`. Diagnostics go to stderr; stdout is JSONL
only. Exit code 0 even when some lines are `error` (the consumer decides); 2 for bad arguments.
The engine dump takes the same flag names where they apply.
