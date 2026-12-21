# Release manifest v3

A release site is a static folder or web root. Paths below are relative to the site root.

```text
channels/<channel>.json
releases/<version>/release-manifest.json
releases/<version>/<archive>.7z          (optional)
objects/<sha256[0:2]>/<sha256>
launcher/<version>/<file>                (optional, launcher self-update)
```

## Channel file

```json
{ "schemaVersion": 3, "product": "example-mod", "version": "0.3.0",
  "manifest": "releases/0.3.0/release-manifest.json",
  "manifestSha256": "<64 lower-case hex of the manifest bytes>", "publishedAt": "2026-12-17T00:00:00Z" }
```

## Manifest

```json
{
  "schemaVersion": 3,
  "product": "example-mod",
  "name": "Example Mod",
  "version": "0.3.0",
  "complete": true,
  "launcherMin": "0.1.0",
  "objectsBase": "objects/",
  "components": {
    "client": { "version": "1.2.3", "revision": "<40 hex>", "exe": "client/d2r-client.exe", "platform": "windows-x64" },
    "server": { "version": "0.9.0", "revision": "<40 hex>", "exe": "client/d2-server.exe" },
    "mods": [ { "id": "example-mod", "version": "0.1.0", "dir": "client/mods/example-mod" } ]
  },
  "launch": { "rules": "d2r", "sharedStash": true },
  "d2r": { "build": 95032, "version": "3.4" },
  "emptyDirs": [ "client/mods/example-mod/data/empty" ],
  "archive": { "name": "example-mod-0.3.0.7z", "path": "releases/0.3.0/example-mod-0.3.0.7z", "size": 0, "sha256": "<64 hex>" },
  "launcher": {
    "windows-x64": { "version": "0.1.0", "path": "launcher/0.1.0/Example-Mod-Launcher.exe", "size": 0, "sha256": "<64 hex>" },
    "linux-x64":   { "version": "0.1.0", "path": "launcher/0.1.0/Example-Mod-Launcher", "size": 0, "sha256": "<64 hex>" }
  },
  "fileCount": 1, "totalSize": 0,
  "files": [ { "path": "client/d2r-client.exe", "size": 0, "sha256": "<64 hex>" } ]
}
```

`archive`, `launcher`, `d2r`, `emptyDirs` and `launcherMin` are optional. Every other key is required.

## Rules

- `schemaVersion` must be 3. Any other value is reported as too old or too new, and the `launcher` entry for the
  running platform is still offered so the launcher can update itself.
- `product` must equal the brand's `productId`; a manifest for another product is refused.
- Every path is relative, uses `/`, has no empty, `.` or `..` segment, no drive, no backslash, none of `<>:"|?*`, no
  control characters, no trailing dot or space and no DOS device name, and starts with `client/`.
- `sha256` is 64 lower-case hex characters. `fileCount` and `totalSize` match `files`. `objectsBase` is required.
- `launch` is a closed set: `rules` must be `"d2r"`, `sharedStash` is a bool (default false). No other key is
  accepted and no command-line text ever comes from the network.
- `d2r` is information only; it is shown and never compared or blocking.
- `complete: false` installs only from a channel other than `stable`.

## Forbidden content

- Any file under player data: `client/d2r-saves/`, `client/1.14d-saves/`, `client/mods/mods-state.json` and the
  brand's `playerData` entries (compared case-insensitively).
- `mods-state.json` anywhere.
- Any `.dll`, `.exe`, `.so` or `.dylib` under `client/mods/`.
- Any path segment equal (case-insensitive) to `openloader` or `d2rloader`, or starting with `openloader`.
- Any `.dll` that is not listed in the brand's `allowedDlls` with that exact sha256.

## Update semantics

An update or repair removes only files that the previous installed record lists and the new release no longer
contains. Unknown files are reported as foreign and kept. Player data is never written, removed or shipped.
