# Changelog

Release notes of D2R-XL 2012, newest first. `tools/github_release.py` and `tools/package_release.py` read the section of the
version being released (docs/release.md).

## Unreleased

## D2R-XL 2012

### 0.1.31 (2026-12-04)

- **The Downloader is now the D2R-XL 2012 Launcher (0.1.8), signed by Wyrd.** New downloads are named
  `D2R-XL-2012-Launcher.exe` and carry a Microsoft-verified code signature (publisher Wyrd). An existing
  `D2R-XL-2012-Downloader.exe` offers the update when it starts and keeps its file name, so shortcuts keep working.
- **Get D2RLoader** now downloads D2RLoader 1.3.1-beta from our download host instead of opening d2rloader.net, which
  only offers 1.4 now.

- **Install D2RLoader works again.** D2RLoader's site no longer offers version 1.3.1-beta, the one
  the mod needs (its link now gives 1.4, which the mod does not support), so Install D2RLoader failed for new players.
  The downloader now fetches an unmodified copy of the official 1.3.1-beta zip from our download host, with the same
  size, SHA-256 and signature checks as before.
  - Your downloader offers the update to Launcher 0.1.8 when it starts: say Yes. An older downloader still installs and updates
    the mod, but cannot install D2RLoader for you; then update the downloader first, or download the zip by hand (see
    the release notes).

- **Seventeen of Median's own maps are repainted in HD graphics:** Duncraig, Cathedral of Vanity, Ureh, Fauztinville,
  Tran Athulua, Dimensional Sanctum, Kurast 3000 BA, Vizjun, Rathma Square, Island of the Sunless Sea, Welcome to
  Toraja, Welcome to Old Bremmtown, Welcome to Khalimgrad, Hole Level 2, The Proving Grounds and both versions of
  Azmodan's Reliquary. Their floors, walls, trees and roofs are no longer upscaled classic art but new HD paintings
  made piece by piece over the classic art, with the same shapes and colours.
  - The grey haze over these maps is gone: places that are black in classic are black again, and the floors match
    classic's colours.
  - Known limits: some thin details (bare branches, ropes) still look close to classic, and Dimensional Sanctum stays
    darker in HD than in classic.

- **Wall corners and doorways on these maps:** walls that ended in a straight cut with black beside them, at many
  corners, are now whole as in classic. Cathedral of Vanity's arched doorway beside the chapel and Tran Athulua's tomb
  stairs arch (a black gap before) are drawn too. Known limit: the doorways at the arrival in Ureh, Fauztinville,
  Vizjun, Rathma Square, The Proving Grounds and Azmodan's Reliquary are still missing in HD.

- **The minimap in Median's own areas also works in games that are not Reign of the Warlock games:** the wall lines
  added in 0.1.29 for Duncraig, Ureh, Fauztinville, Tran Athulua, Vizjun, Rathma Square, Toraja, Old Bremmtown and
  Khalimgrad were only in the Reign of the Warlock table, so in other games these minimaps stayed almost blank.

- **Lightning has its classic colours in HD graphics:** Forked Lightning and Tempest are deep blue instead of white,
  and Mind Flay is salmon-pink and red-violet instead of white-blue. The bolts keep D2R's shapes.

