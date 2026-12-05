# Classic animations in HD: a skill drawn by Median's own art (`tools/effects_classic.py`)

D2R-XL 2012 draws most of Median XL's missiles in HD with a D2R effect that looks alike (docs/hd-effects.md). For the
skills listed in `data/hd-effects-classic.json` the mod plays the classic animation itself: the same picture as legacy
graphics, upscaled, with the light the row has in `missiles.txt`. The skills: the Assassin's Bionetic Slam (skill 329)
Phalanx's golden archers (`legiontile`, bug #570; section 7), the Barbarian stances' feathers (overlays
barb_1..4, bug #578; section 8), Great Hunt's bird and Miasma's gore patch (section 9), Rathmas Chosen's glow and
Abyss's sparkles and Blast Wave's ring pieces (section 10). Method, measurements and the full research: `mxl2012-runs/hdtools/effects/REPORT.md`.

## 1. What the build makes

| Row | Classic art | In HD |
|-|-|-|
| `bioneticmover` (the flying orb) | `PsiOrb`, 17 frames, loops | `mxl_fx_psiorb`: one layer in the art's own colours, blue point light (reach 21) |
| `bioneticlargeboom` (the burst) | `PsiOrbExplode`, 11 frames, plays once | `mxl_fx_psiorbexplode`: three layers (red, green and blue level) that add up to the picture, blue point light (reach 6) |
| `bioneticdamage` (16 per cast, no picture) | none | `mxl_fx_light_blue2`: the blue point light only (reach 6) |
| `bioneticstar` (16 per cast, the white star and the rings) | `TeethExplode`, 13 frames, plays once | `mxl_fx_bioneticstar`: one layer, brightened so the 16 copies read as classic's one white star |
| `legiontile` (Phalanx's archers, a line of them per cast) | `LegionTile`, loops | `mxl_fx_legiontile`: three layers (red, green and blue level), yellow point light (reach 9) |

- Each layer is one camera-facing additive billboard whose atlas frame comes from the particle's age at 25 frames per
  second (`tools/effect_flipbook.py`). The frames are upscaled 2x with Lanczos: a glow keeps its soft rim, which an AI
  upscaler redraws as a hard outline. No GPU and no model is needed, so every build makes the same bytes.
- Files: `data/hd/vfx/textures/mxl/flipbook/`, `data/hd/vfx/textures/gradient/mxl_fb_*`,
  `data/hd/vfx/particles/mxl/flipbook/`, `data/hd/missiles/mxl_fx_*.json`. 22 files, about 3.96 MB (0.69 MB compressed).
- The particle files are edited copies of two D2R files read from the shared D2R cache
  (`chill_blood_puff.particles` for a flipbook, `vfx_candle_light.particles` for a light). Both are in
  `fxpaths.CACHED_FILES`, so `tools/lane_setup.py` checks them and fetches a missing one (`--cache-from-slot N`).

## 2. No other skill changes

Classic's white star is not the burst: it is 16 `teethexplodeblue` explosions, a row that 45 other Median missiles
make too (Batstrike, Scorpion Blade, Wychwind, Shuriken Flurry, Hunting Banshee, Bladestorm, Enfilade, monsters). In HD
16 dim copies do not add up to a white star the way classic's do, so the star's picture is brightened for the pile; one
such copy would be too bright anywhere else.

So Bionetic Slam gets a row of its own: `effects_classic.py rows` adds `bioneticstar` to `missiles.txt`, a copy of
`teethexplodeblue` in every column but the name and the id, and `bioneticdamage.ExplosionMissile` names it. Classic and
legacy graphics draw exactly what they drew. `teethexplodeblue` itself, its HD effect and every other skill stay as they
were.

The build enforces it: `effects_classic.py build` refuses when a skill outside the spec's `skills`, a missile outside the
spec, a monster, a state or an item reaches one of the spec's rows, and when a private row is no longer a copy of its
source. `py -3 tools/effect_chain.py <skill> --hd work/mod/data/hd/missiles/missiles.json` prints what every row of a
skill draws.

## 3. Build steps

`tools/build.py` runs both by default, with no switch:

1. `effects_classic.py rows` before `effects_hd.py`: the private rows, in both table banks.
2. `effects_classic.py build` after `missile_release.py`: the files, and the rows pointed at them in
   `data/hd/missiles/missiles.json`. `work/mod/effects_classic.json` lists the files and bytes per row and what the row
   drew before (`was`).

`py -3 tools/effects_classic.py check` checks a finished build without writing.

## 4. Turning it off

Set `"enabled": false` in `data/hd-effects-classic.json` and rebuild: both steps do nothing, no row is added, and Bionetic
Slam is drawn by the stand-in effects it had before. An installed mod can be put back the same way without a rebuild by
pointing the four rows of `data/hd/missiles/missiles.json` at their `was` models.

## 5. Adding a skill

Not automatic yet. Per skill: list its chain (`tools/effect_chain.py`), add its rows to the spec, give a shared row a
private copy, and fit the gains (`tint`) and the light power by comparing HD with legacy frames
(`game_checks.py fx_card`). Not built: animations with different pictures per direction, overlays on units. Art that is
not additive (`Trans` other than 1) needs an `"opaque": "<why>"` line in the spec, since HD still draws it additive, and a
row other skills or monsters reach needs `"shared": "<why>"` instead of a private copy; both are checked by the build.

## 6. Known differences from classic (Bionetic Slam)

- The burst starts one frame (at most 50 ms) after the orb disappears; classic has no gap.
- The star's rim is paler than classic's deep blue and its white body rounder.
- HD's flash is equally strong in every cast; classic's varies from cast to cast.
- Measured in one place (the Blood Moor at night); gains may read differently on bright ground.

## 7. Phalanx's archers (`legiontile`, bug #570)

Phalanx New (skill 303), the old Phalanx and the monster skill Mon Bowless Phalanx all make `legionmaker`, which lays
lines of `legiontile`: a golden armoured archer standing on the ground. D2R has no effect that looks like it, so HD drew a
small gold glow and the archers looked missing. The row is marked `shared` (all three draw the same archer in legacy,
so HD gets it for all of them) and `opaque` (legacy draws it with `Trans` 0; in HD it is three additive colour layers,
so it reads as a bright golden spirit archer and the dark armour shows less than in legacy). About 0.92 MB (0.14 MB
compressed). Seen in game in HD and legacy on slot 2 (lane bugs128, `checks-20261121-172927-s2`; before:
`checks-20261121-172912-s5`).

## 8. Overlays: the Barbarian stances' feathers (barb_1..4, bug #578)

The spec's `overlays` (row of overlay.txt -> the same fields as a missile, plus an optional `texture`) are built the same
way, but each is written as the overlay's own HD file, `data/hd/overlays/<Character>/<row>.json` (type
`OverlayDefinition`, the effect entities without a unit root): D2R finds an overlay by its name, so this replaces what
`effects_hd.py` chose for it (the build's facts keep the old particle list as `was`). An overlay is one file for every
state, skill and monster that shows it, so the spec must mark it `shared`; its Filename must be the art.

The stances (Lion, Bear, Snake, Eagle and the other auras on states aura_1..6) show barb_1..4: Median's `vdfeathers`,
26 frames of dark grey feathers swirling round the unit, drawn with Trans 5 (D2's normal draw: opaque pixels, index 0
see-through). D2R's `vulturedemonfeathers` that HD used drew nothing visible on a player (lane bugs127). The parts are
`"blend": "alpha"`: the flipbook's renderer gets Transparent.Type AlphaBlend (2) instead of the template's Additive, the
atlas keeps the art's own colours (BC3) and a second atlas of the drawn pixels (`<texture>_mean_alpha`) is the AlphaMask
with AlphaOnly, as D2R's own raven feathers (`vfx_druidraven_spawn`: colour atlas plus alpha atlas, both alpha-blended).
So the feathers are dark as in classic. HD's exposure lifts an alpha-blended colour a lot: at gain 1.5 they came out pale
pink-grey, at 0.3 down to 0.02 dark grey (calibration run `/d2work/runs/bugs128/runs/checks-20261121-191954-s2`, one gain
per stance); the spec uses about 0.3 with a faint tint of each stance's light colour (barb_1 yellow, barb_2 red, barb_3
green, barb_4 orange) and keeps the small light of the same colour (reach 4). The four share both atlases
(`"texture": "mxl_fx_vdfeathers"`), about 0.25 MB compressed in all. Seen in game in the Rogue Encampment (`/d2work/runs/bugs128/runs/checks-20261121-192138-s2`): dark feathers swirl round the barbarian for the whole stance in HD, as in legacy. Before (lane bugs128's first stand-in, additive):
the feathers were lifted (gain 5) and glowed in the stance's colour, because an additive flipbook cannot draw dark.

## 9. Great Hunt's bird and Miasma's gore patch (lane hdfx-easy, 2026-12-01)

- **Great Hunt** (`newgreathuntcougar`, art `VultureBolt`): a brown bird with 8 directions, drawn with Trans 0. The spec's
  new `direction` key picks which direction of the art the flipbook shows (`effect_flipbook.additive_frames`; default 0, the
  upscale cache is keyed per direction). A camera-facing flipbook cannot turn with the missile, so the bird shows its
  symmetric front view (direction 4), wings flapping, whatever way it flies. Alpha-blended at 0.45 like the feathers, with
  the row's small orange light. About 0.03 MB compressed. Main drew Fire Bolt. Not seen in game by lane hdfx-easy: its
  check asked for item code `spr`, which Median does not have, so the Amazon fought bare-handed and Great Hunt never ran.
  Lane hdfx-easy2 found the trigger and saw the birds (section 10).
- **Miasma** (`newhexgraphical`, art `gore20`): 20 frames of a brown gore patch, additive in classic with a green light,
  so it reads as a bright golden patch under the target. One `own` ramp layer with tint 1.9/1.55/0.7: untinted it drew a
  pale beige patch (run `checks-20261201-175235-s6`), tinted a golden one as in classic (`checks-20261201-183451-s7`). About
  0.67 MB compressed. Main drew a sand maggot's dirt pile, which did not show.

Pictures and videos (classic / main's HD / this lane's HD at the same moments): `mxl2012-runs/hdfx-easy/media/`.

## 10. Rathmas Chosen's glow, Abyss's sparkles, Great Hunt's bird and Blast Wave's rings in game (lane hdfx-easy2, 2026-12-01)

Both arts are byte copies of vanilla art whose D2R HD definition is an empty stub, so D2R's own HD effect draws nothing
and the classic animation is the only faithful picture:

- **Rathmas Chosen** (overlay `darkwytch` of state `rathmastwin`, art `expansion\nehlithakglow`): Nihlathak's glow, a
  blue-white ring that fades and pulses (16 frames at AnimRate 8, a 1.28 s loop). D2R's `expansion_nehlithak_glow` has no
  particle entity, and its missiles.json key (`nehlithakglow_2`) does not even match vanilla's row (`nihlathakglow2`).
  `shared`: the state is the only user. Additive (overlay Trans 3 is vanilla's glow blend), the row's blue light (reach 5).
  About 0.2 MB compressed. Main drew Holy Freeze's ground ring.
- **Abyss** (missile `infernalboltvisual`, client hit of `infernalmaker`, art `ColdFuse`): blue specks closing in, a
  copy of vanilla's Death Sentry overlay `dethsentry01`, whose D2R definition `common/death_sentry` is empty. `shared`:
  only Abyss_mxl reaches it (Abyss_mxl -> infernalcenter -> infernalmaker). Once, own colours, no light. About 0.03 MB.
  The other 11 rows of ColdFuse (Countdown, Mephisto) keep the ice-glint hand pick.
- **Great Hunt**: what makes the bird, from 1.14d's Game.exe (redivivus) and the game: skills.txt srvdofunc 11 is
  Charged Strike's `Skills_SrvDoFunc_011_ChargedStrike` (0x5db850). On the attack frame, when the skill has a target, it
  makes calc1 missiles (`3+(7*greathunt_buff)`: 3, or 10 while Pounce's `amazonfury` gives `greathunt_buff` 1) at the
  target, aimed away from the caster through it (`SKILL_InitChargedBoltPath`), with no hit roll. The row comes from
  `SKILLASS_GetChargeUpMissile` (0x5d3cf0): srvmissilea, b or c by the charge level, all `newgreathuntcougar`. The skill
  needs a spear in hand (itypea1 `spea`; javelins excluded). The bird's do function 15 is Frozen Orb's: each frame it lays
  SubMissile1 `newgreathuntimpact` (about 34 per bird). In game (slots 6 and 7) every click with Median's Spear (Grade 1),
  code 137, made 3 birds, about 100 impacts and 3-5 puddles in both graphics modes. The harness `cast` made 3 as well.
  In HD the birds fly as the flipbook's front view but read pale grey-white, where classic's are brown. A darker brown
  `tint` (0.22/0.16/0.11 instead of 0.45 grey, run `checks-20261201-221525-s6`) changed nothing visible, and both atlases
  are in the files and referenced. So the alpha-blended billboard's colour does not follow the spec's tint here; the
  feathers' (section 8) look right with the same blend. Not fixed: the tint is back at 0.45.
- **Blast Wave** (missile `blastwavemissile`, art `SoulForgeNova`; owner: "way too bright"): the ring piece of Other Blast
  Wave (Diablo), Mini Blast Wave, Mon Longer BW (Diablo, Baal's taunt, Terror, Shenk) and Death Speech 3 Skill, 448, 64
  and 192 a cast. SoulForgeNova is a vanilla file no vanilla row draws, so D2R has no HD version. Since bug #562
  (`tools/missile_looks.py`) each piece flew D2R's Baal tadpole (`expansion_impmissile_2`: a goo-ball mesh, a fire trail
  and a light): hundreds of them made a bright orange floor of rings and long radial streaks. Tried in game: the tadpole
  with its light off at 0.6 (as bright: the mesh and trail carry it) and the flipbook in direction 4 (the horizontal dash:
  hardly drawn). Picked: the flipbook in direction 7, the most compact of the 16 (a camera-facing flipbook cannot turn per
  piece), additive and own colours like classic, no light per piece. In game it draws classic's concentric orange rings,
  the same size, spacing and 0.7 s fade, without the glow floor or the streaks; the rings are dotted where classic's
  dashes join. `shared`: every user draws the same art in legacy. Dirge Wave (`dirgewavemissile`) and Soulshatter
  (`coupdegracetile`) draw the same art on their own rows and still fly the tadpole (not looked at in game).
  `missile_looks.py --check` now counts a row this step draws as a flying picture (it had failed on Great Hunt's bird).

## 11. Blast Wave's size, Dirge Wave, Soulshatter and Great Hunt's bird and bursts (lane hdfx-followups, 2026-12-02)

New spec keys (tools/effects_classic.py, passed to tools/effect_flipbook.py `build`):

- `size` (per row, default 1): the billboard's size times k. Blast Wave's piece (`blastwavemissile`) is now 2.0: the inner
  ring reads continuous and as bright as classic; the outer rings are rows of short bars with gaps (classic: thin dashes
  that join). The flipbook cannot turn with each piece, so direction 7 (a short upright dash) shows as an upright bar where
  classic's dash runs along the ring (the near and far sides of each ring). It also reads a little paler orange.
- `fps` (per row, default 25): frames a second. Soulshatter's tile `coupdegracetile` is AnimSpeed 32 (two frames a game
  frame), so `mxl_fx_soulforgenova_fast` plays Blast Wave's atlas (`"texture": "mxl_fx_soulforgenova"`) at 50.
- Rows may share one effect: `dirgewavemissile` (Dirge Wave, 1007 pieces a cast) names `mxl_fx_soulforgenova` with the
  same spec as Blast Wave, so the build writes the same files and the size facts count shared files once (missiles now
  pass the `counted` set, as overlays did). Both were flying the Baal tadpole since bug #562; both are marked `shared`
  (only Dirge Wave, only Soulshatter reach them).
- An alpha part with a `ramp` (`{"blend": "alpha", "ramp": "own", "tint": [...]}`) is a level atlas and that ramp,
  alpha-blended. Without a `ramp` an alpha part keeps the art's colours in a BC3 atlas, as before (the stance feathers).

**Great Hunt's bird, why it stayed pale.** In game the alpha-blended billboard reads one channel of its colour atlas,
and the particle colour (the part's `tint`) changes nothing: the bird drew the same grey-white at tint 0.45, a brown
tint and 0.01; a pure red atlas drew a white bird, a black atlas a black one, and the atlas darkened in linear light
(x0.08, x0.03, x0.012) only made it grey to black (runs `checks-20261202-004159-s6` to `-005752-s6` in
`mxl2012-runs/hdfx-followups/runs/`). The feathers looked right only because their art is dark grey. So the bird is now
a level atlas through its own colour ramp (GradientRemap), the same path as the additive flipbooks, alpha-blended, tint
0.6/0.4/0.22: a tan-brown bird (ramp tints 1 and 0.5 read beige, `-010035-s6`, `-010140-s6`; final `-011806-s6`).

**Great Hunt's bursts are the trail.** Classic's big yellow bursts are the bird's client trail `newgreathunttrail`
(`CltSubMissile1`, one a frame, art `BoneGhostTrail`: a gold star with a ring, 13 frames), drawn additively; HD gave the
art D2R's small yellow glow at 1.8 (hand pick of `boneghosttrail`, still used by Ghost Arrow and the Wraith trails). The
server-only impact `newgreathuntimpact` and its explosion `wrathexplosion` draw nothing on the client in either mode
(a private copy of `wrathexplosion` with the summon star, tried first, never showed). Only Great Hunt reaches the trail
row, so it is a spec row: `mxl_fx_boneghosttrail`, own ramp, tint 1.25/1.05/0.3 (untinted it read cream-white), no light:
big yellow bursts along the birds' paths at classic's size, no glow floor.

**Beacon's ring (not changed).** A classic flipbook of `RadFieldAura` on `beacongammaaura`, even at 2.5x size and brighter
(`-011603-s6`), drew nothing in HD, while classic shows the gold ring below the strike: HD does not draw that row at all,
whatever effect it names, which is also why lane hdfx-easy2's `rabiesplague` pick never showed. The flipbook was dropped
(0.14 MB for nothing); the picks stay. Why the HD client skips the row is open. (Section 12: the ring is another row, now drawn.)

The classic flipbooks are about 2140 KB compressed (budget then 2.2 MB in test_effects_classic.py; 4 MB since section 13).

## 12. Beacon's ring and Soulshatter's size (lane hdfx-beacon-soul, 2026-12-02)

**Beacon's ring is `beaconidolnovacenter`.** Section 11's "HD does not draw `beacongammaaura`" was wrong: the gold ring
of sparks under the strike is `beaconidolnovacenter` (`expansion\FireSpikeExplode`, a 14-frame ring of sparks that
grows and fades, LoopAnim 1 at AnimSpeed 32 for its 85 frames), and `beacongammaaura` (`RadFieldAura`, a dim red ring)
comes about 4.6 s later under the nuke's white-out, at the end of or after the 26 s recordings of lanes hdfx-easy2 and
hdfx-followups (docs/hd-effects.md section 17). The row's exact D2R model plays once, so `missile_looks.py` had given it
a campfire.

Spec row `beaconidolnovacenter` -> `mxl_fx_firespikeexplode_loop`: `loop` at `fps` 50 (classic's two frames a game
frame), `size` 1.2, the row's red light (Light 2: reach 6), own ramp tinted 1.5/0.95/0.3 (untinted, the ring read pale
yellow, run `checks-20261202-115240-s6`) and `lift` 2.4. The art is a flat ring centred on its anchor, so at the default
lift (0.36) the camera-facing billboard stood half under the ground and only the ring's top arc showed
(`-120216-s6`); 2.4 world units lift its lower edge to the ground, so the ring sits a little higher than classic's.
In game (`-120705-s6`) the gold-orange ring pulses under the strike for 3.4 s at classic's size and rate. About 57 KB
compressed; all classic flipbooks are now 2,197 KB (budget then 2.2 MB in test_effects_classic.py; 4 MB since section 13).

`effects_classic.py`'s spec check compared only the art's last path part with the row's `CelFile`, so art in a folder
(`expansion\...`) was refused; it now compares the whole path after the kind (`missiles/expansion/FireSpikeExplode`).

**Soulshatter** (seen in game for the first time: it needs its own pet as target, docs/hd-effects.md section 17): at
Blast Wave's size 2.0 the 192 pieces were chunky blocks next to classic's thinner pieces; `coupdegracetile` is now
`size` 1.5 (same atlas, so no new bytes): a continuous inner ring and dotted outer rings, as classic.

## 13. The campfire-swapped rows (lane hdfx-campfire, 2026-12-02)

`tools/missile_looks.py` (bug #562) gives a row that stays on screen a looping D2R effect when the row's own (or nearest)
D2R model plays once: D2R's model would be gone after a second while the row lasts longer. Beacon's ring (section 12) showed
that the swap can hide a real classic picture. Lane hdfx-campfire went through the other rows it swapped this way
(`work/mod/missile_looks.md`, "row that stays on a model made to play once"). Most of them are Median "control" rows
(client do 19, Frozen Orb's: the row draws its own art while it emits its pieces) whose art is a figure or an object, not
a ground effect. A looped classic flipbook keeps the row's picture for as long as the row lasts, so the reason for the
swap stays answered.

| Row | Made by | Classic | Was | Now |
|-|-|-|-|-|
| `baalbaconidolnovacenter`, `mirv center`, `mirvidolnovacenter` | Mon Beacon (Dark Master monsters), the Mirv sentinel, nothing | Beacon's gold ring (same art, AnimSpeed, light) | campfire | Beacon's ring flipbook, same files |
| `beaconidolcast`, `baalbaconidolcast` | Beacon / MercBacon, Mon Beacon | vanilla's `FowCenter` flash at the strike, 12.5 fps | fire-wall flame | `mxl_fx_fowcenter`, plays once at 12.5 fps |
| `bartemplecontrol`, `skarracenter` | Other Avatar, Shadow Avatar | blue winged angel (`Izual20`) | ice crack | `mxl_fx_izual20(_skarra)` |
| `evilavatarcontrol` | Plague Avatar | green winged angel (`Avatar`) | poison catapult bomb | `mxl_fx_avatar` |
| `chainguncenter`, `windwallcenter`, `sentryfireball`, `sentrycloud` | the sentinels, Typhoon Sentry, Fireball Sentry, nothing | a turret (`TurretStandingThere`, Trans 0) | poison sparks | `mxl_fx_turret_<row>`, alpha-blended, tinted dark, `size` 0.8 (section 16) |
| `diseased cattle control` | Diseased Cattle | a ghostly cow grazing at 3 fps | a lava meteor | `mxl_fx_cow_eating` (direction 4, 3.125 fps) |
| `lyncher` | Medusa | a blue water snake | ice crack | `mxl_fx_watersnake`, all 8 directions, each snake in its travel direction (section 15; section 14 was two side views at random) |
| `thenyoudie` | Death Speech 3 | a robed summoner | a rock | `mxl_fx_summonah` (direction 4) |
| `fallingrock` | Megalith Rain | a standing stone | a rock | `mxl_fx_megalith` |
| `inferno_flares` | Dinferno | a disco ball, a new colour every frame | campfire | `mxl_fx_discohover`, three colour layers |
| `nihlathakbonechips` | Nihlathak's corpse explosion | vanilla's bone chips (Trans 0) | smoke puff | `mxl_fx_bonepieces`, alpha-blended |
| `binddemonchannel` | Bind Demon (Warlock, not playable) | vanilla's lightning bolt (Trans 0) | shock field | `mxl_fx_lightningbolt`, alpha-blended |
| `mon super dc control` | Mon Super DC | vanilla's red Redemption ghost, once at half speed | a lava meteor | D2R's own `redemption_ghost` (a row pick in `data/hd-effects-picks.tsv`); drawn since section 16 |

- **Shared atlases.** `Avatar` is `Izual20` recoloured (the same drawn pixels), so the three angel rows share one level
  atlas (`texture` `mxl_fx_winged_avatar`, about 0.32 MB) and each colours it with its own art's ramp. The four turret
  rows share `mxl_fx_turret`. A shared `texture` is written by every row that names it, so it must stay the same picture.
- **Turret colour.** Alpha-blended through its own ramp, untinted, the turret drew grey-white (as Great Hunt's bird did,
  section 11); the tint 0.45/0.4/0.32 gives classic's dark iron and gold.
- **Directions.** The cow and the summoner have 8 directions; the flipbook shows the front view (4). The snake's front
  view read as a pillar; it now shows all 8, each snake the one it travels in (sections 14 and 15).
- **Mon Super DC's ghost** did not draw in HD with any of the three tried (main's meteor, D2R's own ghost, a classic
  flipbook), while legacy shows it. The green clouds seen in HD were `poisonpuff`, not the row's pieces. Cause and fix:
  section 16 (the row's name had capitals).
- **Size.** The rows add 0.91 MB compressed; all classic flipbooks are now 3,103 KB. `test_effects_classic.py`'s
  budget is now 4 MB (4,000,000 bytes), room for the next few lanes.
- In game (lane hdfx-campfire's REPORT.md has the media): the angels, the disco ball, the snakes, the turret, the strike
  flash and the Mirv sentinel's rings draw in HD; the cow is too faint to see in either mode; the rows nobody can cast
  from the harness (Death Speech 3, Megalith Rain, Shadow Avatar, Mon Beacon, Bind Demon, `sentrycloud`,
  `mirvidolnovacenter`, Nihlathak's chips, Typhoon Sentry) were not seen.

## 14. Medusa's water snakes in side view (lane medusa-snake, 2026-12-02)

The front view (direction 4) of `WaterSnake` that section 13 gave `lyncher` read as a blue pillar, not a snake, and was
held back from main. Classic draws each snake in its travel direction, so most show the curved S-neck from the side.
Of the 8 directions, 5 and 7 show that S-neck in all 15 frames; they are near mirror images (head turned left, head
turned right). 0 and 3 are three-quarter views, 1 and 2 are seen from behind, 4 and 6 from the front and the back.

- **`direction` [a, b].** The spec's `direction` may now name two directions. The atlas then holds both runs of
  frames (30 cells), and each particle plays one of them, picked at random
  (`effect_flipbook.particles(..., variants=2)`). Half the snakes turn left and half turn right.
- **The coin.** D2R's flipbook template already draws a random spin sign per particle: its spawn script stores
  sel(rand < 0.5, -1, 1) x 360 in stream 9. The evolve script reads it and adds 0 or 15 to the frame.
- **Frames.** With two runs the frame number is whole (floor). Otherwise the renderer's frame blend would mix the last
  frame of the first run into the first frame of the second. One direction keeps the fractional frame, so every other
  row's files are byte-for-byte as before.
- **Mirroring.** Not used. A billboard has one size for both axes, so a negative size turns the picture 180 degrees
  instead of mirroring it. The two directions also differ in their shading, so they look less alike than a mirrored copy.
- **Size.** 0.23 MB compressed: a 1632 x 1360 level atlas, the ramp, the particle file and the light. All classic
  flipbooks come to 3,229,318 bytes, under the 4,000,000-byte budget.
- **Checked in** `tools/tests/test_effect_flipbook.py`. The particle VM (`hdkit.fx.sim`) plays the built file, and the
  test sees both runs and whole frames.

## 15. Medusa's water snakes in their travel direction (lane medusa-snake2, 2026-12-02)

Owner: like classic, each snake should face the way it travels, not a random side view (section 14). `lyncher` has no
velocity (it stands where `lynchmobbolt` hit and spawns its novas), so the heading is the missile's direction, not a
motion: a flipbook can only use it if the particle script can read the effect's orientation.

- **Reading it.** D2R turns a missile's effect to its direction (Fire Bolt's head reads the same orientation, lane
  hdfx-r3-calibfix; the viewer's MissileDriver: local +z = flight). The template's evolve script already calls
  `xform_l2w_f_masked(0, 17)` for the position; a second call of the same imported function with (0, 0, 1) and mask 18
  (rotation only, local -> world; one of the corpus's l2w masks) gives the travel direction in the world. No new import,
  no new opcode: every op in the added code (`dot`, `abs`, `div`, `cmplt`, `sel`, `min`, `floor`, `madd`) is used by
  D2R's own scripts; `atan2` is in no corpus script, so it is not used.
- **Sector.** As the game's facing keys (tools/hdkit/view/camera.py: 0 = the screen's bottom, then clockwise): the ground
  direction d in screen terms, p = d . (1, 0, 1) (towards the screen's bottom), q = d . (-1, 0, 1) (towards its left),
  turned by half a sector (22.5 degrees), then the "diamond angle": v = p / (|p| + |q|), sector = floor(q >= 0 ? 2 - 2v :
  6 + 2v). It is exact at each 45-degree boundary. A missile with no direction gets sector 2 (a side view).
- **Atlas.** `direction: "heading"` packs all 8 directions of 8-direction art by sector, classic directions 4, 0, 5, 1, 6,
  2, 7, 3 (S, SW, W, NW, N, NE, E, SE; `effect_flipbook.HEADING_DIRS`): 120 cells, 2992 x 2992. The frame is whole
  (floor) plus 15 x the sector. Art without 8 directions is refused.
- **Registers.** The added code needs particle registers s4 and s5. The script header's last word is the number of
  particle registers (every one of D2R's 126,992 corpus scripts: highest `sN` + 1; the word before it the same for `uN`),
  so it is raised when the code needs more (`effect_flipbook._registers`). One- and two-direction files keep the
  template's count and stay byte for byte as before: every other flipbook file (60 particle files, 32 atlases, 32 ramps)
  is unchanged against lane medusa-snake's build. The snake's own ramp changes, as it is drawn from all 8 directions.
- **Size.** 838,331 bytes compressed for the snake (was 232,071); all classic flipbooks 3,835,578 bytes, under the
  4,000,000-byte budget, at the full 2x scale.
- **In game** (`/d2work/mxl2012-runs/medusa-snake2/`): no crash, no engine assert. In one cast the snakes show different
  views. With G pressed in the middle of a cast, the same snakes face the same way in HD and in legacy
  (`runs/checks-20261202-164457-s6`, media `heading_same_cast_hd_vs_legacy.jpg`).
- **Checked in** `tools/tests/test_effect_flipbook.py`: the particle VM plays the built file with the effect turned to
  each of the 8 headings and 22 degrees either side, and sees run k.

## 16. Rows with capitals in their name, Blast Wave by heading, the turret's size (lane hdfx-leftovers, 2026-12-04)

**Capitals hide a missile row in HD.** D2R's HD client never finds a missiles.txt row whose name has a capital letter in
`data/hd/missiles/missiles.json`, so such a row draws nothing in HD, whatever model it names. Median has 15 such rows:
`Mon Super DC in air`, `… control`, `… delay`, `… cloud`, `goldchainA` (Ghost Arrow, bug #571), `pandemoniumA`,
`totemicpandaA`, `elite_Adoom`, `elite_Adoom_B`, `elite_Adoombolt`, `nightshadeCW`, `nightshadeCCW`,
`barragenewandgloriousA`, `barragenewandgloriousB`, `lotsamonstersA`.

- **Evidence** (`/d2work/mxl2012-runs/hdfx-leftovers/`, media `superdc_capitals_cause.jpg`):
  - the same tables with the map's keys also in the original case (`Mon Super DC control`, `Mon_Super_DC_control`) drew
    nothing (run `checks-20261204-013643-s7`);
  - the tables with those names lower-cased (cells of missiles.txt, skills.txt, monstats.txt) drew the red ghost, the
    in-air missile's model and the cloud's (`-014039-s7`).
- **Fix.** `tools/mxl2012_prep.py` lower-cases these names with every reference (idmap.NAME_REFS columns; no formula
  names one), through the same `apply_renames` as the long formula names; a name whose lower-case form is another row is
  left alone (none is). Recorded in `work/prep_renames.json`. Test: `tools/tests/test_mxl2012_prep_missile_case.py`.
- **What now draws.** The picks these rows already had: `arrow` (Ghost Arrow), a tinted ground fire (Pandemonium's
  `BlackFireSmall`), `poison_nova` (`poisonNova` art), the poison catapult bomb, and Mon Super DC's chain. Only Mon
  Super DC's chain was seen in game. The cloud had been given a bomb explosion (`expansion_fire_trauma_xplosion`,
  D2R's `mist_fade_orb` draws nothing), a bright blast on each of about 46 pieces a cast, so it is now a spec row:
  `mxl_fx_mistfadeorb`, once at 12.5 fps (AnimSpeed 8), own ramp tinted 1.8/0.75/0.4 (untinted it read pale pink-grey
  next to classic's orange-red mist). 0.11 MB. The ghost itself is D2R's `redemption_ghost`, smaller than classic's.
- **Overlays** `tempEmpower`, `tempEmpowerCast` and `totemXaura` also have capitals. Overlays are found by file name, so
  they may not be affected; not checked.
- **`stays()` and AnimSpeed** (tools/missile_looks.py; lane hdfx-campfire's note). Not the cause. Counting AnimSpeed
  (frames played = Range x AnimSpeed / 16) changes the answer for two rows only, `diseased cattle control` and
  `mon super dc control`, and neither's output (a spec row and a hand pick). It would also call the cattle row (5 s, a
  slow loop) a burst, so `stays()` is unchanged.

**Blast Wave by heading.** `blastwavemissile` and `dirgewavemissile` (`mxl_fx_soulforgenova_heading`) use `direction`
`heading` (section 15): each piece plays the art direction it travels in, so the dashes lie along the rings as classic's.
- `effect_flipbook` takes 16-direction art for heading: its first 8 directions are the 8-direction order (checked on
  SoulForgeNova: S's dash is flat below the anchor, W's upright to the left, and so on). No new script code: the heading
  code is section 15's.
- **`lift` 2.6.** The dashes lie up to about 20 classic pixels from the anchor in the direction of travel. At the default
  lift a southward dash was under the ground on the camera-facing billboard, and the near half of every ring was missing
  (`-015540-s7`). `lift` 2.0 brought the rings back whole (`-020351-s7`). With `size` 1.4 (and lift 2.6) the inner rings
  are nearly continuous and the outer rings show thicker dashes with smaller gaps (`-020719-s7`). The rings sit a little
  higher than classic's.
- Soulshatter (`coupdegracetile`) keeps the direction-7 atlas.
- Still different: the outer rings still show gaps between dashes where classic's join; the colour is a little paler.
- 8 directions cost 0.16 MB more (0.19 MB in all).

**Turret size.** The four turret rows are `size` 0.8: at 1 the crossbow spanned about 185 px at the check's zoom, at 0.8
about 155 px, as classic's (`-014935-s7`, media `turret_classic_old_new.jpg`).

**Size.** All classic flipbooks: 4,121,883 bytes compressed. `test_effects_classic.py`'s budget is now 4,500,000 (it was
4,000,000; the water snake's heading atlas had left 0.16 MB).

