# Median XL 2012 for Diablo II: Resurrected

**Median XL 2012 (v005) by Brother Laz, running natively on the open-source Rust Diablo II stack by 5andr0.**

No D2RLoader and no injected DLLs: the game client, server, realm gateway, protocol and engine are open-source Rust
(`d2r-client`, `d2-server`, `d2-gateway`, `d2-proto`, `d2r-engine`), packaged by the `d2r-mod-launcher` installer.
Median XL 2012's content is loaded as ordinary data mods on top of your own Diablo II: Resurrected install.

> **Release candidate.** The current release is **v1.0.0-rc1**. Expect rough edges and report them in the
> [issue tracker](https://github.com/Nugwa628/mxl2012-d2r/issues).

> **Looking for the D2RLoader-based version?** The previous port (a D2RLoader / OpenLoader mod with C++ plugins) is
> archived on the [`legacy-d2rloader`](https://github.com/Nugwa628/mxl2012-d2r/tree/legacy-d2rloader) branch of this
> repository. It is no longer developed. `main` is the Rust port.

## Quick install (recommended)

You need your own, legitimate retail **Diablo II: Resurrected** installed through Battle.net (game version 3.4, build
95032), and Windows x64 with DirectX 12. Nothing is copied out of or written into your Diablo II: Resurrected folder.

1. Download **`Median-XL-2012-Launcher.exe`** from <https://files.wyrd.games/median-xl-2012/>
   (or from the [GitHub Releases](https://github.com/Nugwa628/mxl2012-d2r/releases) page). The executable is
   Authenticode-signed by Wyrd.
2. Optional: check the download against the SHA-256 published next to it. For **v1.0.0-rc1** it is
   `20df94c7aed971cab22f0d4faa0e38c7a113975a51aa8784482cbe12e51b21d4`.
3. Start the launcher, let it find your Diablo II: Resurrected install (or point it at the folder), and click **Install**.
   The launcher downloads the client stack and the mod packages into its own folder, about 1.7 GB in total.
4. Click **Play**.

From then on the launcher keeps everything up to date from the CDN: it fetches only the files that changed and verifies
each one against a SHA-256 manifest. The release channels are `stable` (default) and `test`.

Your characters are stored under the launcher's own install folder (`client/d2r-saves/`). Updates and repairs never
write, remove or ship player data, and your normal Diablo II: Resurrected saves are not touched.

### Platforms

| Platform | Status in v1.0.0-rc1 |
|---|---|
| Windows x64 | Supported. Signed launcher and signed `d2r-client.exe`, `d2-server.exe` and shader translator. |
| Linux x64 | Experimental. An unsigned Linux launcher is published; it runs the Windows client through Wine, Proton or `umu-run`. The Rust crates are cross-platform and build from source with Cargo, but the shipped client and server binaries are Windows x64. On Linux, `d2r-client` needs your Battle.net session details passed on its command line; its README explains how (`ids.sh`). |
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
key, so there is no plaintext fallback. Characters, shared stash tabs and game lists live on the realm; the developer
menu and other cheats are not available there.

Battle.net check: at startup `d2r-client` verifies your Diablo II: Resurrected entitlement locally from your Battle.net
session file. For the realm only a session-bound zero-knowledge proof is sent; the cookie signature never leaves your
PC. Details are in the [d2r-client README](https://github.com/Nugwa628/d2r-client#battlenet-login-check).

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
| `median-xl-2012-dev-menu` | Single-player developer menu |

## Architecture and repositories

```
 Median-XL-2012-Launcher  (d2r-mod-launcher)   installs, updates and starts everything
        |
        v
 d2r-client  --- d2r-engine (assets, rendering, audio, UI)        <-- data mods (this repo's output)
        |   \-- d2-proto   (wire protocol, saves, items)
        |
        +-- local d2-server   (offline single player)
        |
        +-- QUIC --> d2-gateway (accounts, characters, lobby) --> d2-server game hosts   (Median XL Online)
```

| Repository | Role | License | Upstream |
|---|---|---|---|
| [`Nugwa628/d2r-client`](https://github.com/Nugwa628/d2r-client) | Native game client | AGPL-3.0-or-later | [`5andr0/d2r-client`](https://github.com/5andr0/d2r-client) |
| [`Nugwa628/d2r-engine`](https://github.com/Nugwa628/d2r-engine) | Shared engine libraries: assets, scenes, maps, animation, particles, rendering, shaders, audio | AGPL-3.0-or-later | [`5andr0/d2r-engine`](https://github.com/5andr0/d2r-engine) |
| [`Nugwa628/d2-server`](https://github.com/Nugwa628/d2-server) | Headless Diablo II game server in Rust | AGPL-3.0-or-later | [`5andr0/d2-server`](https://github.com/5andr0/d2-server) |
| [`Nugwa628/d2-gateway`](https://github.com/Nugwa628/d2-gateway) | Account, character and lobby server for private realms | AGPL-3.0-or-later | [`5andr0/d2-gateway`](https://github.com/5andr0/d2-gateway) |
| [`Nugwa628/d2-proto`](https://github.com/Nugwa628/d2-proto) | Protocol schemas, codecs, save and item formats shared by client and server | AGPL-3.0-or-later | [`5andr0/d2-proto`](https://github.com/5andr0/d2-proto) |
| [`Nugwa628/d2r-mod-launcher`](https://github.com/Nugwa628/d2r-mod-launcher) | Mod-agnostic installer, updater and launcher (branded for this mod by a `brand.json`) | AGPL-3.0-or-later | independent project |
| [`Nugwa628/mxl2012-d2r`](https://github.com/Nugwa628/mxl2012-d2r) (this repo) | Median XL 2012 build tools, feature mods, branding and release packaging | MIT (see below) | n/a |

The `Nugwa628/*` repositories carry the changes needed for Median XL 2012 and are kept upstreamable to the `5andr0`
originals. Each engine, client, server, gateway, protocol and launcher repository ships its own `LICENSE`, `NOTICE.md`
and, where it applies, `CREDITS.md` and `PROVENANCE.md` with the third-party notices its licenses require.

## Tools in this repository

Everything here is Python 3 (standard library) unless noted. The scripts convert Median XL 2012's files into data mods
and package them; they need your own Diablo II: Resurrected install and the Median XL 2012 v005 files, which are **not**
in this repository.

| Path | Purpose |
|---|---|
| `export_d2mod.py` | Export a built Median XL 2012 data tree as a `d2-mod` package (`mod.toml` + `data/`) |
| `export_feature_mods.py` | Export the feature mods (stash tabs, stash send, player pages, belt refill, vendor refresh, combat telemetry, dev menu) |
| `median_lootfilter.py` | Generate the loot filter package from the built item tables |
| `rune_letters_pack.py` | Generate the rune-letters string package |
| `hd_items.py`, `spa1.py` | HD inventory sprite sets and the SpA1 sprite codec |
| `drlg/` | Map-generation parity comparator between the server and the engine |
| `golden/` | C++ oracle emitters that produce golden tables the Rust tests compare against |
| `mods/median-xl-2012-qol/` | The one Rust (WebAssembly) client mod, built against the `d2r-mod-sdk` |
| `release/package_release.py`, `release/verify_package.py` | Stage and verify a release (manifest schema 3, content-addressed objects, `.7z` archive, launcher binaries) |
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
- **D2Gamma** (MIT): an earlier multiplayer server project whose rate limiter, QUIC transport design and ticket
  handling were ported into `d2-proto` with the author's provenance grant (see `d2-proto/PROVENANCE.md`).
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
| [Controller QOL](https://github.com/Pyre-Flies/D2R-Mods) | PyreFly | all rights reserved; used with the author's permission | controller layout reference (bundled inside `median-xl-2012`, not a separate RC1 plugin) |

The open-source Rust feature mods included in this release are MIT-licensed; where feature mods follow permission-only
D2RLoader plugins, those credits are listed above. The launcher font Cinzel Decorative is under the SIL Open Font
License 1.1 (`brand/res/OFL-CinzelDecorative.txt`).

## License

The code, scripts and documentation in this repository are released under the [MIT License](LICENSE). The Rust stack
repositories listed above are **AGPL-3.0-or-later**. Median XL 2012's content stays Brother Laz's, Diablo II's stays
Blizzard's, and neither is granted a license by this project. See [NOTICE.md](NOTICE.md).

## Disclaimer

Diablo II and Diablo II: Resurrected are trademarks of Blizzard Entertainment, Inc. This project is a fan project and
is **not affiliated with or endorsed by Blizzard Entertainment or by Brother Laz**. It requires a legitimate retail
Diablo II: Resurrected installation and redistributes **no Blizzard assets**: the launcher only reads your install, and
the packages contain only Median XL 2012 data converted by these tools plus the open-source stack above.