- **More skills show their classic picture in HD graphics** instead of an unrelated stand-in:
  - Bend the Shadows: a floating skull (D2R's own Baal spirit head). Miasma: a golden gore patch under the target.
  - Nova Charge: a blue column and burst on the caster. Mythal: a field of red sparkles. Rathma's Chosen: a pulsing
    blue-white ring. Abyss: a closing cloud of blue specks.
  - Merkabah: orange-gold fireballs instead of red ones (still a little smaller than classic's).
  - Great Hunt: tan-brown birds with big yellow bursts along their path, instead of fire bolts.
  - Beacon: the pulsing gold ring under the strike and the strike's flash, instead of a campfire.
  - Medusa: each water snake faces the way it travels, as in classic.
  - Avatar and Plague Avatar: the blue and the green winged angel. Fireball Sentry and the Chaingun sentinels: a
    crossbow turret at classic's size, instead of poison sparks.

- **Blast Wave no longer floods the screen in HD graphics:** it, Diablo's Blast Wave, Dirge and Soulshatter drew bright
  glowing balls with long streaks. They now draw classic's orange rings of dashes, at classic's size and timing.
  Known limits: the outer rings show small gaps, and the colour is a little paler than classic's.

- **The orc shamans' Super DC shows in HD graphics:** its red ghost rises and its orange-red mist spreads, as in
  classic. Before, HD drew nothing for it.

- **The Startled Witch and Vengeance have their own model in HD.** The silver-gray Witch is lit by the scene and
  translucent, and has a white cloud, a looping idle, and HD effects for the Terror warning and Deadly Pounce. Vengeance
  shares the body and cloud.
- **The Downloader is now the D2R-XL 2012 Launcher.** Same program, new name in its window and messages. An installed
  `D2R-XL-2012-Downloader.exe` updates itself as before and keeps its file name, so your shortcut keeps working; your
  install and settings stay as they are.

- **The Sorceress's Familiar is a black panther in HD graphics** (bug #624): it was a skeleton standing in a T-pose. It
  is a new 3D model with its own walk, attacks and death; the hostile black panthers use it too. Its coat looks a little
  lighter than the classic sprite.

- **Shatter the Flesh shows a cold cast in HD graphics** (bug #623): a white glow and a blue swirl round the sorceress,
  instead of fire. Legacy graphics are unchanged.

- **Eagle Stance and Guardian Spirits against the purify bosses** (bug #622): checked, and they work as in Median XL 2012
  v005. Nothing was changed.

### 0.1.30 (2026-11-23)

- **Enemy Health Bars no longer slows the game:** the bars' overlay redrew the whole screen on every frame, even with no
  bar shown and with the bars turned off. It now only updates where bars are, and does nothing while none show. This
  matters most at high resolutions: at 4K the game ran at about 36 FPS in town with the bars and 85 without them; at
  1600x900 each frame cost about 10 ms of extra processor time. Now the bars cost about as much as having no bars.

- **Two new keys for the health bars and the damage numbers:** in the game, open Options > Controls, find the category
  **D2R-XL 2012** and give a key to **Enemy Health Bars Mode** and **Floating Damage Numbers** (they have no key until you
  set one).
  - Each press of Enemy Health Bars Mode moves to the next of five modes: off; always, all monsters; always,
    uniques/bosses; when damaged, all monsters (the default); when damaged, uniques/bosses. "Uniques/bosses" are the
    monsters with an orange outline: unique, super unique and boss monsters, not champions.
  - Each press of Floating Damage Numbers turns the damage numbers (and the DPS counter) on or off.
  - A yellow line in the message area (bottom left in HD, top left in legacy graphics) says what you chose, for example
    "Health bars: when damaged, uniques/bosses". No line is shown while an NPC is talking to you, so the NPC's speech
    is never stopped.
  - Your choice works at once and is saved, so it is kept after a restart and after the downloader's Update and Repair.

### 0.1.29 (2026-11-22)

- **Twelve of Median's own areas get much sharper art in HD graphics:** Fauztinville, Tran Athulua, Duncraig, Cathedral
  of Vanity, Ureh, Dimensional Sanctum, Kurast 3000 BA, Vizjun, Rathma Square, Toraja, Old Bremmtown and Khalimgrad
  are still drawn from their classic art, now upscaled four times and lit by each area's own light. They are made for
  4K screens and also look crisper at lower resolutions. Cliff, kerb and ledge faces and the lower parts of walls,
  which HD used to leave out, are now drawn as in classic. The download is about 80 MB larger.

- **The minimap works in nine of Median's own areas:** in Fauztinville, Tran Athulua, Duncraig, Ureh, Vizjun, Rathma
  Square, Toraja, Old Bremmtown and Khalimgrad the minimap (Tab) was almost blank, as in classic Median, because no
  minimap lines existed for Median's own walls. Those walls now show, in HD and legacy graphics, and the legacy lines
  are brighter so they read as clearly as in HD. D2R's own areas are unchanged.

- **The Glowing Fungus is a 3D monster in HD graphics:** a model made for the mod, with its glowing cap and its own
  walk, attacks, getting hit and death. When it dies it falls limp on its side, with its cap still attached and its
  glow gone. Legacy graphics are unchanged.

- **The Stat Book no longer leaves a crash report each time you enter a game:** a check while setting up its pages
  read a place in memory it should not have. The game did not crash, but the report was written each time.

### 0.1.28 (2026-11-21)

- **The Barbarian stances show their feathers in HD graphics:** Lion, Bear, Snake, Eagle and the other stances now have
  Median's dark swirling feathers round the barbarian for as long as the stance is on, as in legacy graphics, with a
  faint tint of the stance's colour. Before, HD showed nothing.

- **Stat points are no longer spent by clicks on a Stat Book page:** while a page other than Character is open, the four
  + buttons under it take no clicks (HD and legacy graphics); on the Character tab they work as before.

- **Vendor Stock Refresh in legacy graphics:** the refresh button now also shows on the classic trade screen (G key), on
  the stone left of Buy in a gold-edged square like the other buttons, with or without Legacy 16:9. Gambling keeps its
  own refresh button.

- **A vendor's first greeting no longer closes the trade screen:** on a new character, picking Trade or Gamble while the
  vendor was still talking ("Oh, by the way...") opened the screen, but it shut when the greeting ended, and the Refresh
  button seemed to do nothing. The screen now stays open. A click while the vendor talks still only ends the greeting,
  as before; the next click on Refresh rerolls the stock.

- **Phalanx's golden archers show in HD graphics:** HD drew only small gold glows where legacy draws the lines of
  archers. They now play Median's own archer animation, as a bright golden spirit (also for the old Phalanx and the
  monsters that cast it).

- **Legacy graphics: the + buttons on the character sheet work again,** so stat points can be spent without switching
  to HD. The Stat Book's All Stats search box moved right of the + buttons.

### 0.1.27 (2026-11-21)

- **The Crystalline Flame Medallion can now be upgraded:** kill Imperius and Malthael on Destruction within 30 seconds
  of each other, then cube the medallion on its own (+3 to all skills, +50 to all attributes). The Avatars had also lost
  their aura and their counter on death in the port; three other monsters (Dark Convert, its old form and a goat priest)
  get back the properties they lost the same way.
- **Blink stuns again, and so do Bear Claw, Stampede, Rocket Bolt, Sunspear and Cherub Strike:** their stun length
  grows with the skill level as in Median 2012 (Blink: 0.6 s at level 1, 1 s at level 3). In the port they did not stun
  at all.
- **Damage numbers (Floating Damage) no longer crash the game under Proton / Linux:** when a Windows font is missing it
  uses its built-in font.
- **Four more of Median's own areas now look like classic in HD graphics:** Hole Level 2, The Proving Grounds,
  Azmodan's Reliquary and Island of the Sunless Sea are drawn from their classic art, with classic's light, instead of
  the D2R maps they borrowed. Hole Level 2 and The Proving Grounds are toned down to classic's colours: the area
  beside the floor is black as in classic, and the walls of The Proving Grounds stand out as they do there. Known
  limit: the light around the player is warmer than classic's near-white. The download is about 2.5 MB larger.
- **New bundled plugin: Monster Display** by CelestialRayOne (Bogdan Bulai,
  <https://github.com/CelestialRayOne/d2rloader_plugins>, MIT). In HD graphics, hovering a monster shows a wider life bar
  with its exact life, its level and type, its affixes, a row with its six resistances as your hits meet them (your
  −enemy resistance applied), and its immunities. Prime evils get a bar twice as wide. Legacy graphics are unchanged.
  Settings in `mods\mxl2012\d2rloader\config\celestialrayone.monster-display.toml`.
- **New bundled plugin: Vendor Stock Refresh** by RuffnecKk (<https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite>, MIT).
  In HD graphics every vendor's trade screen has a refresh button under the gold, as the gamble screen does: a click
  rerolls the vendor's stock, free of charge. Gambling keeps its own refresh. Legacy graphics show no button. Turn it off
  with `enabled = false` under `[plugin]` in `mods\mxl2012\d2rloader\config\ruffneckk-vendor-stock-refresh.toml`.
  Known issue: on a new character's first trade, the refresh button may not reroll the stock; it works from the next
  visit. While a vendor's first-meeting greeting is still playing (Charsi: "Oh, by the way..."), the button is missing
  and the trade screen closes when the greeting ends. Let the greeting finish before you choose Trade.
- **Don't want the health bars or the damage numbers?** Both are on by default and each has its own switch. Open the
  file in Notepad, change the line, save, and start the game again; Update and Repair in the downloader keep your change.
  - Health bars over monsters (Enemy Health Bars): in `mods\mxl2012\d2rloader\config\enemy-health-bars.toml`, under
    `[bars]`, set `enabled = false`.
  - Damage numbers over monsters and the DPS counter (Floating Damage): in
    `mods\mxl2012\d2rloader\config\ruffneckk-floating-damage.toml`, under `[general]`, set `enabled = false`.
- No new downloader: downloader 0.1.5 or newer installs this update.

### 0.1.26 (2026-11-18)

- Laughing Ghost and Rising Dawn now land where you click, as far as the edge of the screen, in HD and legacy graphics at
  any resolution (Laughing Ghost used to stop at its old distance). Rising Dawn now flies at a steady speed to the click
  and, by design, flies through monsters on the way and explodes at the click. In legacy graphics Rising Dawn's sun,
  explosion and shockwave are now drawn at the ground spot, so far casts show their explosion at the click instead of
  high above it or off the top of the screen. Still as before: on a far cast Rising Dawn's sun climbs high on its way (in
  the corner of the screen briefly above the top edge) before it comes down at the click. Pyroblast and Balefire are
  unchanged (bug #618).
- **Twelve of Median's own maps now look like classic in HD graphics.** Duncraig, Cathedral of Vanity, Ureh,
  Fauztinville, Tran Athulua, Dimensional Sanctum, Kurast 3000 BA, Vizjun, Rathma Square, Welcome to Toraja, Welcome to
  Old Bremmtown and Welcome to Khalimgrad are drawn from their classic art, with classic's own light, instead of the D2R
  maps they borrowed. All other areas are unchanged. Known limits: the light only partly matches classic on some of them
  (Ureh is darker, Tran Athulua brighter around the player), Cathedral of Vanity has a yellow haze, a few small wall
  pieces and the animation of animated floors are missing, and the art is soft above 1080p. The download is about 19 MB
  larger.
- **Bionetic Slam (Assassin) now looks like Median XL in HD graphics.** The flying orb, the burst and the white star are
  Median's own animations, upscaled, with the blue light they cast on the ground, instead of look-alike D2R effects. It is
  the first skill done this way; other skills and legacy graphics are unchanged.
- No new downloader: downloader 0.1.5 or newer installs this update.

### 0.1.25 (2026-11-18)

- **Downloader 0.1.6.** Downloader 0.1.5 offers this update when it starts and updates itself: say Yes. Uninstall now
  also offers to remove the downloader's own files (settings, log, downloads in `%LOCALAPPDATA%\mxl2012`; your save
  copies stay), and `--cli cleanup` does the same. The buttons use the free font Cinzel Decorative instead of Exocet,
  and the "report a problem" icon is our own. Everything in the downloader is now open source. This downloader (0.1.6)
  is not signed yet; code signing comes in a later version ([code signing policy](docs/code-signing-policy.md)).
- Holding Ctrl for stat ranges no longer blanks the "Reanimate as" line of uniques, runewords and set items: it now reads,
  for example, "(3-5)% Reanimate as: Crimson Templar". The game also no longer writes an error about it to its log
  (bug #617).
- Charm tab in legacy graphics: the stats now have a page of their own. Page 1 shows the charm grid, page 2 the stats
  list (18 lines at a time instead of a few, scrolled with the wheel or PageUp / PageDown). Switch with the two buttons
  next to the tab picture, or bind the new Controls action "Charm tab page". Long stat lines wrap onto the next line
  instead of running over the box. The grid page is shorter: the grid sits right under the tabs, with no empty area
  above it. HD graphics are unchanged.
- **Nine secret uniques can now drop.** Median XL 2012 had them in its files but never let them drop: Lady of Storms,
  Atomus and Bard's Joke (jewels), Grand Armor, Siggard's Revenge, Aeterna, Sword of the White Void, Fury of Hellfire and
  Soul Reaver. Each is rarer than any other unique of its kind. Lady of Storms is the rarest jewel of all and now needs
  level 40.
- **New bundled plugin: Damage Overflow Fix** by CelestialRayOne (Bogdan Bulai,
  <https://github.com/CelestialRayOne/d2rloader_plugins>, MIT). A hit or damage stat above about 8.4 million no longer
  wraps around to 0–2 damage; it is capped at 8,388,607 instead. Normal damage is exactly as before. Settings in
  `mods\mxl2012\d2rloader\config\celestialrayone.damage-overflow-fix.toml`.
- **New bundled plugin: Enemy Health Bars** by Graxy_TV (<https://github.com/graxytv/D2R-Over-the-Head-Health-Bars>,
  GPL-3.0, used with the author's permission). Health bars over damaged monsters in HD and legacy graphics (with or without
  Legacy 16:9; we added the legacy placement), with blue outlines for champions and orange for uniques and bosses. For bars
  on every monster, set `show_full_health = true` in `mods\mxl2012\d2rloader\config\enemy-health-bars.toml`. Its source
  and licence come with it in `mods\mxl2012\d2rloader\plugins\`.
- **New bundled plugin: Floating Damage** by RuffnecKk (<https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite>, MIT;
  based on locbones' D2RHUD and Fr4nsson's D2RDamageNumbers). The damage of each hit rises over the monster, and a small DPS
  counter sits at the bottom left. It works in HD and in legacy graphics, with or without Legacy 16:9; we added the legacy
  placement. In legacy graphics the numbers are 2.5 times their HD size (`legacy_text_scale` under `[appearance]`). The
  numbers use the font Cinzel Bold (The Cinzel Project Authors, SIL Open Font License). On by default; turn it off with
  `enabled = false` under `[general]` in `mods\mxl2012\d2rloader\config\ruffneckk-floating-damage.toml`.
- The 0.1.24 known issue "the left-click skill comes back as the normal attack after Save and Exit" (bug #616) was a
  test mistake, not a game bug: the test gave its character a skill of another class, which the game never saves.
  A skill of your own class on left click is kept by Save and Exit, as before.
- Developer menu: uniques and set items now come with their maximum number of real sockets, like normal items (for
  example Facebreaker "Socketed (4)"). Before, Facebreaker showed "Max Sockets: 4" but had no sockets, so nothing could
  be put in. Drops are unchanged.

### 0.1.24 (2026-11-16)

- Potion belt: each belt column now really shows a number (earlier versions announced it, but nothing appeared on
  screen). The number is how many potions are in that column, for example 4 when a 4-row column is full. It sits on the
  bottom cell of the column, to the right of the hotkey letter, in white, and turns red at 1 and 0. It stays visible
  when the belt is opened. Works in HD and legacy graphics.
- Potion belt: how many more of each column's potion you carry in the inventory (what the belt refills from) shows as
  "+17", "+0" and so on. In HD it is a small gold line just above the belt, one number over each column; in legacy
  graphics it sits at the top right of the column's bottom cell.
- **Every skill you can cast now works on left click too.** Pick it in the left skill menu as you would on the right:
  class skills, item charges and oskills, and the common skills. Still right-click only: the Barbarian's Stances (auras,
  which the game runs from the right button only), skills cast on a corpse (the Necromancer's totems, Fairy Ring,
  Spirit of Vengeance, Engorge, Cold Blood, Raise Skeleton: the game's left click picks no corpse) and the Identify /
  Town Portal scrolls and books. Passives stay off the buttons.
- **New skill: Move Only**, on both skill menus of every class (old characters too), free: no skill point, no tree slot.
  A click on the ground walks or runs there; a click on a monster walks up to it and stops, with no attack and no mana
  spent. Put it on left click to walk through a crowd and keep a skill on the right. Named in all 13 languages, with a
  running-figure icon. More in docs/left-skills.md.
- Laughing Ghost now explodes where you click instead of always at the same distance. Clicks farther away than
  the old distance explode at the old distance, so its reach is unchanged. Damage is the same; a near click simply
  explodes sooner.
- Charms tab (HD): the grid's cells show again with many charms. They were missing once the stat list grew longer
  than its box (bug #615).
- Charms tab: a new button at the top right of the stat list switches between "all stats" (the sum of your charms, as
  before) and "by charm" (each charm under its name, in grid order, with its own stats; charms that do not count are
  grey and marked "(inactive)"). The choice is kept in `invtabs.toml` (`summary_list`) and comes back on the next game.
  Works in HD and legacy graphics; also in the console (`invtabs list all|charm|toggle`) and as an unbound Controls
  action. The gamepad view keeps the sum.
- HD skill effects closer to legacy:
  - Thunderstone: the thrown orb is a grey stone with lightning crackling around it instead of a glowing ball that
    looked like magma.
  - Faerie Fire: the monsters near the druid glitter with rainbow sparkles, as in legacy, instead of small fire-arrow
    bursts.
  - Poison Flash: the green flash is about three times bigger and covers the monsters it hits, closer to legacy's small
    nova.
  - Retaliate: the shockwave uses a small sparkle, as in legacy, instead of a bright ball of lightning.
  - Rapture: walking leaves a trail of blue mist on the ground in HD, like legacy's blue trail; HD drew no trail before.
- Buff HUD 1.2.0 (the buff icons; Buff HUD is by Lukaszpg, <https://github.com/Lukaszpg/d2rl-buff-hud>):
  - The buff's name shows again when the cursor is on an icon, in HD and legacy graphics, without colour codes.
  - Harmful effects on you show too: curses (Amplify Damage, Decrepify, Lower Resist, Nightmare, Dazzle, Blood Mana,
    Terror and others), poison, burning, freezing and chill, stun and slow. They sit by the mana globe in red frames, with
    their time left and their name on hover; your buffs stay by the life globe.
  - Hold Left Ctrl and drag an icon to move its group; buffs and harmful effects move on their own and the click does not
    move your character. The spot is kept in `buff-panel.toml`, once for HD and once for legacy graphics, and stays on the
    screen after a restart or a resolution change. `reset_buffs = true` / `reset_debuffs = true` there, or the console
    command `buff-panel reset` (`buff-panel reset buffs`, `buff-panel reset debuffs`), puts them back by the globes.
  - In legacy graphics the icons are half their old size, with smaller timers and names. HD is unchanged.
- **The Stat Book in legacy graphics.** The classic character sheet now has the Stat Book too, drawn in the classic look:
  tabs along the top of the sheet, the themed pages, All Stats with its search box and the arrows that open a line's page,
  and an arrow next to the stat points that opens All Stats. Your name and class sit just below the tabs. The top/side
  button is in the top-right corner of the sheet; with side tabs the book opens as its own panel on the right half of the
  screen. Switching between HD and legacy (G) keeps the page you were on, also with the sheet open. The values are bright
  and in the HD page's colours (white, red below zero, gold at a cap, light grey at zero, the elements in their colours),
  right-aligned inside their boxes.
  In legacy, a few long stat names in the two-column rows take a short form so they fit the classic font (for example
  "Minion Res." for Minion Resistances, "Life Leech" for Life Stolen per Hit).
- D2R Advanced Stats (the Stat Book for plain D2R) 0.1.2 has the same legacy Stat Book.
- Known issue: after Save and Exit, the skill you put on left click may come back as the normal attack; pick it again
  in the left skill menu (bug #616, being looked at).

### 0.1.23 (2026-11-15)

- **New: the Stat Book.** The HD character sheet gets tabs: Character (the sheet you know), Offense, Spells, Defense,
  Resistances, Skills & Procs, Utility and All Stats. Each page lists the stats the sheet never showed, with your current
  values (grey at zero, red below zero, gold at the cap), including Chance to Block as the game computes it. All Stats has
  every stat you have in groups, with a search box: type and the matching lines light up; the arrow on a line opens the
  page that has it. The arrow on the sheet that opened the Advanced Stats panel now opens All Stats. On a gamepad switch
  pages with LT / RT (LB / RB with Controller QOL). Legacy graphics keep the classic sheet.
  The Stat Book is also released on its own for plain D2R as D2R Advanced Stats
  (<https://github.com/Nugwa628/d2r-advanced-stats>).
- The Stat Book can show its tabs down the side: the book then opens as its own panel next to the character sheet (where
  the Advanced Stats panel was), and the sheet keeps its normal page. Switch with the small button in the top-right corner
  of the book's page, or with the "Stat Book: Top/Side Tabs" key in Options > Controls (no key by default). The choice is
  saved in `statbook.toml` (`tabs = "top"` or `"side"`). Top tabs stay the default; the controller sheet always uses them.
  The standalone Stat Book plugin on plain D2R has the side panel and the button too.
- The character sheet shows Magic Resistance and Physical Resistance next to the fire, cold, lightning and poison
  resistances, in HD, legacy graphics and the controller sheet. The numbers are what the game applies: physical at most
  50%, magic at most 75% plus maximum magic resistance (never above 95%); gold at the maximum, red below 0.
- The difficulties carry Median XL's names again: Hatred, Terror and Destruction instead of Normal, Nightmare and Hell,
  on the difficulty buttons, in the create and join game panels, on the automap and in the "must kill Baal" join
  messages. Items, monsters and skills with "Hell" or "Nightmare" in their names keep them.
- The big red text on entering an area now names the area as Median XL does, as the automap already did: "Entering
  Duncraig" instead of "Entering The Cave Level 2", also Ureh, Fauztinville, Vizjun, the Secret Cow Level and the other
  renamed areas (17 in all), and "Welcome to Toraja" (Old Bremmtown, Khalimgrad) in the three Hell areas. HD and legacy
  graphics.
- Without Reign of the Warlock the stash's Gems, Materials, Runes, MEDIAN and ORBS tabs no longer open: the tab stays closed and a large red banner in the middle of the screen (over the stash) says for a few seconds that the tab needs Reign of the Warlock; the message log says it too.
- Without Reign of the Warlock items can no longer go into those tabs while they are closed: the Send to stash button is greyed (its tooltip and a click say that it needs Reign of the Warlock, with the same banner), and Ctrl+click or the gamepad's deposits put nothing there. With Reign of the Warlock nothing changes.
- The Send to stash and Charms buttons in the HD inventory have new HD art in the style of D2R's own buttons (stone rim,
  dark inside, a gold arrow going into a chest and a blue charm) instead of the flat low-resolution pictures.
- The Advanced Stats panel (HD graphics, the arrow on the character sheet) is sorted into groups with headings: Offense,
  Spell Damage, Defense, Resistances, Speed, Life & Mana, Attributes, Skills, Summons and Other.
- The Advanced Stats panel now shows your chance to avoid damage (Perfect Being and other avoid sources), elemental damage you
  add, attack and movement speed from skills, defense against melee and missiles, "Total Character Defense = 0", bonus attack
  rating, increased maximum life and mana, all skills, mana when struck, and the energy and strength spell damage factors.
- The Advanced Stats panel updates while it is open: casting a buff such as Ecstatic Frenzy adds or removes its lines at once.
- The Advanced Stats panel reads Median's own stats (crafting points, spell damage factors, minion bonuses and others, 33 lines)
  from the right place: before, those lines could stay hidden or show the number of an unrelated stat.
- The resistance rows on the character sheet and the grouped Advanced Stats panel now come from a plugin of their own, the
  Stat Book (`d2rloader/plugins/statbook.dll`, settings in `d2rloader/config/statbook.toml`): each can be switched off there.
- The third row of resistance boxes on the HD character sheet no longer repeats the Cold / Poison row's stone, and the
  ledge under it is no longer squashed.
- HD skill effects closer to legacy:
  - Carpet of Spiders: small spiders now spread from the target instead of a fan of blades flying out of the character.
  - Rapture: the aura ring is blue instead of rainbow.
  - Hammerstrike: a thin ring of sparks instead of a blinding white disc.
  - Hive: the buff now shows a pale wind around the character.
  - Faerie Fire: the buff now shows a rainbow ring under the druid.
  - Quill Storm and Egg Trap: the quills are big enough to see, so their red hit glows no longer appear from nowhere.
  - Laughing Ghost: the ghost is visible.
  - Egg Trap: the egg bursts as a small dark splat instead of a fiery explosion.
- HD looks of more skills:
  - Singularity: a large dark purple cloud over its area instead of lightning strikes and an orange blast.
  - Wychwind: thrown knives instead of pale shurikens, with a darker glow where they hit.
  - Beacon: its blast flies outward like Exploding Arrow's instead of red lightning rays.
  - Storm Crows' knives, Widowmaker's bolts, Barrage's and Phalanx's arrows, Fireball Sentry's explosion and Broadside's
    daggers appear where they are made instead of flying out of your character first.
- The Sacrifices' corpses say "Help us" again instead of "Over here".

### 0.1.22 (2026-11-13)

- **Downloader 0.1.5.** Your downloader offers this update when it starts: say Yes. This release needs it; an older
  downloader updates itself first and then installs 0.1.22.

- The downloader now uses files.wyrd.games; existing installs switch automatically.

- Updating the mod no longer deletes plugins you added yourself: the downloader replaces and removes only the mod's own
  files in `d2rloader\`, your own plugins and their settings stay.

- Auto Belt Refill is no longer tied to one game build: it finds the game code it needs when the game starts, and turns
  itself off cleanly if it cannot find it.

- Fauztinville and eight other hand-built maps now look flat in HD graphics, the way they look in classic graphics: Duncraig,
  Tran Athulua, Vizjun, Ureh, Rathma Square, Toraja, Old Bremmtown and Khalimgrad. Only their walls, trees and other
  upright pieces stand; stairs, kerbs, low edges and floor markings are painted on the ground, and pillars, benches and
  slabs no longer stick out of the floor or stand in the way. The black void around Fauztinville is black in HD too.
  Where you can walk is unchanged. Rathma Square and Khalimgrad still look plainer than in classic; they will get more work.

### 0.1.21 (2026-11-12)

- New in-game wiki: press J in a game (rebindable in Options > Controls, "Wiki"). It lists the mod's uniques, sets, runewords, gemwords, base items, cube recipes, monsters, skills, ubers and guide pages, with a search by name or by stat, categories, and links between entries. It works offline, in single player and multiplayer, and needs HD graphics. See [docs/wiki-guide.md](docs/wiki-guide.md).


### 0.1.20 (2026-11-12)

- The mod runs on Diablo II: Resurrected 3.4 as well as 3.3, with the same D2RLoader 1.3.1 and the same download. On D2R 3.4
  D2RLoader 1.3.1 shows its own notice "This D2R version hasn't been fully tested yet" at each start: click OK, or tick
  "Don't remind me again for D2R 3.4" once. Characters made on 3.3 load on 3.4.

- The mod and the downloader no longer require a game version or build number. The plugin checks the game code that is
  running instead; with a D2RLoader version it does not know yet it shows "this D2RLoader version is not supported by the
  mod yet" and turns its engine changes off. The downloader shows the D2R version it finds and never blocks Install or Play
  for it. Update the downloader: older ones refuse to start the game on D2R 3.4.

- **Downloader 0.1.4.** Your downloader offers this update when it starts: say Yes. Downloaders up to 0.1.3 refuse to start the game on D2R 3.4.

- **New charm inventory: Inventory Tabs replaces CharmInv.** The charm inventory is now our own plugin, built on
  wild-healer's Player Page Host and Charm Inventory (<https://github.com/wild-healer/D2R-Tools>), used with his
  permission. Thanks to Dimentio for CharmInv, which the mod shipped in 0.1.19.
  - **Your charms stay.** Charms you kept in CharmInv's inventory are in the new one, in the same cells. Nothing to do,
    nothing is moved or lost.
  - **Bigger: 10 x 6** cells instead of 10 x 4.
  - **Charm summary** at the top of the charm inventory: the total bonuses of the charms that count, in the game's own
    wording. Charms you cannot use yet (level requirement) are left out. Scroll it with the mouse wheel (HD graphics) or
    Page Up / Page Down (classic graphics).
  - **Classic graphics** have their own charm panel now (the Charms button on the classic inventory, X to close).
  - **Gamepad:** "Charm Inventory" is a tab of the gamepad menu after Inventory, with the summary on top. Move charms to
    and from your backpack with A. The gamepad summary shows its first 20 lines, and there is no one-button transfer
    like CharmInv's LB + X yet.
  - **Ctrl+click** a charm in your backpack while the charm inventory is open to move it in, and a charm in the charm
    inventory to move it back.
  - **Multiplayer (TCP/IP):** the charm inventory works for players who join a game: the hosting game carries out every
    move. If the host's charm inventory is set up differently from yours (another size in the settings file), yours is
    take-out only in that game and says so at its top: you can take charms out, but not put them in.
  - Charms still work from the normal inventory too, as in Median XL 2012.
  - Settings: `mods\mxl2012\d2rloader\config\invtabs.toml` (the size, the inventory button, and a key you can bind
    under Options > Controls).
  - **Updating by hand** (unpacking the 7z over an older install): delete `d2rl-charm-inv.dll` and `d2rl-charm-inv.mpq`
    in `mods\mxl2012\d2rloader\plugins` and `charm-inv.toml` in `mods\mxl2012\d2rloader\config`. The downloader does
    this for you.
  - Not there yet: a second copy of the same unique charm (for example two Butcher's Tooth) cannot be put into the
    charm inventory, as before; the first one counts. More tabs (maps, potions and so on) are prepared but not switched
    on.

### 0.1.19 (2026-11-11)

- Removed personal stash page 2 to make room for Charm Inventory. **Items left on that page are deleted when updating from older alpha builds**; recreate them with the developer menu if needed. Other storage is kept.

- New: **CharmInv** by Dimentio, D2RLoader's author, ships with the mod: a charm inventory of 10 x 4 cells. Open it with
  the button on the inventory panel or a key you bind (Options > Controls: Open Charm Inventory); HD graphics only for
  now. It takes every Median charm
  (small, medium, large and crafted charms, trophies, Sunstones, quest and challenge charms, the Scroll of Summoning) and
  nothing else. Charms give their bonus there and, as before, in the normal inventory. Settings in
  `mods\mxl2012\d2rloader\config\charm-inv.toml`.

- You can now carry more than one copy of the same unique charm, relic or quest charm in the inventory (for trading). Only
  one copy gives its bonus: the one in the charm inventory, otherwise the top-left one in the inventory. The other copies
  are shown red and give nothing until the active copy leaves. The charm inventory still holds one copy of each.

- The Warlock has its own skill tree in classic graphics (G), in Median's look: Median's stone, skill boxes and arrows laid
  out on the Warlock's real skill positions and prerequisites, its own skill icons, and tabs named for their pages (Chaos,
  Eldritch, Demon from top to bottom). Before, it showed the Necromancer's old tree with Druid icons, and the top and bottom
  tab names were swapped.

- With a controller, the skill trees of the seven Median classes now draw a socket under every skill and arrows only between
  skills that need each other, instead of the original game's empty sockets and stray arrows.

- Developer menu: the panel is wider and every tab, filter and row fits on one line (long area and Cornerstone of the World
  rows included). Spawned items with sockets now show "Socketed (N)" and take gems, runes and jewels.

- Legacy graphics: the limit on how many sprites one screen can draw is raised from 3000 to 12000, so walls, monsters and
  missiles no longer vanish on very crowded screens (heavy proc builds, large packs). This is the new `drawcap` plugin that
  ships with the mod; settings in `mods\mxl2012\d2rloader\config\drawcap.toml`.

- Stash: on the MEDIAN, ORBS, Materials, Runes and Gems pages the cell frames now sit exactly on their slots, in HD and
  legacy graphics. Before, neighbouring cells were a few pixels off from each other and from the page art.

- HD: the character sheet's Advanced Stats panel now lists Median's stats (111 of them, in the order of Median's own stat
  list) with the same wording as item tooltips. Twelve are always shown; the rest appear when the character has them. In
  legacy graphics there is no button for this panel yet.

- Known issues: the charm inventory has no panel in legacy graphics yet. With a controller, the Send to stash button on
  the inventory may not be reachable since the charm inventory tab was added (mouse works). The charm inventory page
  itself takes one copy of each unique charm; extra copies go in the normal inventory.

### 0.1.18 (2026-11-10)

- New developer menu, single player only: press Ctrl+F12 in a game (rebindable in Options > Controls). Spawn any unique, set item, charm, quest item or base by name, get a runeword kit (the base with sockets and the runes), travel to any area by name, raise your level, unlock every waypoint. See `docs/dev-menu-guide.md`.

- In HD, where Median's own wall art meets a D2R wall, a stone post or pillar now covers the seam, sized to the wall, on
  Tran Athulua (`desertpeak`), Old Bremmtown (`borgir`), Kurast 3000 BA (`excelsior3`), Rathma Square (`moskvich`), Toraja
  (`macumba`), The Proving Grounds (`dungrm6a`) and Khalimgrad (`charismatic`). Median's wall art on those maps is also toned
  to the colours of the D2R walls beside it. Fauztinville (`cypherpunk`) gets the toning but no posts, as the map is already
  at its limit.

- The HD main menu has a larger, centred three-line credit: "Median XL 2012", "By BrotherLaz", "(D2R Fan Port)".

- In HD, about 170 skill and monster effects changed size or picture to sit closer to their classic art. Among them, Miasma no longer throws lightning sparks and Soulshatter's rings are orange instead of bright yellow.

- In HD, more skills now look close to their classic picture: Buckshot's muzzle flash no longer throws a tall pillar of light, Holy Trap shows its flash again when it is laid, Psychic Scream has its wide ring, Moonbeam its long beam, Hypnotoad Prince its blue clouds, Wychwind its knives, and Queen of Blades, Seismic Charge, Phalanx and Egg Trap have bigger blasts (still orange where classic is red).

- In HD, about 150 more skills, monsters' skills included, now show a picture where part or all of their effect was missing: among them Egg Trap,
  Lava Pit, Rising Dawn, Beacon, Moonbeam, Great Hunt, Thunderstone, Holy Trap and Meteor Shower. Effects that stay on the ground no longer vanish right after
  they appear. Colours are only close for now and will be matched later.

- In HD, the walls of Median's own maps now follow the classic walls as whole wall lines built from D2R's own wall pieces, with
  gateways and doors where the classic map has them and walls as tall as in legacy. Duncraig's (`epicwhiners`) monastery front, which was only
  ivy and low stones, now stands as a full wall with its two arched gates.
- In HD, walls that were knee-high or missing on Median's Kurast and docktown maps now stand at full height with Median's
  own wall art where D2R has no matching wall: Tran Athulua (`desertpeak`), Fauztinville (`cypherpunk`), Kurast 3000 BA
  (`excelsior3`), Rathma Square (`moskvich`) and Old Bremmtown (`borgir`). Fauztinville now gets the same whole wall lines as
  the other maps. In The Proving Grounds (`dungrm6a`) the red brick arch is back, and the stairs of Khalimgrad
  (`charismatic`) show as steps instead of flat floor. The HD download grows by about 9 MB.
- In HD, projectiles that used to fly invisibly now draw: Flamefront, Pyroblast, Forked Lightning, Tempest and about 150 others. Blast Wave shows its expanding fire rings instead of a white flash. Forked Lightning and Tempest are white in HD (blue in legacy).

- Every crafting shrine now has one more line in its tooltip, in blue, naming what its Cube recipes give, for example
  "Cube: Strength, Crushing Blow". The name, charges and verse stay as they were.

- HD graphics: your weapon and shield no longer appear on you while you are in Trap Rat, Treewarden, Deathlord or Cow Disguise
  form. Legacy graphics already hid them.

- The five act towns now show their whole map as soon as you arrive, with no key press. Everywhere else, L still reveals the
  current level.

- Elixirs now have a liquid colour of their own in HD and legacy, also those already in your stash: Fire red-orange, Cold ice
  blue, Lightning yellow, Poison green, Experience violet, Greed magenta, Wealth gold, Strength crimson, Dexterity teal, Energy
  deep blue, Vitality orange, Adrenaline hot pink, Concentration grey-blue, Power white, Love pink, and the Greater ones a
  brighter shade: Experience blue-violet, Greed bright purple, Wealth pale gold, Strength bright red, Dexterity mint, Energy
  sky blue, Vitality peach. Names, effects and ground pictures stay the same.
- Crafting shrines now have a colour of their own in HD and legacy inventory/stash views, at every charge count:
  Creepy: dark red; Abandoned: light grey; Quiet: light blue; Eerie: dark purple; Weird: crystal red; Gloomy: dark
  blue; Tainted: dark green; Fascinating: orange; Ornate: light gold; Sacred: crystal blue; Shimmering: white;
  Mysterious: light purple; Spiritual: light green; Magical: crystal green; Enchanted: light yellow; Divine: bright
  white; Hidden: light red; Stone: dark grey; Religious: dark gold; Cryptic: dark yellow. Names, tooltips and
  ground pictures stay the same.

- **Fallen Wolf Riders and Wyrdwolves no longer stay standing after they die in HD** (bug #560). They looked like werewolves in HD and
  stood on after their death (Kurast Bazaar, Travincal, the Act 3 dungeons and the Act 5 temples). They now look like a grey wolf
  that dies and fades as the Druid's spirit wolf does. Legacy graphics were not affected.
- Map: **L** ("Reveal Level Map" in Options > Controls) now reveals the current level's map whenever you press it, right
  from the start of the level, in every level including the towns. The explored percentage and the 70% you had to explore
  first are gone: they did not match the map, in the sewers and catacombs and in small levels (bug #559). An old
  `threshold` line in `d2rloader/config/mxl2012-core.toml` is ignored; `exclude = [...]` there still turns the key off for
  the levels you list.
- HD walls: the wall-scene build now measures how tall the generated HD walls are against the legacy walls on every map and stops when a map falls below the range of D2R's own maps. Duncraig and Tran Athulua are known to be below it (their HD walls are missing or much lower than in legacy, bug #561) and are listed as known issues until they are fixed. No change in game.

### 0.1.17 (2026-11-08)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

- **Controller support: PyreFly's Controller QOL Updates now ships with the mod** (by **PyreFly**,
  <https://github.com/Pyre-Flies/D2R-Mods>, shipped and adapted with PyreFly's permission). With a gamepad: hold LB near
  items on the ground to see their buttons and pick one up with LB + that button; LB + A / X / Y act on the item in focus
  (identify, move between inventory, stash and Cube); with the stash open, hold LB and click L3 to put your gems, runes, materials and
  Median's elixirs, signets, trophies, shrines and Mystic Orbs into their stash tabs, including MEDIAN and ORBS; LT / RT page
  through the stash tabs and LB + LT / RT through the shared pages. The right stick aims skills, with a skill list made for
  Median XL 2012 (R3 on a skill in the skill tree turns its aiming on or off; your choices are kept across updates). Its
  belt shortcuts are off, so Auto Belt Refill keeps your belt. Settings: `mods\mxl2012\d2rloader\config\controller-qol-updates.toml`.
  Mouse and keyboard play is unchanged.
- Gamepad UI: the inventory now fits Median's 10 x 6 backpack inside its frame (the last rows and the right column no
  longer spill out) and has the Send to stash button next to the gloves; gold sits next to the boots (bug #556).
- Gamepad UI: the stash has all seven tabs, including MEDIAN and ORBS, with Median's Gems, Materials and Runes pages,
  and the backpack beside it shows in full (bug #557). Moving between the tabs with LT / RT has not been tested with a
  real gamepad yet.
- Stash: the Materials tab's Vanilla page no longer raises engine errors on every frame while it is open.
  Its empty slots for D2R-only items (keys, organs, essences, Worldstone shards and the like, none of which exist in Median)
  are gone; the three slots for items Median has stay (bug #548).

**Known issues:**

- With Controller QOL Updates loaded, opening the stash by clicking the chest can log engine warnings (bug #558). It does
  not crash the game.
- The LB + X / A / Y item shortcuts and right-stick aiming are new: feedback is welcome.

### 0.1.16 (2026-11-07)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

- Clearer text in legacy graphics: **press Ctrl+F in legacy graphics** to turn on the clear fonts (thinner, sharper
  digits and letters in panels, item text and titles); press it again to turn them off. The key is under Options >
  Controls > "Clear Legacy Fonts". It applies at once and is saved in `mxl2012-core.toml` (`[fonts] legacy_clear_fonts`,
  off by default). Dialogue, quest and chat text keep the original fonts to avoid the reported crash. Thanks to GeorgiaBoy
  for finding and testing the fix.

**Fixed:**

- Ctrl-clicking an item from the inventory into the stash now flashes the tab it went to (HD graphics). Orbs flash the ORBS tab and elixirs,
  signets, trophies and shrines the MEDIAN tab, where before every one of them flashed RUNES.

- "Send storable/stackable items to stash": in a classic or expansion game the button is greyed (those games have no
  Gems / Materials / Runes / Median / Orbs stash pages to send to), but clicking it only clicked and its tooltip never
  showed, so it looked broken. Now its tooltip shows, and a click says in the chat why it cannot send. In a Reign of the
  Warlock game the button works with the stash open or closed, on any tab, in HD and legacy graphics (also 16:9), and
  sends Mystic Orbs and Elixirs into their Median / Orbs slots (#554).

- HD graphics, Fauztinville: the wide stone stairs at the arrival and at the walkway crossings are drawn as stairs again
  instead of flat floor, and more of the small wall details (buttresses, gargoyles, caps) are back.

### 0.1.15 (2026-11-07)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

- Ctrl stat ranges are back. On some items with automagic mods a few range lines show twice (a D2RLoader issue).
- The downloader updates itself to 0.1.3 first. It turns the Ctrl stat ranges back on once (older downloaders turned
  them off); after that, your own `item_stat_ranges` setting is kept.

**New:**

- The mod now comes with **Auto Belt Refill** by **jaycachou-svg** (<https://github.com/jaycachou-svg/auto-belt-refill>,
  v0.35.9, shipped and adapted with the author's permission). It refills your potion belt from the inventory: by itself a
  moment after you drink, and in one go on a key you bind under Options > Controls (Refill Belt; no key is set by default).
  Each belt column refills with exactly the potion in its bottom slot (a Healing Potion column gets Healing Potions, a
  Greater Mana column Greater Mana Potions); to change a column, put another potion at its bottom. A completely empty column
  gets nothing until you put a potion there yourself. A small number on each column shows how many of its potion you have
  left (inventory and belt), red at 0, in HD and legacy graphics. Elixirs and the Goodberry are never moved.
  It knows the belt sizes of Median XL 2012's own belts (2, 3 or 4 rows by grade). Set fixed columns, or turn it off with
  `enabled = false`, in `mods\mxl2012\d2rloader\config\auto-belt-refill.toml`; updates keep your changes. Thanks to
  jaycachou-svg for the plugin and the permission.

- Map: once you have explored 70% of a level, press **L** (Options > Controls: "Reveal Level Map") to reveal the rest of
  that level's map. A chat line tells you when it is available. Not in towns. The share is set in
  `d2rloader/config/mxl2012-core.toml` (0 = always, 101 = off).

- The automap (Tab) shows the area level, e.g. "Area Level 75", under the area name at the top right: the
  monster level of the current area in the current difficulty (HD and legacy graphics).

**Fixed:**

- HD graphics, the Crypt: the low rock barricades are low rubble walls again instead of tall town walls, the stone arch
  near the entrance is an arch instead of two shelf-like walls, and the iron fences no longer float above the floor.

- Stash: hovering an item on the Gems, Materials, Runes, Median and Orbs tabs now shows its whole description, as in
  the inventory. Each Mystic Orb shows what it adds, so the orbs can be told apart.

- Fixed multiline skill descriptions and flavor text reading backwards (including Batstrike, Dark Summoning and Bloodbath), keeping each line’s color.

- HD graphics: Celerity no longer draws fiery streaks across the screen, and Mephisto's Lightning Arena, Mythal and
  Countdown use lighter effects (no white screen flash, far fewer explosions).

- HD: Tran Athulua's walls are back. Its ruin walls were drawn sunk into the floor, so the area showed floor only; the
  same fix brings up a few sunk walls in Kurast 3000 BA, Fauztinville and Rathma Square. The corridors west of the Tran
  Athulua arrival, which still showed open floor with a few broken wall stubs, are now closed by walls as in legacy. The
  short wall behind the braziers at the arrival still shows as pillars.

- HD: Fauztinville's walkways no longer have walls standing on both sides: the back sides of terrace walls are gone, as in
  classic, and many of its stairs are back. Kurast 3000 BA's sunken courtyard at the arrival is no longer fenced by those
  walls either. Still open: the wide staircase at the Fauztinville arrival is drawn as flat floor.

### 0.1.14 (2026-11-06)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**New:**

- Reign of the Warlock games: the stash has two more tabs, **MEDIAN** and **ORBS** (legacy graphics: PERSON / SHARED / GEMS /
  MATS / RUNES / MEDIAN / ORBS). MEDIAN holds the elixirs and Goodberry, the signets and packs (Moon Symbol, Boom!, Signet of
  Skill, Apple), the uberquest trophies and the 20 full shrines; ORBS holds the 100 Mystic Orbs. The Materials tab gets a
  Vanilla / Median selector: the Median page holds the oils and catalysts, arcane crystals and shards and the cube reagents
  (brains, Sacrificial Heart, Meditation Candle, sigils, Poser!), and D2R's own page stays as it was. Each item stacks in its
  slot like the runes and gems do; Ctrl-click puts it into its slot, and the "Send storable/stackable items to stash" button
  sends these items too. The Horadric Cube stays on both Materials pages. Used shrines stay ordinary items. Classic and
  expansion games keep Personal and Shared only; with a gamepad the stash stays D2R's. Your stash from 0.1.13 loads unchanged.
  **Do not go back to 0.1.13 or older after putting items into the new slots:** older versions delete those stacks when the
  character loads (#545).
- Buff HUD: Lightning Enchant, Cold Enchant, Shadowform, Lifeblood and Cow Disguise use fitting icons from Median's sheets
  instead of the question mark; the two enchants have distinct hover names.
- Legacy graphics: the small Horadric Cube window on the stash's Gems, Materials and Runes pages shows the cube's items, as
  HD does, scaled down on the cube's own 10 x 8 cells (it showed only the cube's cover). Hover for the tooltip, click to take
  an item, drop it on another cell, or Ctrl-click it into your backpack (#515).

**Changed:**

- Akara's "Reset Skills and Stats" is back to the usual rule: one respec per difficulty, the Den of Evil's reward. The
  unlimited respec up to level 100 from 0.1.13 is gone; Median's own respec item does the same at any level: the Token of
  Absolution (Belladonna), made in the cube from an Oil of Absolution and a rune.

**Known:** the life orb text staying at full (#547) is still not reproduced; please tell us if you see it. The gamepad
stash is not tested with the cube window. The first stash open can log a burst of item asserts in
d2rloader.log (#548, no crash, nothing lost, seen since 0.1.3). Life and mana leech on Nightmare and Hell is very small, as in
Median XL 2012 (#540). In HD, Median's runes still show their classic pictures scaled up and the HD pet row shows at most 9
icons (D2R's own limit).

### 0.1.13 (2026-11-06)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**New:**

- A "Send storable/stackable items to stash" button on the inventory (HD: the empty square at the bottom left; legacy
  graphics: next to the close button). One click puts every gem, rune and material in your backpack that has a slot on the
  stash's Gems, Materials or Runes pages into that slot, from anywhere, with the stash closed. A full slot (99) keeps its item
  in the backpack, and one line in the chat says what happened, for example "Sent 14 items. 3 stayed: stack full (El Rune,
  Chipped Ruby x2)." The button is greyed in classic and expansion games (no such stash pages) and, for now, when you joined
  another player's game.
- Akara's "Reset Skills and Stats" is unlimited up to character level 100: a character of level 1 to 100 can use it any number
  of times, on every difficulty, without the Den of Evil first. From level 101 the usual rule is back: one respec per
  difficulty, the Den of Evil's reward (a reward you have not used yet is still there). In multiplayer the host's game decides.
- The small Horadric Cube window on the stash's Gems, Materials and Runes pages (HD) shows the cube's items again, scaled down
  on the cube's own 10 x 8 cells: you can take an item out, drop it on another cell, or Ctrl-click it into your backpack.
  Legacy graphics still shows the cube's cover there (#515).
- Legacy graphics: empty slots on the stash's Gems, Materials and Runes pages are dimmed as in HD, so the slots that hold
  items stand out (#546).
- Buff HUD: the buff icons hide while the stash or the Horadric Cube is open, and while another panel (character, quests,
  waypoints, a vendor, inventory, skill tree) covers one of them; they come back when it closes. In legacy graphics that
  is every left-side panel, and the inventory or skill tree once six or seven buffs show; in HD the inventory stays clear.
  `hide_with_panels = false` in `mods\mxl2012\d2rloader\config\buff-panel.toml` keeps them shown.
- Buff HUD: Arcane (Elemental) Fury, Blades Of Light, Superbeast Neutral, Mark of the Bear and Mark of the Wolf show a real icon
  instead of "?" (their skills have none in Median XL 2012, so they borrow one from the mod's own icons: Elemental, Bladestorm,
  Superbeast, a bear and a wolf).
- Transmute with a key: bind D2RLoader's "Transmute Horadric Cube" in Options > Controls (group "D2RLoader"; no key by
  default). It works while the Horadric Cube is open, or a stash page with the cube window is open.

**Known:** a player saw the life orb's text stay at full ("Life: 970 / 970") while the orb was a third full (#547). We could not
reproduce it; if you see it, please tell us what you were doing and which plugins you use. The gamepad stash is not tested with
the new cube window. Life and mana leech on Nightmare and Hell is very small, as in Median XL 2012 (#540). In HD, Median's runes
still show their classic pictures scaled up and the HD pet row shows at most 9 icons (D2R's own limit).

### 0.1.12 (2026-11-05)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.12:**

- Legacy graphics on a 16:10 screen: the merc and summon portraits, the `/fps` text, the clock and the area name are no longer cut
  off at the screen edges. The classic picture is now widened to the shape of your screen (960x600 on 16:10, 1066x600 on
  16:9); a game in a window of another shape can set `aspect` in `legacy169.toml` (#544).
- The belt sorts Median's potions as in classic: the Experience and Greed elixirs, the Goodberry and Median's other belt
  potions no longer join the life (or mana) potion column. Each takes its own column and stacks only with itself; with no free
  column it goes to the backpack (#541).
- The Heretics of Act 4 (and the Heresiarch, Viletouch and the Cultists, which share their art) can be seen in HD: pale robed
  casters instead of a dark figure that disappeared on the ground. Classic graphics are unchanged (#542).
- Personal stash page 2 keeps the stash's tabs and gold box: it now opens inside the stash instead of replacing it. You can
  click Shared, Gems, Materials or Runes on page 2 again. Going back to page 1 no longer removes the large frame next to the
  stash. HD and legacy (#543).
- The Barbarian's spirits come back sooner: a spirit more than 20 sub-tiles away now stays behind only while the monster it
  hits is within 25 of you, and then for at most 4 seconds. In 0.1.11 a fight up to 40 away could keep one there for half
  a minute (#534).

**New:**

- Buff HUD: the mod now comes with **Buff HUD** by **Lukaszpg** (<https://github.com/Lukaszpg/d2rl-buff-hud>, MIT), in our
  fork for Median XL 2012 (<https://github.com/Nugwa628/d2rl-buff-hud>, branch `mxl2012`). A panel above the skill bar shows
  your timed buffs with a countdown: Median's skill buffs (Holy Armor, Judgement, Superbeast, Merkabah and the others),
  shrines, and the elixirs (Experience, Greed, Wealth, Power, Love, Concentration) with the elixir's picture. Hover an icon
  for the buff's name. It works in HD and in legacy graphics. To turn it off, set `enabled = false` in
  `mods\mxl2012\d2rloader\config\buff-panel.toml` and start the game again (the downloader keeps your copy of that file on
  updates). Thanks to Lukaszpg for the plugin and for the hover names (his pull request #6).
- Legacy graphics in 16:9: the mod now comes with our own D2RLoader plugin **D2R Legacy 16:9** (`legacy169.dll`,
  <https://github.com/Nugwa628/D2R-Legacy169>, MIT). The classic picture fills a 16:9 window: 800x600 shows as 1066x600, 640x480
  as 853x480; the side panels sit at the window edges and the bottom control panel stays 4:3 in the middle. HD is not changed.
  To turn it off, set `enabled = false` in `mods\mxl2012\d2rloader\config\legacy169.toml` and start the game again (the
  downloader keeps your copy of that file on updates).
- Reign of the Warlock games: Median's own runes (Sha to Sha'ad) and gems (Rainbow Stone, Onyx, Bloodstone, Turquoise, Amber)
  go into the stash's Runes and Gems pages and stack there like D2R's own, in HD and legacy graphics. Ctrl-click puts them
  in. Both pages are redrawn with room for them. With a gamepad the pages stay D2R's, without the new slots (stacks you
  already put there stay). **Do not go back to 0.1.11 or older after putting Median runes or gems in these pages:** older
  versions delete those stacks when the character loads (#545).

**Known:** life and mana leech on Nightmare and Hell is very small, as in Median XL 2012 (it divides leech by 100 and 200;
#540, checked against the original). The gamepad stash has no page arrows and no slots for Median's runes and gems. In
HD, Median's runes still show their classic pictures scaled up and the HD pet row shows at most 9 icons (D2R's own limit).

### 0.1.11 (2026-11-05)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.11:**

- The Barbarian's Guardian, Defender and Protector Spirit come back to you: a spirit more than 20 sub-tiles away teleports next to
  you, unless it is fighting a monster near you. After a fight they used to stay behind, 30 to 90 sub-tiles away (#534). Other summons and mercenaries are unchanged.
- Mercenaries use D2R's own AI settings: the Act 2 mercenary runs in to fight in melee and stays with you after a fight
  (it could lose you before). All mercenaries and summons were checked in game, in HD and legacy: they attack and follow
  (#534).
- The Fell Fiends' classic art has a new token (`FZ`, was `08`): a legacy game could ask for its files without the 0 and exit
  (#532). The crash was not seen here with the mod as shipped; the player's mod folder had another mod's D2RLoader files in it, so
  the mod's plugin did not load. Install D2R-XL 2012 into its own folder and do not copy another mod's `d2rloader` files over it.
- Legacy graphics (G) in Reign of the Warlock games: you no longer have to add `always_enable_rotw_legacy_graphics_keybind = true`
  to the mod's `d2rloader.toml` by hand. The downloader sets it on every install, update and repair, also in a file kept from
  an older install. A `false` there (set by hand or left by D2RLoader's template) becomes `true`, as the stat ranges
  setting is kept off. D2RLoader's own game-wide settings are not touched (#498).
- Cogs are yellow in HD as in classic, and so are the Cog shamans (#529). The other monsters with a classic colour of their own
  (Shadows, Lamias, Darklings, Daystars, the Thunder Bear, the Golden Calf and others, 60 in all) get that colour from a monster
  level now, so HD can draw it too. Cogs still cannot be healed. In Hell, Cogs and Cog shamans are still red in HD.
- The Horadric Cube window in HD matches classic Median XL's frame: its close button sits in the bottom right square as in classic (it was on the grid's top right corner, over a cell), and the side hinge no longer covers the grid's left frame and bottom left cells (#531).
- Hole Level 2 shows its cave walls in HD, and Median XL's edits of ten more original maps (Duriel's Lair, the
  Chaos Sanctuary heart, the Cathedral, the Harem, the Act 3 temples and dungeons, ...) are used: the game had loaded its own
  versions of those maps instead (#525). All ten were checked in HD against classic, and Duriel greets the player in his
  lair as in classic: he starts at the far end and rushes in.
- Batstrike and Bloodbath play their strike animations in HD, and Batstrike's nova spreads over its full radius in HD
  (it uses a stand-in look: green, not classic's orange-red, until custom art is made). Batstrike now spends its charges
  on the first Attack that lands, as all finishing moves do in classic, and its charm part converts monsters again (#526,
  #527).
- Batstrike's charm lasts 10 seconds at every level, as in classic; it lasted only as many frames as the character's
  level (2.4 s at level 60) (#527).
- Not bugs, the same as in classic Median XL 2012: Batstrike works without a weapon (an empty hand passes its claw
  requirement); swapping weapons releases the charges once with any weapon; Open Wounds comes only from the gnat family
  (Death Gnat, Blood Stinger, Soul Sucker, Razor Sting, Buzzsaw, ShockSting: 100 % per hit), not from other monsters
  (#527, #530).
- Holding Ctrl over an item no longer adds D2RLoader's "Possible base rolls" block: it printed the same line twice (or
  more) for many D2R-XL 2012 items, so D2RLoader's stat ranges are off for this mod for now (#528). The downloader also turns
  them off in a `d2rloader.toml` kept from an older release (`[d2rcore.items] item_stat_ranges = false`; nothing else in the
  file changes).

**New:**

- The downloader's log (`launcher.log`) now says how the downloader ended: closed by you, after Play, for its own update, by Windows signing out, or a crash, then its exit code. Its first line names the program that started it. If the window ever disappears, that log shows why (#539).
- The downloader keeps a copy of your shared stashes and characters before every install, update and repair, in
  `save-copies` in its data folder (the 10 newest stay). Your save folder is only read. If a shared stash ever shows a "bad
  header" error after an update, close the game and copy the files back from there (or from D2RLoader's own backups in
  `Saved Games\Diablo II Resurrected\D2RLoader Backups`), and please send us `d2rloader\logs\d2rloader.log` and the stash file
  (#536).
- The downloader has a **Play** button: it starts `D2RLoader.exe -mod mxl2012` from your D2R folder, so D2R-XL 2012 starts
  whatever D2RLoader's Default Mod is. It is on when D2RLoader 1.3.1 is there and D2R-XL 2012 is installed and up to date; the
  line under the panel says why when it is off. The downloader closes when the game starts (a check box turns that off).
  Starting `D2RLoader.exe` yourself still works.
- The personal stash has a second page. Open the stash and click the arrows under the grid to switch (page 2 shows
  "2 / 2"); Ctrl-click moves items between your backpack and the open page. Page 2 is D2RLoader's custom player page: its items are
  saved in `<character>.d2rl` next to the `.d2s`. **Keep the mod's plugin with your characters:** a character with items on
  page 2 does not load without it (D2RLoader stops the load, so nothing is lost). Move the items to page 1 first if you
  want to play that character without the plugin. The gamepad stash has no page arrows. On the Shared
  tab the arrows turn D2R's shared pages, as before.
- The shared stash has 2 more pages: 5 in a classic or expansion game, as a Reign of the Warlock game has (D2R gives those 3).
  Install, update and repair set `[d2rcore.stash] add_shared_tabs = 2` in the mod's `d2rloader.toml`; a higher number you set
  yourself is kept, so no page with items on it goes away (#535). The Gems, Materials and Runes pages of a RotW game are shared
  between your RotW characters, as in D2R.
- The downloader can install D2RLoader for you: when D2RLoader is missing or the wrong version, **Install D2RLoader**
  asks first, downloads it from its official site (d2rloader.net), checks it against the version pinned in the release,
  and puts it into your D2R folder. Your D2RLoader settings are kept. If that fails, **Get D2RLoader** opens the download
  page as before.

**Known:** the gamepad stash has no page arrows, and a character with items on personal page 2 needs the mod's plugin to
load. What caused one player's "bad header" shared stash error after an update is not known yet: if you see it, please
send us `d2rloader\logs\d2rloader.log` and the stash file (#536). In HD, Median's runes still show their classic pictures
scaled up and the HD pet row shows at most 9 icons (D2R's own limit).

### 0.1.10 (2026-11-01)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.10:**

- Reign of the Warlock stash pages (Gems, Materials, Runes): the small Horadric Cube window under the pages no longer
  draws the cube's items far past its frame. As in classic Median XL it shows the cube's lid; open the cube itself to see
  and use its items. The gem, rune and material slots are the same as in the unmodded game (#515).
- With a gamepad (D2R's controller UI) the Horadric Cube now uses Median XL's 10 x 8 cube and picture, not D2R's
  small 3 x 4 picture with the items spilling out of it (#523).
- Your own D2RLoader plugins in the game's `d2rloader\plugins` folder load next to D2R-XL 2012, as before. If one of them
  hooks game code that D2R-XL 2012 also changes, D2RLoader turns that hook down (that one feature of the plugin then does
  nothing). The `mxl2012` console command now names such a plugin and the D2R-XL 2012 part in the way
  (`plugin clashes: ...`), and the Downloader no longer deletes your `mxl2012-core-off.txt` (where that part's word turns it
  off) when it updates or repairs (#522).

**New in HD:**

- Witches (the sleeping witches of Terror's outdoor areas and the Witch Queen's tower) are now visible in HD, as a
  whole glowing Wraith; before, only one arm and a few blue wisps were drawn. A few other ghostly monsters with the same
  HD look (the Shadows among them) get their full body too. Classic graphics are unchanged (#524).

**Known:** in HD, Median's runes still show their classic pictures scaled up, Khalimgrad's cathedral has no tall
pointed arch and long roofed walls yet, and the HD pet row shows at most 9 icons (D2R's own limit). The stash's small
cube window shows only the cube's lid: items can't be dropped on it there.

### 0.1.9 (2026-11-01)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.9:**

- Median XL's own sounds (the witch's taunt, Singing Sun, skill shouts, item and monster sounds) are now heard
  every time, in HD and classic. In 0.1.8 the game only found them for a moment after switching graphics, so most
  of them stayed silent (#521).

**New in HD:**

- The Ancient Tunnels now float over the starry void like the Arcane Sanctuary, on walkways of the Sanctuary's own
  stone, where HD used to draw plain stone floor over the whole void.

**Known:** in HD, Median's runes still show their classic pictures scaled up, Khalimgrad's cathedral has no tall
pointed arch and long roofed walls yet, and the HD pet row shows at most 9 icons (D2R's own limit).

### 0.1.8 (2026-11-01)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.8:**

- Kurast: the Forgotten Temple (Upper Kurast) and the Disused Reliquary (Kurast Causeway) can be entered again; the
  unfolding stair in their doorway stayed shut and blocked the way (#518).
- Travincal (Act 3): fights with Glowing Ones no longer log an engine error when one dies; in HD they are now drawn as
  hunched green undead casters with a pale glowing head (#519).
- Classic graphics (G): the Arcane Sanctuary's magic shrine is drawn again, where it was invisible (#520).
- Classic graphics (G): pressing G with the stash open no longer risks a crash, and the stash tab names fit their tabs
  in full (#516).

**New:**

- Classic graphics (G): the Reign of the Warlock stash pages (Gems, Materials, Runes) now have a classic look, drawn down
  from D2R's HD pages (#516). Without Reign of the Warlock only Personal and Shared show.
- Median XL's own sounds now play: skill shouts and item and monster sounds Median added (102 of its 108; the other 6
  had no audio in Median XL either), in HD and classic, and boss taunts go out on D2R's boss-speech channel. Median's
  own versions of the class-select sounds, the gem sound and the werebear bites replace D2R's, in HD and classic.

**Known:** in HD, Median's runes still show their classic pictures scaled up, the Ancient Tunnels void around the
platform is drawn as floor, Khalimgrad's cathedral has no tall pointed arch and long roofed walls yet, and the HD pet
row shows at most 9 icons (D2R's own limit). Two of Median's sounds (the witch's taunt and Singing Sun) are not heard
yet (#521).

### 0.1.7 (2026-10-31)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.7:**

- HD: the Boss Killer Ring and the Upgraded Boss Killer Ring show their picture again (they showed an empty cell) (#513).
- HD: the names under the pet icons by the portrait no longer run into each other (#514).

**New in HD:**

- The Necromancer's summons (and the Overlord, Blood and Ice Elementals, Thunder Bear and Wolf Companion) have their own
  pet icons instead of all sharing the Necromancer's face (#514).
- New skill tree pages for all seven classes in D2R's own HD style: D2R's stone and carved sockets on Median's layout,
  each tree's colour as a rim round its sockets.

**Known:** in HD, Median's runes still show their classic pictures scaled up, the Ancient Tunnels void around the
platform is drawn as floor, Khalimgrad's cathedral has no tall pointed arch and long roofed walls yet, and the HD pet
row shows at most 9 icons (D2R's own limit).

### 0.1.6 (2026-10-30)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**New in HD:**

- Better D2R stand-ins for four more Median monsters: Dark Fey and Crystal (the Dark Spearwoman, teal / bright),
  Magma Demon (the Clay Golem) and Fungus (a smaller, blue Thorned Hulk).
- Rathma Primus is drawn as D2R's Oblivion Knight, a skeletal caster, instead of the Vampire.

**Known:** in HD, Median's runes still show their classic pictures scaled up (sharper versions are made and wait for
a review), the Ancient Tunnels void around the platform is drawn as floor, and Khalimgrad's cathedral has no tall pointed
arch and long roofed walls yet.

### 0.1.5 (2026-10-30)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.5:**

- Saves: the mod now checks at start that D2RLoader writes the extended save format. If your `mods\mxl2012\d2rloader\config\d2rloader.toml`
  lacks `[d2rcore.save_format] mode = "extended"`, it adds that key (the old file is kept as `d2rloader.toml.retail-backup`)
  and asks you to restart once; a failed save now shows a red line. The downloader (0.1.1) sets the same key when it keeps your own
  file. Without the key, every save failed while you carried many Median uniques, set items or runewords (#512).
- No more game close when walking through an area entrance with a mercenary ("Could not get act!", for example into the
  Underground Passage): the game now waits for the mercenary's new spot to load instead of closing (#511).
- Totems no longer stay on the player after Bend the Shadows next to rocks: when the free-spot test refuses the ring
  round the player, the totem is placed where the game's own move finds room (#509).
- Chat: the Act 5 soldiers' "Over here!" and "Help us!", which Median plays on some summons and spells, show at most once
  every 5 s each (Baal's laugh: once every 30 s) (#508).

**New in HD:**

- 43 more Median item pictures now use D2R's HD art of the same kind in Median's colours instead of a scaled-up classic
  picture: the Horadric Malus, scepters, Jolly Roger, scrolls, Token of Absolution, Sunless Crystal Bird, the Sunstones (the
  Sunstone of Thunder in yellow) and Class Rewards, Shadowfang, the Ingredient Rings, the oils (the Oil of Jewelcraft in pink),
  the clue gems, Fool's Gold and more, and the seven signets are a gold seal with their sign engraved. Median's runes keep
  their classic pictures for now (new ones are being worked on).
- Khalimgrad's cathedral (Hell 3) shows D2R's arches, gargoyle columns and Fortress huts with their roofs, and the
  downtown map its Harrogath trees, all from D2R's own models (the tall pointed arch and the long roofed walls stay without).
- Better D2R stand-ins for eight Median monsters: Centaur (Goatman), Deathwing (Desert Wing), Onyx Knight (Doom Knight),
  Fell Fiend (Venom Lord), Porkchop (Overseer), Pest (Fallen), and Belial and the Enforcer in their own colours.

**Known:** in HD, Median's runes still show their classic pictures scaled up (new ones are being worked on), the
Ancient Tunnels void around the platform is drawn as floor, and Khalimgrad's cathedral has no tall pointed arch and
long roofed walls yet.

### 0.1.4 (2026-10-30)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.4:**

- Reign of the Warlock stash: runes (Ith and all others), gems (Chipped Topaz and all others), skulls, rejuvenation
  potions and the Token of Absolution can now be put into the runes / gems tabs.
- "Baal says: *Laughing*" from Median's skills now reads "Baal says: LOL", at most once every 30 seconds.
- HD: the Rainbow Stones use D2R's crisp HD gem pictures in Median's colours.
- HD walls: Hole Level 2 has its stairs at the arrival, and Khalimgrad's cathedral has its Fortress walls in place (they
  floated several tiles off before) with many more of them drawn; downtown and glados get more walls too.
- Release notes: the line on HD item pictures now says about 90 Median-only ones are upscaled classic pictures.

**Known:** now and then one totem stays on your own spot after Bend the Shadows (often next to rocks); cast again or step
aside. In HD, the Ancient Tunnels void around the platform is drawn as floor, and Khalimgrad's cathedral has no arches and
roofs yet.

### 0.1.3 (2026-10-30)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.3:**

- Barbarian spirit summons (Guardian, Defender, Protector Spirit) no longer play the Ancients' HD death roar over and over.
- Totems: Bend the Shadows still brings them to you, but they no longer stack on you or slow down; in HD a moved totem no
  longer leaves its glass orb behind. Other pets keep D2R's placement.
- The Apple works again (heals as in Median XL 2012).
- No more "<name> says: Goodbye." and similar class voice lines in the chat.
- HD: the Veil King has pale swirling bands for his cloud; 16 Median effects that drew nothing in HD now show (Holy Armor,
  Pagan Heart, Thundergod, Amazing Grace, War Spirit, Firedance, Poison Flash and more); 48 states draw their colour shift.
- HD: Median's 8 retextured maps are lit in their own colours; all 17 Median maps show walls.
- Legacy graphics (G): Fire Wall's skill icon and the skill tab titles are right.

**Known:** now and then one totem stays on your own spot after Bend the Shadows (often next to rocks); cast again or step
aside. The Glacial Trail exit stands on a ledge; from the low pocket below it, clicking does nothing: walk round through the
other rooms.

### 0.1.2 (2026-10-29)

D2R-XL 2012 is a fan port of **Median XL 2012 (v005) by Brother Laz** to Diablo II: Resurrected. Median XL 2012 and its
files: <https://modsbylaz.vn.cz/>. Brother Laz's mods on Nexus Mods (he also makes great Skyrim mods):
<https://www.nexusmods.com/profile/EnaiSiaion/mods>.

**Fixed in 0.1.2:**

- Legacy graphics (G): the red + buttons light up again after a level-up.
- Signet of Gold shows its gold value ("Gold in Bank: ...").
- Bane Hunter no longer flickers in HD.
- The Veil King has an HD look close to his legacy one (a gold-bronze crowned skeleton knight) and no neon green glow;
  Belial and a few other monsters lost the same green.
- Elvensong converts monsters again, as in the original.
- The inventory trophy names Median XL 2012 v005 (it said v004).
- Warlock: classic (legacy) art in Reign of the Warlock games, and the G toggle works there. **Updating from an older
  version** and keeping your `mods\mxl2012\d2rloader\config\d2rloader.toml`: add `always_enable_rotw_legacy_graphics_keybind = true`
  under `[d2rcore.player]` in it (new installs have it).

**Known:** the Glacial Trail exit stands on a ledge; from the low pocket below it, clicking does nothing. Walk round
through the other rooms.

**Also in this alpha (since 0.1.0):**

- Sacred amulets, rings, arrows and bolts and Anya's reward amulets get their automatic magic properties again, as in the
  original. The "upgrade dark ring" recipe takes its five items plus any sixth item, as it does in the original.
  docs/median-rules-audit.md (items)
- Greater Elixirs of Strength / Dexterity / Energy / Vitality now behave as in the original Median XL 2012: the red name only, no description line, and using one does nothing (the elixir stays). Median's data names states and text that do not exist, which 1.13c turned into exactly that. docs/bugs.md #104
- Warlock: its 30 skills scaled to Median XL 2012's power (damage, summons, mana anchored to Median's class skills of the
  same tier and role; only numbers changed). docs/warlock-balance.md
- Warlock, round 2 (owner answer: match Median's scaling): its skills follow Median's own rules. Skill points are gated as on
  Median's classes (one hard point per 6 character levels past the skill's level, with Median's "maximum level" tooltip line);
  the spells scale with character level and energy like Median's spells, the hexes, Blade Warp and Echoing Strike gain 10 %
  per character level like Median's weapon skills; Cleave and Mirrored Blades get a flat damage part that grows with
  character level; the demons take their life and damage from the skill as Median's summons do. D2R's per-skill damage
  synergies are gone from those skills and their tooltips, the spells show Median's energy bonus lines. Numbers refitted to
  Median's curve; the demons' pack size and a few missile synergies are left for later. docs/warlock-balance.md
- No raw text anywhere a player sees it: 46 names that showed their key (monsters, objects, potions, plurals) and 8 empty description lines now
  have text in words; Median's `PortalKombat` / `StataMater` read "Portal Kombat" / "Stata Mater"; the four bone prison monsters have a name;
  the inventory / cube / skill tree tooltips and the Warlock tab titles are written out instead of `@keys`. The build checks it (text audit).
