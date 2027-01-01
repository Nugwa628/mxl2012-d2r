# Median XL 2012 for Diablo II: Resurrected

**Median XL 2012 (v005) by Brother Laz, running natively on the open-source Rust Diablo II stack by 5andr0.**

No D2RLoader and no injected DLLs: the game client, server, realm gateway, protocol and engine are open-source Rust
(`d2r-client`, `d2-server`, `d2-gateway`, `d2-proto`, `d2r-engine`), installed and launched by the open-source Rust
launcher in [`launcher/`](launcher/). Median XL 2012's content is loaded as ordinary data mods on top of your own
Diablo II: Resurrected install.

> **Beta release.** The current game release is **`beta-1.0.17`** (with separate launcher & standalone server version **`1.1.7`**).
> Expect rough edges and report them in the [issue tracker](https://github.com/Nugwa628/mxl2012-d2r/issues).

> **Looking for the D2RLoader-based version?** The previous port (a D2RLoader / OpenLoader mod with C++ plugins) is
> archived on the [`legacy-d2rloader`](https://github.com/Nugwa628/mxl2012-d2r/tree/legacy-d2rloader) branch of this
> repository. It is no longer developed. `main` is the Rust port.

## Quick install (recommended)

You need your own, legitimate retail **Diablo II: Resurrected** installed through Battle.net (game version 3.4, build
95032), and Windows x64 with DirectX 12. Nothing is copied out of or written into your Diablo II: Resurrected folder.

1. Download **`Median-XL-2012-Launcher.exe`** (launcher **`1.1.7`**, with built-in **Host** tab) from
   <https://files.wyrd.games/median-xl-2012/launcher/1.1.7/Median-XL-2012-Launcher.exe> (or from the
   [GitHub Releases](https://github.com/Nugwa628/mxl2012-d2r/releases) page). The executable is Authenticode-signed by
   Wyrd.
2. Optional: check the download against the SHA-256 published next to it. For launcher **`1.1.7`** it is
   `d6ef9b88e21d9d788ed52a9490528dc59d773f2bda9075c817fa9247ad41353c`.
3. Start the launcher, let it find your Diablo II: Resurrected install (or point it at the folder), and click **Install**.
   The launcher downloads game release **`beta-1.0.17`** (the client stack and mod packages) into its own folder, about
   1.7 GB unpacked (~298 MiB download).
4. Click **Play** (or open the **Host** tab to host a community game node).

Standalone community server: if you want to host a dedicated community game node without the full launcher UI (supports
both GUI and `--headless` CLI mode), download **`Median-XL-2012-Server.exe`** (**`1.1.7`**, Wyrd-signed) from
<https://files.wyrd.games/median-xl-2012/launcher/1.1.7/Median-XL-2012-Server.exe> (SHA-256
`8e2057c7effc5d1123905b988dbe2d6a68ebaea2a2852ea9cd9c0ac973baf544`; also attached on GitHub Releases).

Manual download: if you prefer to download the `beta-1.0.17` release archive directly from the CDN, it is hosted at
<https://files.wyrd.games/median-xl-2012/releases/beta-1.0.17/median-xl-2012-beta-1.0.17.7z> (SHA-256
`973e88d68e381218d3b4ce83513c2ac4ba2f62db3bb4214179e03f8854bbbfbe`; see
<https://files.wyrd.games/median-xl-2012/channels/stable.json> for current game and launcher versions and SHA-256
checksums).

Game updates are checked automatically against the CDN (`stable` and `test` channels) and verified with SHA-256.
Launcher self-updates are versioned independently from game releases and use an opt-in **Automatically update the
launcher** toggle in Settings (off by default; manual launcher updates remain available whenever a newer launcher is
published).

Your characters are stored under the launcher's own install folder (`client/d2r-saves/`). Updates and repairs never
write, remove or ship player data, and your normal Diablo II: Resurrected saves are not touched.

### Platforms

| Platform | Status in `beta-1.0.17` (launcher & server `1.1.7`) |
|---|---|
| Windows x64 | Supported. Wyrd-signed launcher (`1.1.7`), standalone server (`1.1.7`), `d2r-client.exe`, `d2-server.exe` and shader translator. |
| Linux x64 | Experimental. Unsigned Linux launcher and standalone server (`1.1.7`) are published on the CDN; the launcher runs the Windows client through Wine, Proton or `umu-run`. The Rust crates are cross-platform and build from source with Cargo. On Linux, `d2r-client` needs your Battle.net session details passed on its command line; its README explains how (`ids.sh`). |
| macOS | No release package. |

## Game modes

### Offline single player

Works out of the box and needs no account and no internet connection after the install. Play starts `d2r-client`, which
starts its own local `d2-server`. Offline play includes a **developer menu** (`Ctrl+F12`, or `F12`) for testing: spawn
items and runeword kits, travel to any area, raise your level, unlock waypoints. The menu is a single-player tool only
and is blocked on the Online realm.

### Median XL Online (`mxl2012.wyrd.games`)

Pick **Median XL Online** in the launcher, then create an account or log in on the client's own login screen. The
client talks to the realm gateway over **QUIC only** (UDP port 6112), pinning the realm's CA certificate and public
key, so there is no plaintext fallback. Characters, shared stash tabs, realm-wide global chat (`/g <msg>`, `/global on|off`)
and game lists live on the realm; the developer menu and other cheats are not available there.

Multi-node realms & community hosting: when creating a game, the **Region** selector defaults to **Auto (Lowest Ping)**
with live `d2-ping/1` latency measurements and opt-in `[Community: <host>]` nodes. You can host a community game node
directly from the launcher's **Host** tab or with the standalone `Median-XL-2012-Server.exe` (GUI or `--headless`),
using `0xE6`+`0xE7` community auto-enrollment (no 24-hour expiry), dual-stack IPv4/IPv6 `d2-reach` (`D2RC` + `D2PN`)
UDP hole-punching with zero port-forwarding required, and tamper-evident `D2JR` audit logging.

Battle.net check: at startup `d2r-client` verifies your Diablo II: Resurrected entitlement locally from your Battle.net
session file. For the realm only a session-bound zero-knowledge proof is sent; the cookie signature never leaves your
PC. Details are in the [d2r-client README](https://github.com/Nugwa628/d2r-client/tree/mxl2012#battlenet-login-check).

## What is in the package

Median XL 2012 is delivered as `d2-mod` packages that the client loads on top of the game's data:

| Package | What it adds |
|---|---|
| `median-xl-2012` | The mod itself: tables, strings, maps and art converted from Median XL 2012 v005 |
| `median-xl-2012-stash-tabs`, `-stash-send` | Named shared-stash tabs for Median's single-stack items and Mystic Orbs; send items to the shared stash |
| `median-xl-2012-player-pages` | Charm inventory and character pages |
| `median-xl-2012-belt-refill` | Automatic potion belt refill |
| `median-xl-2012-vendor-refresh` | Refresh button that rerolls a vendor's stock |
| `median-xl-2012-combat-telemetry` | Buff display, floating damage numbers and monster display streams for the HUD |
| `median-xl-2012-lootfilter` | Median XL 2012 loot filter |
| `median-xl-2012-runeletters` | Rune letters for Median's Great Runes |
| `median-xl-2012-qol` | Area level on the automap and limits on repeated voice lines |
| `median-xl-2012-dev-menu` | Single-player developer menu (blocked on Realm Online) |

## Architecture and repositories

```
 Median-XL-2012-Launcher  (launcher/)           installs, updates and starts everything
        |
        v
 d2r-client  --- d2r-engine (assets, rendering, audio, UI)        <-- data mods (this repo's output)
        |   \-- d2-proto   (wire protocol, saves, items)
        |
        +-- local d2-server   (offline single player)
        |
        +-- QUIC --> d2-gateway (accounts, characters, lobby) --> d2-server game hosts   (Median XL Online)
```

| Source | Role | License | Upstream |
|---|---|---|---|
| [`Nugwa628/d2r-client` (`mxl2012` branch)](https://github.com/Nugwa628/d2r-client/tree/mxl2012) | Native game client | AGPL-3.0-or-later | [`5andr0/d2r-client`](https://github.com/5andr0/d2r-client) |
| [`Nugwa628/d2r-engine` (`mxl2012` branch)](https://github.com/Nugwa628/d2r-engine/tree/mxl2012) | Shared engine libraries: assets, scenes, maps, animation, particles, rendering, shaders, audio | AGPL-3.0-or-later | [`5andr0/d2r-engine`](https://github.com/5andr0/d2r-engine) |
| [`Nugwa628/d2-server` (`mxl2012` branch)](https://github.com/Nugwa628/d2-server/tree/mxl2012) | Headless Diablo II game server in Rust | AGPL-3.0-or-later | [`5andr0/d2-server`](https://github.com/5andr0/d2-server) |
| [`Nugwa628/d2-gateway` (`mxl2012` branch)](https://github.com/Nugwa628/d2-gateway/tree/mxl2012) | Account, character and lobby server for private realms | AGPL-3.0-or-later | [`5andr0/d2-gateway`](https://github.com/5andr0/d2-gateway) |
| [`Nugwa628/d2-proto` (`mxl2012` branch)](https://github.com/Nugwa628/d2-proto/tree/mxl2012) | Protocol schemas, codecs, QUIC transport, tickets, save and item formats | AGPL-3.0-or-later | [`5andr0/d2-proto`](https://github.com/5andr0/d2-proto) |
| [`launcher/`](launcher/) (in this repository) | Mod-agnostic installer, updater, launcher (with Host tab) and standalone game-node host (`d2r-mod-launcher` & `node-host`, branded by `brand.json`) | AGPL-3.0-or-later ([`launcher/LICENSE`](launcher/LICENSE)) | independent project |
| [`Nugwa628/mxl2012-d2r`](https://github.com/Nugwa628/mxl2012-d2r) (this repo, excluding `launcher/`) | Median XL 2012 build tools, feature mods, branding and release packaging | MIT ([`LICENSE`](LICENSE)) | n/a |

The `mxl2012` branch on each `Nugwa628/*` fork carries the changes needed for Median XL 2012 while each fork's `main`
branch stays aligned with upstream `5andr0`. Each engine, client, server, gateway, protocol and launcher source tree
ships its own `LICENSE`, `NOTICE.md` and, where it applies, `CREDITS.md` and `PROVENANCE.md` with the third-party
notices its licenses require.

## Tools in this repository

Everything here (outside `launcher/` and the Rust WASM QoL mod) is Python 3 (standard library). The scripts convert
Median XL 2012's files into data mods and package them; they need your own Diablo II: Resurrected install and the
Median XL 2012 v005 files, which are **not** in this repository.

| Path | Purpose |
|---|---|
| `launcher/` | The `d2r-mod-launcher` Rust workspace (AGPL-3.0-or-later; see [`launcher/LICENSE`](launcher/LICENSE) and [`launcher/NOTICE.md`](launcher/NOTICE.md)) |
| `export_d2mod.py` | Export a built Median XL 2012 data tree as a `d2-mod` package (`mod.toml` + `data/`) |
| `export_feature_mods.py` | Export the feature mods (stash tabs, stash send, player pages, belt refill, vendor refresh, combat telemetry, dev menu) |
| `median_lootfilter.py` | Generate the loot filter package from the built item tables |
| `rune_letters_pack.py` | Generate the rune-letters string package |
| `hd_items.py`, `spa1.py` | HD inventory sprite sets and the SpA1 sprite codec |
| `drlg/` | Map-generation parity comparator between the server and the engine |
| `golden/` | C++ oracle emitters that produce golden tables the Rust tests compare against |
| `mods/median-xl-2012-qol/` | The one Rust (WebAssembly) client mod, built against the `d2r-mod-sdk` |
| `release/package_release.py`, `release/verify_package.py` | Stage and verify a release (manifest schema 3, content-addressed objects, `.7z` archive, launcher binaries, channel file with launcher block) |
| `release/brand_realm.py` | Write the effective launcher `brand.json` with the realm settings |
| `brand/` | Launcher and login-screen branding (`launcher.json`, fonts, backdrop, logo) |
| `sync_pins.py` | Stage sibling-repository pins for a standalone build |
| `check_public.allow` | Allow-list for the repository's public-hygiene scan |

The tests sit next to the scripts as `test_*.py` (`python3 -m unittest`); some of them need the data named above.

## Credits

- **[5andr0](https://github.com/5andr0)**: author of the native Rust Diablo II stack: `d2r-client`, `d2r-engine`,
  `d2-server`, `d2-gateway` and `d2-proto` (AGPL-3.0-or-later). Without that work this port would not exist.
- **Brother Laz**: author of **Median XL 2012**. Every skill, item, monster, map, string and piece of art the port
  carries over is his; this project only moves it to Diablo II: Resurrected.
  Median XL 2012 and its files: <https://modsbylaz.vn.cz/>.
- **D2Gamma** (MIT, Copyright (c) 2026 Nugwa): multiplayer server project whose rate limiter (`crates/d2-limits`),
  QUIC transport design (`crates/d2-quic`), and ticket replay/key handling (`crates/d2-tickets`) were ported into
  `d2-proto` with the author's MIT provenance grant (see
  [`d2-proto/PROVENANCE.md`](https://github.com/Nugwa628/d2-proto/blob/mxl2012/PROVENANCE.md)).
- **The Phrozen Keep community** (D2MOO, MIT), **Redivivus** (MIT, the basis of the `d2-server` port) and the other
  projects named in each repository's `NOTICE.md` and `CREDITS.md`.

Open-source feature plugins whose behavior the feature mods follow:

| Plugin | Author | License | Used for |
|---|---|---|---|
| [Buff HUD](https://github.com/Lukaszpg/d2rl-buff-hud) | Lukaszpg | MIT | buff display stream |
| [Floating Damage](https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite) | RuffnecKk (based on locbones' D2RHUD and Fr4nsson's D2RDamageNumbers) | MIT | damage numbers stream |
| [Monster Display](https://github.com/CelestialRayOne/d2rloader_plugins) | CelestialRayOne (Bogdan Bulai) | MIT | monster display stream |
| [Vendor Stock Refresh](https://github.com/RuffDood/RuffnecKk-D2RLoader-Suite) | RuffnecKk | MIT | vendor refresh (clean-room reimplementation) |
| [Auto Belt Refill](https://github.com/jaycachou-svg/auto-belt-refill) | jaycachou-svg | no license file; used with the author's permission | belt refill |
| Player Page Host and Charm Inventory | wild-healer | used with the author's permission | player pages |
| [Controller QOL](https://github.com/Pyre-Flies/D2R-Mods) | PyreFly | all rights reserved; used with the author's permission | controller layout reference (bundled inside `median-xl-2012`) |

The open-source Rust feature mods included in this release are MIT-licensed; where feature mods follow permission-only
D2RLoader plugins, those credits are listed above. The launcher font Cinzel Decorative is under the SIL Open Font
License 1.1 (`brand/res/OFL-CinzelDecorative.txt`).

### Classic Warlock

Classic 1.14d Warlock client support and open-source Classic Warlock art assets (excluding Blizzard-owned files) draw on
work by **Legbreak** ([CaptainLegbreak](https://github.com/CaptainLegbreak)):
[Iblis-Engine](https://github.com/CaptainLegbreak/Iblis-Engine) (GPL-3.0) and
[Iblis-2R-Debug](https://github.com/CaptainLegbreak/Iblis-2R-Debug) (MIT) in
[`mxl2012-classic`](https://github.com/Nugwa628/mxl2012-classic). His
[Iblis-2R](https://github.com/CaptainLegbreak/Iblis-2R) and `Iblis-2R-Debug` repositories also served as a read-only
reference for Reign of the Warlock rules, formulas, timing, and UI behavior; no Iblis code is included in this
repository.

## License

The code, scripts and documentation in this repository (outside `launcher/`) are released under the
[MIT License](LICENSE). The launcher in [`launcher/`](launcher/) and the five Rust stack fork repositories listed above
are **AGPL-3.0-or-later** (see [`launcher/LICENSE`](launcher/LICENSE) and [`launcher/NOTICE.md`](launcher/NOTICE.md)).
Median XL 2012's content stays Brother Laz's, Diablo II's stays Blizzard's, and neither is granted a license by this
project. See [NOTICE.md](NOTICE.md).

## Disclaimer

Diablo II and Diablo II: Resurrected are trademarks of Blizzard Entertainment, Inc. This project is a fan project and
is **not affiliated with or endorsed by Blizzard Entertainment or by Brother Laz**. It requires a legitimate retail
Diablo II: Resurrected installation and redistributes **no Blizzard assets**: the launcher only reads your install, and
the packages contain only Median XL 2012 data converted by these tools plus the open-source stack above.
