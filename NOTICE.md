# Notices

The scripts, tools, mod packaging and documentation in this repository (outside `launcher/`) are released under the MIT
License ([LICENSE](LICENSE)).

The `d2r-mod-launcher` source tree under [`launcher/`](launcher/) is licensed under the GNU Affero General Public
License, version 3 or (at your option) any later version ([`launcher/LICENSE`](launcher/LICENSE)); see
[`launcher/NOTICE.md`](launcher/NOTICE.md) for its notices.

## Median XL 2012

Median XL 2012 (v005) is the work of **Brother Laz** (<https://modsbylaz.vn.cz/>). Its skills, items, monsters, maps,
strings and art are not covered by this repository's license and are not distributed in git. This project is not
affiliated with or endorsed by Brother Laz.

## 5andr0 Rust Diablo II Stack

This port runs on the native open-source Rust Diablo II stack by **5andr0** (`d2r-client`, `d2r-engine`, `d2-server`,
`d2-gateway`, and `d2-proto`, licensed under **AGPL-3.0-or-later**). The `mxl2012` fork branches are published under
`https://github.com/Nugwa628/{d2r-client,d2r-engine,d2-server,d2-gateway,d2-proto}` (`tree/mxl2012`); each repository
carries its own `LICENSE`, `NOTICE.md`, and where applicable `CREDITS.md` and `PROVENANCE.md`.

## D2Gamma (MIT)

The QUIC transport design (`crates/d2-quic`), rate limiter (`crates/d2-limits`), and ticket replay/key handling
(`crates/d2-tickets`) in `d2-proto` incorporate code and design ported from **D2Gamma** (`Copyright (c) 2026 Nugwa`,
MIT License, with the author's recorded MIT provenance grant; see `d2-proto/PROVENANCE.md` and `d2-proto/NOTICE.md`).

## Blizzard Entertainment

Diablo II and Diablo II: Resurrected are trademarks of Blizzard Entertainment, Inc. This project is not affiliated with
or endorsed by Blizzard Entertainment. No Blizzard game files are included; the launcher reads an existing, legally
obtained installation of Diablo II: Resurrected.

## Third-party work and ported plugins

- **Cinzel Decorative** (launcher font), Copyright (c) 2012 Natanael Gama, SIL Open Font License 1.1:
  `brand/res/OFL-CinzelDecorative.txt`.
- **Feature mods** follow the behavior of open-source / community plugins:
  - **Lukaszpg** — Buff HUD (MIT)
  - **RuffnecKk** — Floating Damage (MIT; based on locbones' D2RHUD and Fr4nsson's D2RDamageNumbers) and Vendor Stock
    Refresh (MIT, clean-room reimplementation)
  - **CelestialRayOne (Bogdan Bulai)** — Monster Display (MIT)
  - **jaycachou-svg** — Auto Belt Refill (used with permission)
  - **wild-healer** — Player Page Host and Charm Inventory (used with permission)
  - **PyreFly** — Controller QOL (all rights reserved; used with permission)
  See the README credits table and each package's `mod.toml` for details.
- **The Phrozen Keep community** (D2MOO, MIT) and **Redivivus** (MIT) are credited in the upstream Rust stack
  repositories' `NOTICE.md` and `CREDITS.md` files.
