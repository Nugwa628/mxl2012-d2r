# d2r-mod-launcher

A mod-agnostic installer, updater and launcher for a Diablo II: Resurrected mod stack built on the Rust client
(`d2r-client`) and server (`d2-server`). Every product name, URL, mod id and folder name comes from a `brand.json`;
the source tree contains none.

- Installs the client stack and the mod packages into its own install folder. The Diablo II: Resurrected folder is
  only read.
- Play starts `d2r-client` with a fixed, verified command line; the client starts its own local `d2-server`.
- On Linux the same command runs through Wine, Proton or `umu-run`.
- Updates come from a static site: a channel file, a release manifest (schema 3), content-addressed objects and an
  optional `.7z` archive. The automatic transport takes the smaller of the two and falls back to the other once.

## Workspace

| Crate | Content |
|-|-|
| `launcher-core` | Library: brand, manifest and plan, transport, 7z reader, saves and state, detection, play planning, `ops::Launcher` facade |
| `launcher-cli` | `run(args) -> exit code` and the console binary `d2r-mod-launcher-cli` |
| `launcher-gui` | `UiApp` trait, hand-written egui host (winit + wgpu) and the windowed binary `d2r-mod-launcher` |

## Build

The crate set is pinned and builds offline from a populated cargo cache.

```sh
export CARGO_HOME=/path/to/cargo-home RUSTUP_TOOLCHAIN=stable CARGO_NET_OFFLINE=true
cargo test --workspace --offline
cargo-zigbuild check --offline --workspace --target x86_64-pc-windows-gnu   # Windows cross check
```

`Cargo.lock` is committed and frozen: add a dependency only with the maintainers' approval.

## Brand

`brand.example.json` is the generic default embedded into development builds. Build a branded launcher with:

```sh
LAUNCHER_BRAND=/path/to/brand.json cargo build --release --offline -p launcher-gui -p launcher-cli
```

At run time the brand is chosen in this order: `--brand FILE`, the `LAUNCHER_BRAND_FILE` environment variable,
`brand.json` beside the executable, the embedded brand. A named file that cannot be read is an error, never a
silent fallback.

### Online realm (optional)

Three optional fields belong to the crash report: `links.reportChannel` is an `https://` page where players pass a report on
(a chat invite, never a webhook; without it the button is hidden), and `reportBase` is the first part of the file name
(`<archiveBase>-report` by default). A launcher up to 1.1.4 refuses a brand file with these fields.

`links.reportUpload` is the `https://` address, ending in `/`, that the Send button uploads a report to; without it there is
no such button. It is the brand's own service, never a chat webhook, because everybody can read it in the launcher. A
launcher up to 1.1.6 refuses a brand file with this field. The requests, both with `Authorization: Bearer <32 hex>`, a
random key per report:

| Request | Answer |
| --- | --- |
| `POST <reportUpload>` with the zip | `201` or, for a repeated upload, `200` with `{"code": "..."}` (4-32 of `A-Z`, `0-9`, `-`) |
| `DELETE <reportUpload><code>` | `200` deleted, `202` being deleted, `404` unknown |

A brand may add a `realm` section; without it Play is offline only and no realm control is shown.

```json
"realm": {
  "name": "Example Realm",
  "host": "realm.example.invalid",
  "port": 6112,
  "rustGateway": true,
  "d2r": true,
  "quicOnly": true,
  "caCert": "client/realm/realm-ca.pem",
  "spkiPins": ["<64 lower-case hex: SHA-256 of the gateway leaf SPKI>"],
  "defaultMode": "offline"
}
```

| Field | Rule |
| --- | --- |
| `host` | Required. DNS name or IPv4 address, no scheme and no port. |
| `port` | Optional, 1-65535; sent as `--server host:port`. |
| `name` | Optional label; the host when empty. |
| `rustGateway` | Default `true`; emits `--rust-gateway`. |
| `d2r` | Default `true`; emits `--d2r` (and `--shared-stash` when the release asks for it). Needs `rustGateway`. |
| `quicOnly` | Default `false`; emits `--quic-only`. Needs `caCert`. |
| `caCert` | Safe path to a `.pem` or `.crt` file relative to the install folder (shipped with the release); emits `--realm-ca-cert <path>`. Only with `quicOnly`. Play reads it through confined folder handles (a missing file or any link is refused) and passes the client an owner-only, content-addressed copy at `<data folder>/realm/realm-ca-<first 16 hex of SHA-256>.pem` (the newest 4 are kept). A real start and `play --print-command` stage it; `play --dry-run` only plans. |
| `spkiPins` | Up to 4 unique lower-case SHA-256 hex strings; each emits `--realm-spki-pin <hex>`. Needs `caCert`. |
| `defaultMode` | `offline` (default) or `online`; used until the player chooses. |

The player's choice is saved as `settings.playMode` in `launcher.json`: the GUI offers it on the Settings screen
(the main button reads PLAY ONLINE), the CLI as `config set --play-mode offline|online` and, for a single start,
`play --online` / `play --offline`. An online start runs
`d2r-client [--rust-gateway] [--d2r [--shared-stash]] [login flags] [--quic-only [--realm-ca-cert P] [--realm-spki-pin H]...] --mods-dir M realm --server HOST[:PORT]`
and removes `D2R_REALM_TRANSPORT`, `D2R_REALM_CA_CERT`, `D2R_REALM_PASSWORD`, `D2R_REALM_GAME_PASSWORD`, `D2R_REALM_SPKI_PINS` and `D2R_REALM_PRESET` from the client's environment; no local server flags are passed.
An offline start of a brand with a realm additionally passes `--realm-preset <data folder>/realm/realm.json` before `--mods-dir`: the realm section as JSON, with `caCert` rewritten to the staged CA copy (in the Wine or Windows path form where the client runs there). It is written atomically and owner-only by a real start and `play --print-command`, never by `play --dry-run`. Such a start removes the same six environment variables as an online start, and is refused (like an online one) while the realm CA is missing from the install or reached through a link.
A saved online choice is ignored (and dropped on the next save) when the brand has no realm.

### Hosting a community node

A community node enrolls with the host's realm account and then has no expiry: the launcher, `node-host` and its
headless mode show "No expiry" and never enroll again while it runs. A realm that still sends an expiry time gets
the old behaviour, a countdown and automatic renewal. If the realm's admins revoke the node or the account, the
server stops with exit code 75 and enrolling again is refused.

`node-host --headless` exits with 75 (replaced, revoked, or enrollment permanently refused), 76 (the hub did not answer)
and 78 (version refused), and with 1 for any other failure. Under systemd, set `RestartPreventExitStatus=75`.

## Manifest format

See [docs/manifest-v3.md](docs/manifest-v3.md).

## Licence

GNU Affero General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE) and
[NOTICE.md](NOTICE.md).
