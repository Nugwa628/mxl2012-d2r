# d2r-mod-launcher

A mod-agnostic installer, updater and launcher for a Diablo II: Resurrected mod stack built on the Rust client
(`d2r-client`) and server (`d2-server`). Every product name, URL, mod id and folder name comes from a `brand.json`;
the source tree contains none.

- Installs the client stack and the mod packages into its own install folder. The Diablo II: Resurrected folder is
  only read.
- Play starts `d2r-client` with a fixed, verified command line; the client starts its own local `d2-server`.
- On Linux the same command runs through Wine, Proton or `umu-run`.
- Updates come from a static site: a channel file, a release manifest (schema 3), content-addressed objects and an
  optional `.7z` archive.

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

## Manifest format

See [docs/manifest-v3.md](docs/manifest-v3.md).

## Licence

GNU Affero General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE) and
[NOTICE.md](NOTICE.md).
