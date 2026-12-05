# D2R-XL 2012 Launcher

`D2R-XL-2012-Launcher.exe` installs and updates **D2R-XL 2012**, the Median XL 2012 port,
into the player's D2R folder at `<D2R>\mods\mxl2012`. The plugin is `mxl2012-core.dll`.
The launcher version starts at **0.1.0**, independently of the plugin and release versions.

It needs **D2RLoader 1.3.1** in the D2R folder: when it is missing,
**Install D2RLoader** downloads it (an unmodified copy of the official 1.3.1-beta, from our download host) after asking
(below); it can also be
installed by hand. Then press **Install**, then **Play** (below), which starts `D2RLoader.exe -mod mxl2012`.
Without the launcher, start `D2RLoader.exe` by hand; use its gear menu to select D2R-XL 2012 as Default Mod,
Apply, and restart D2RLoader. The launcher also offers a confirmed **Default mod** action (below).
The release `.7z` is the manual-install fallback.


## Name

Until 2026-12-04 this program was the **D2R-XL 2012 Downloader** (`D2R-XL-2012-Downloader.exe`); the owner renamed it to
**D2R-XL 2012 Launcher** (lane launcher-signing). What changed and what deliberately did not:

- Changed: the build output `D2R-XL-2012-Launcher.exe` (+ `.sha256`), the version resource (FileDescription
  "D2R-XL 2012 Launcher", OriginalFilename `D2R-XL-2012-Launcher.exe`; ProductName stays `D2R-XL 2012`), the window title,
  messages and log lines, the plugin's "Run the D2R-XL 2012 Launcher" notices, the docs.
- Kept, because older installs and older downloaders depend on them: the mod folder marker's
  `made_by: "D2R-XL 2012 Downloader"` (`paths.h` `MarkerMadeBy`; changing it would make every existing install look
  foreign), the data folder `%LOCALAPPDATA%\mxl2012` (`launcher.json`, `launcher.log`; already named so), the manifest and
  channel fields, and the user agent `D2R-XL-2012-Downloader/<version>` (the host's Cloudflare rules and logs are not in git).
- **The download host still publishes it as `launcher/<v>/D2R-XL-2012-Downloader.exe`**: the host's ingest unit accepts only
  that name (`dl_ingest.py --launcher-name`, docs/hosting.md). `tools/publish_release.py` uploads the new build under that
  name (`LAUNCHER_NAME`); `--launcher-name D2R-XL-2012-Launcher.exe` switches once the host's unit names the new file.
- **Self-update keeps the file name the player has**: an old `D2R-XL-2012-Downloader.exe` updates in place to the Launcher
  and keeps its name, so shortcuts keep working; messages that name the exe use the running file's own name.

## Finding D2R and checking prerequisites

- Battle.net discovery reads `InstallLocation` from the Diablo II Resurrected Uninstall
  key under HKLM/HKCU, both registry views. Steam discovery reads `SteamPath`,
  `libraryfolders.vdf`, and app manifests named Diablo II: Resurrected. Default install
  folders are checked too. Discovery is read-only.
- **D2R folder** or `--game-dir` chooses a folder containing `D2R.exe` and `Data`. The
  choice is saved. Official Median XL and classic Diablo II folders are refused.
- No D2R version or build number is required (owner rule 2026-11-12: nothing is tied to a game build or
  version). The launcher reads the version (`.build.info`'s active row, with the executable's
  FileVersion as fallback, `detect.cpp` `DescribeGame`) and shows it in the status line as plain
  information (`D2R: <folder> (3.4, build 95032)`). It never warns, asks or blocks Install or Play for
  it; a release manifest's `d2r` block is information too. The plugin checks the running code itself
  (docs/plugin-plan.md 1.1).
- `<D2R>\D2RLoader.exe`'s version resource must match **1.3.1** (or the release manifest's
  required version). Numeric equivalents `1.3.1`, `1.3.1.0`, and `1.3.1-beta` match.
  A missing or different version shows a warning and **Install D2RLoader** in Uninstall's place
  (below). **Get D2RLoader**, which downloads the same pinned 1.3.1-beta ZIP from our download host in the browser
  (`https://files.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip`; d2rloader.net now offers only 1.4), takes that place when the release manifest has no usable
  `d2rloader` package or an install of it failed. Installing D2R-XL 2012 stays available either way.

## Where it writes

- `<D2R>\mods\mxl2012` only for mod installation, repair and uninstall. The target is
  fixed even if saved state names another mod; a manifest naming another `modFolder`
  is refused. In particular, another mod's folder is never an install target.
- `mxl2012-install.json` in that folder records `made_by = "D2R-XL 2012 Launcher"`,
  installation id and release version. An unmarked manual/developer install requires
  confirmation before replacement (`--replace` for CLI). Another launcher id can be
  adopted. Uninstall requires the current installation's marker.
- `mxl2012-download` inside the mod folder holds object `.part` files and `7z` staging.
  Finished files are renamed into place on the same volume. Staging is removed on success.
- `%LOCALAPPDATA%\mxl2012`: `launcher.json`, `launcher.log`, and `download` for release
  archives. `--data-dir` overrides this for tests. The official Median XL's data and save
  folders are protected and separate.
- Next to the launcher: `<exe>.download` and `<exe>.old` during self-update.
- Install D2RLoader only, after the player confirms: D2RLoader's files in the D2R folder (below). The ZIP
  downloads to `<data>\download`, is unpacked into `<data>\loader-staging`, and both are removed afterwards.

The executable uses `asInvoker`; a write failure explains how to grant access or run as
administrator. Install, repair, uninstall and environment fixes refuse while D2R or
D2RLoader is running from the selected game folder. Characters and game settings are
never written. The only optional writes outside the target mod folder are the explicit
Install D2RLoader, Default mod and Move plugin actions below.

There is no private game copy, bundled D2RLoader, legacy state migration,
old-copy deletion prompt, `remove-old-copy` command, or `--source` alias. This new product
does not migrate or delete other launchers' old copies.

## Play

**Play** (owner decision 2026-11-04) sits next to Install / Update. It starts `<D2R>\D2RLoader.exe -mod mxl2012` with the D2R
folder as working folder, with the launcher's own rights (it runs `asInvoker`, so never elevated), and does not wait for
the game. **How the mod is chosen:** D2RLoader passes its own command line on to D2R after the game-wide `launch_arguments`,
and a `-mod` there wins over the game-wide `default_mod` (checked on slot 2, where `default_mod` names another mod:
`tools/slot_share.py`, and with Play itself: docs/testing.md "Lane playbtn"). So Play starts D2R-XL 2012 whatever `default_mod` says and never
writes D2RLoader's config; the Default mod warning and action stay for players who start D2RLoader by hand. (D2RLoader 1.3.1
refuses `-mod` only inside `launch_arguments` of its config, not on its command line.)

Play is on only when all of these hold (`PlayBlocked`, paths.h; the line under the panel says `Play: <reason>.` otherwise):
the D2R folder is known (its D2R version never blocks: newer, older or unreadable all play), D2RLoader
is there at the required version, `mods\mxl2012` is our install (marker), no update is waiting on the channel, the last install,
update or repair finished (the state's `mod_pending`, set when the folder starts to change and cleared when it ends well),
and no D2R / D2RLoader runs from the D2R folder. A 3-second timer notices when the game ends and turns Play on again. When the
channel cannot be read (offline), an installed release still plays.

A missing `D2RLoader.exe`, a start Windows refuses (with "it asks for administrator rights" for `ERROR_ELEVATION_REQUIRED`)
or a loader that ends within 3 s is shown in red in that line (no message box) and logged with the command line and PID.
**Close the launcher when the game starts** (a check box under the how-to-play line; `close_after_play` in `launcher.json`,
default on) closes the window after a good start. `--cli play` does the same as the button (after reading the channel).

**How it ended (bug #539):** the start line names the process and the program that started it (`D2R-XL 2012 Launcher 0.1.1
(window, process 123, started by explorer.exe (456))`). Every way the launcher ends by itself writes one line: `window:
closed ...` with the way (`WindowCloseLine`, paths.h: title bar / Alt+F4 / WM_CLOSE, after Play, for the updated launcher,
after the snapshot, Windows signs out), `crash: ...` for an unhandled exception or an uncaught C++ exception (Windows Error
Reporting still gets it; WM_TIMER no longer swallows exceptions), then `D2R-XL 2012 Launcher ends (exit code N)`. A log
that stops after a start line without these was ended from outside (Task Manager, or the process tree of the script or
tool that started it).

## Install D2RLoader

D2RLoader is never shipped in the release or launcher. The release manifest's `d2rloader` block
(`tools/package_release.py` `D2RLOADER`: version, url, size, sha256, signerThumbprint) names the ZIP:
`https://files.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip`, sha256 `9286c6b5...2aad7` as the official download page published it for 1.3.1-beta. d2rloader.net no longer
serves 1.3.1 (since 2026-12 its 1.3.1 link redirects to GitHub's v1.4.0-beta zip, and GitHub has no 1.3.1 release), so
we host the untouched official ZIP ourselves (owner decision 2026-12-04; the ZIP has no licence file, a risk the owner
accepted). It is uploaded with `tools/publish_release.py loader` to the folder launcher/d2rloader on the download site and is on
both hosts (files.wyrd.games, the manifest's url, and dl.wyrd.games). The launcher fetches it only when the player
asks. Downloaders (as the launcher was called) before 0.1.7 accept only d2rloader.net and offer Get D2RLoader instead; their self-update to 0.1.7
fixes that.

- Offered (in Uninstall's place) when D2RLoader is missing or another version, and the manifest's block
  is usable (`LoaderPackageUsable`, loaderpkg.h): a version, an `https://` url on d2rloader.net (or a
  subdomain) or exactly on one of our hosts `LoaderMirrorHosts` (files.wyrd.games, dl.wyrd.games; no subdomain or
  look-alike) naming a `.zip`, a size up to 512 MB, a 64-digit sha256. `package_release.loader_problems`
  checks the same before a manifest is written.
- A question names the version, the source URL and the target D2R folder. `--cli install-loader` does the same
  without asking.
- Refused while D2R or D2RLoader runs from that folder (checked before the download and again before
  anything is moved). No elevation: a write failure explains how to grant access.
- The download resumes with Range requests and retries like the 7z (403/404/410 stop). More bytes than
  `size`, or another sha256, deletes the file; nothing is installed. Then the window offers the download page.
- The ZIP is read by the launcher's own ZIP reader (`zip.cpp`: Stored and Deflate, CRC-32 checked; no ZIP64,
  no encryption). `PlanLoaderInstall` accepts only top-level `D2RLoader*` / `D2RCore*` files, anything under
  `d2rloader/`, and empty folders (`mods/`). Any other entry (D2R's own files, `Data/`, a file in `mods/`, an
  unsafe path, a duplicate) refuses the whole package.
- Files are unpacked into staging first. Files under `d2rloader/config/` that already exist are kept: they
  hold the player's D2RLoader settings and the game-wide `default_mod`. Existing loader files move to
  `<staging>\old` before the new ones go in. A failed move puts them back.
- The Authenticode signer of the new `D2RLoader.exe` is logged and compared with `signerThumbprint`.
  It is information only: the sha256 is the check.

## Install, Update, Repair and Uninstall

The default site is **https://files.wyrd.games/mxl2012/** (backup origin
`https://dl.wyrd.games/mxl2012/`, selectable with `--site`). A saved site on the old host names of the
same folders (files. and dl. of the retired domain) is moved to `files.wyrd.games` / `dl.wyrd.games` on start
(`MigrateRetiredSite`) and saved; other sites (other hosts, `file://`, folders) stay as saved. Each refresh reads
`channels/<channel>.json` then its schema-2 manifest and verifies `manifestSha256`.
Unpublished channels, HTTP failures and connection errors produce separate messages.
A release without game data (`complete: false`, a `--no-data` package) installs only from a
channel other than **stable** (`InstallableFromChannel`); the window then marks it as a test
package. The stable channel never carries one (`publish_release.py`, `dl_ingest.py`).

**Install / Update** uses `PlanInstall` to fetch missing or changed release files.
Size/mtime records can skip hashes of unchanged files; **Repair** hashes every file.
Files absent from the release are removed except manifest `preserve` entries (and their
`.retail-backup` copies, below), D2RLoader logs/crashes, the install marker and staging. Empty
directories are created. The marker and state record the completed release.

**The player's own plugins stay** (player report, 2026-11-13: "have the update just replace files, not wipeout my plugins").
The mod's `d2rloader\` folder (plugins, their configs, patches) is shared with the player. Under it an unlisted file is
removed only when it is ours: a file of the release installed before (the state's `mod.files`, kept for the folder the
state names), or one of the names our releases have shipped (`KnownBundledFile`, manifest.h: our plugins with their MPQs,
licences and configs, and `mxl2012-core*.dll`). The latter alone decides for an install without that record (an older
state, a manual 7z install, a folder the player said to replace). Every other file there (a player's DLL, its config) is
left as it is (`InstallPlan::foreign`; the panel says "Kept N files of your own in d2rloader", the log names each). Outside
`d2rloader\` the folder is still the release's exact copy. Launchers up to 0.1.4 removed every unlisted file there too.

**Save format of a kept config** (bug #512, owner decision 2026-10-30). The mod's
`d2rloader/config/d2rloader.toml` is a `preserve` file, so a player's copy (an old install, or
another mod's settings) stays. Without `[d2rcore.save_format] mode = "extended"`, D2RLoader writes
retail saves, and every save fails while a Median item with stat ids 511+ is carried. After each
install, update and repair, `EnsureExtendedSaves` reads that file. If it is missing or already
extended, nothing happens; fresh installs ship the key (`tools/install_mod.py`, checked by
`tools/verify_package.py`). Otherwise the file is copied once to `d2rloader.toml.retail-backup`
(never over an older one; the plugin part `savemode` of lane savecap uses the same name). Then only
that key is set (`SetExtendedSaveFormat`, paths.h): a `mode` line, or the top-level dotted
`d2rcore.save_format.mode`, gets the new value in place with its indent and comment; else the
line goes right under an existing header; else the table is appended. Every other line, a BOM,
and the CRLF/LF endings are unchanged. The panel/log line says what the old value was and where
the backup is. If the backup or the write fails, the install stops with an error that names the key.

**Copies of the saves** (bug #536). Before an install, update or repair changes the mod's files, `KeepSaveCopy` copies the
`.d2i` (shared stashes), `.d2s` (characters) and `.d2rl` (D2RLoader's sidecars) files of the mod's save folder (the `savepath` of
`mxl2012.mpq/modinfo.json`, under `Saved Games\Diablo II Resurrected\mods`) to `<data dir>\save-copies\<YYYYMMDD-HHMMSS> <old
version> to <new version>` (`none` for a first install; ` (2)` when two runs share a second). The save folder is only read. The
10 newest copy folders stay; older ones the launcher made are removed, a folder whose name does not start with a date stamp is
never touched (`IsSaveCopyFile`, `SaveCopyFolderName`, `SaveCopiesToRemove`, paths.h). A failed copy is reported and the install
goes on. To go back: close the game and copy the files from a copy folder into the save folder.

**Ctrl stat ranges back on in a kept config** (bug #528, owner decision 2026-11-07).
The release explicitly ships `[d2rcore.items] item_stat_ranges = true`. Holding Ctrl shows ranges
again; on some items with automagic mods a few range lines show twice (a D2RLoader issue,
[D2RLoader/PluginSDK issue 6](https://github.com/D2RLoader/PluginSDK/issues/6)).
After `EnsureExtendedSaves`, `EnsureModConfigKeys` applies `MigrateItemStatRanges` to the kept
mod config. The Python installer uses the same `TOML_KEYS` one-time rule. Before the marker
`# mxl2012 migration: ctrl-stat-ranges-on-v1` exists, they set the key to true once (including
an older forced false), then prepend that comment. Value and marker are written together.
Afterwards they leave the player's value alone, including false or a removed key, on updates
and repairs. Keep the marker when editing the config. Only the ranges key and marker change;
indent, comments, BOM and line endings stay. No backup for this key; a failed launcher write
is reported and can be retried. The game-wide config is never changed.

**Legacy graphics (G) in a RotW game** (bug #498). D2RLoader blocks G in a Reign of the Warlock game
unless `[d2rcore.player] always_enable_rotw_legacy_graphics_keybind = true`. Its game-wide
`d2rloader\config\d2rloader.toml` ships `false`, and the mod's own file overrides it, so the release ships
`true` (`tools/install_mod.py` `TOML_KEYS`). A kept file from an older install may hold only D2RLoader's
commented template line (`# always_enable_rotw_legacy_graphics_keybind = true`). Then the game-wide
false applied. The G key is forced (owner decision 2026-11-04):
`EnsureModConfigKeys` uses `ForceTomlKey`, the rules of `install_mod.ensure_toml_key` with
`force` (each `TOML_KEYS` entry has a forced flag; the save format and this key are forced; `item_stat_ranges` migrates once). An uncommented value in `[d2rcore.player]`, or the dotted key before the first table,
gets `true` in place with its indent and comment, so a `false` set by hand or left by D2RLoader's
1.3.1 template becomes `true`. Else a commented line (any `#` and spaces) becomes `... = true`. Else
the key goes under the header, or the table is appended. Fresh installs, updates and repairs all
end with `true`; the game-wide file is never written.

**Shared stash pages as in RotW** (bug #535, owner 2026-11-04). D2R 3.3 gives a classic / expansion game 3 shared
stash pages and a Reign of the Warlock game 5. The release ships `[d2rcore.stash] add_shared_tabs = 2` (D2RLoader adds
that many pages after D2R's own). The key is a minimum (`ModConfigKey::atLeast`; `install_mod.ensure_toml_min`, the
`TOML_KEYS` mode `"min"`): a missing key or D2RLoader's commented template line becomes `2`, a smaller value or one that is
not an integer becomes `2` in place (indent and comment kept), a value of 2 or more stays, since lowering it would hide the
items on the pages past the new count.

The launcher chooses the release **7z** when the objects needed are larger than the
archive, otherwise individual **objects**. `--via auto|7z|objects` overrides this choice.
Archive failures fall back to objects in auto mode; forced 7z mode reports the failure.

- Archives resume with Range requests, verify manifest size/SHA-256, and unpack with the
  bundled LZMA SDK decoder. Single LZMA2/LZMA/Copy blocks stream through a dictionary;
  filtered blocks decode in memory (64 MB limit). Only planned files under `mxl2012/`
  are staged, checked by CRC and SHA-256, and moved into place. Archive entries are data;
  nothing from the downloaded mod is executed.
- Objects use `objects/<sha[0:2]>/<sha>`, up to eight workers, resumed `.part` downloads,
  size/SHA-256 checks, and final renames. Identical hashes share one download.
- Downloads retry five times with 2/4/8/16-second pauses; 403/404/410 stop immediately.
  Stop, close or interruption preserves completed work and resumable parts.

**Uninstall** removes only the marked `mods\mxl2012` and clears download/state records.
Saves remain at `Saved Games\Diablo II Resurrected\mods\mxl2012` (or the modinfo savepath).
D2R, D2RLoader, other mods, and the game-wide `default_mod` setting remain.

## Uninstall and cleanup

Everything the launcher can leave on a PC, and how it goes away (the code signing policy's "System changes and uninstalling",
docs/code-signing-policy.md):

| What | Made by | Removed by |
|-|-|-|
| `<D2R>\mods\mxl2012` (the mod) | Install / Update / Repair | **Uninstall** (`--cli uninstall`); needs our marker |
| `%LOCALAPPDATA%\mxl2012`: `launcher.json`, `launcher.log`(`.old`), `download`, `loader-staging` | every run | the **second question of Uninstall** ("Also remove the launcher's own files"), or `--cli cleanup` after `--cli uninstall` |
| `%LOCALAPPDATA%\mxl2012\save-copies` | copies of your saves before each install (docs/bugs.md #536) | kept by the cleanup (your data); delete the folder yourself |
| `%LOCALAPPDATA%\mxl2012\removed` | Move plugin (old plugin copies, moved, never deleted) | kept by the cleanup; delete the folder yourself |
| `D2R-XL-2012-Launcher.exe` (or `D2R-XL-2012-Downloader.exe`, the name before 2026-12-04; and `.old` / `.download` next to it during a self-update) | you, self-update | delete the exe; it installs nothing else (no registry keys, services, shortcuts or scheduled tasks) |
| D2RLoader's files in the D2R folder | Install D2RLoader, after you confirmed | D2RLoader is its own program: remove it as its own documentation says (`D2RLoader.exe`, `D2RCore.dll`, `d2rloader.mpq`, `d2rloader\`) |
| `default_mod = "mxl2012"` in `<D2R>\d2rloader\config\d2rloader.toml` | Default mod, after you confirmed | pick another mod in D2RLoader (gear, Default Mod) |
| your characters (`Saved Games\Diablo II Resurrected\mods\mxl2012`) | the game | never touched by the launcher; delete them yourself if you want |

`Launcher::CleanUp` refuses while our `mods\mxl2012` is still installed (the state holds its marker id, without which
Uninstall would refuse it). It deletes every entry of the data folder except `save-copies` and `removed`
(`KeptOnCleanup`, `launcher/src/core/paths.h`), stops writing the log and the state, and removes the folder when nothing is
kept. Tested on fake folders (docs/testing.md "Lane signpath"): refused with an installed marked mod; with save copies
and moved plugins only those two stayed; without them the data folder was gone.

## Privacy

The launcher sends no telemetry, crash reports or usage data. On the network it only reads the release channel and
manifest and downloads files from the download site (`--site`, default `https://files.wyrd.games/mxl2012/`, plain GET
requests with the user agent `D2R-XL-2012-Downloader/<version>`), and D2RLoader from the release manifest's url (our
download host) after you confirm Install D2RLoader. The links (Get D2RLoader, Report a problem) open the browser. The full statement is in
[docs/code-signing-policy.md](code-signing-policy.md).

## What D2RLoader really starts

On refresh the launcher checks `<D2R>\d2rloader\config\d2rloader.toml`, section
`[d2rloader]`, key `default_mod`. Missing/empty values, no config yet, and any name other
than `mxl2012` show a warning. Comparison is case-insensitive; **any other name is another mod**.
The per-mod config cannot select the active mod. **Default mod** asks before setting
only `default_mod = "mxl2012"`, preserving other keys, comments, BOM and line endings.

It also checks game-wide `d2rloader\plugins` and other mods' plugin directories for
`mxl2012-core*.dll` or renamed copies identified by version resources (ProductName
`mxl2012` / `D2R-XL 2012`, or a matching core FileDescription). Other mods' plugins are
not ours. Warnings distinguish copies that load with every mod from those in another mod.
Junctions are not followed while enumerating files.

**Move plugin** asks before moving our stray copies to
`<data>\removed\<date>\<relative path>`; collisions receive numeric suffixes and nothing
is deleted. Copies inside **protected mod folders (`protected_mod_folders`) stay in place** and are reported for manual
handling, even if their metadata identifies our plugin. That folder is never changed.
The warnings remain visible until the player resolves the copies.

## Self-update and version resource

`MXL_LAUNCHER_VERSION` in `launcher/src/win/app.h` is **0.1.0**. CMake uses that one value
for the code and executable FileVersion/ProductVersion resource; the application
manifest is also 0.1.0.0. `-DMXL_LAUNCHER_VERSION=x.y.z` overrides code and version resources
for self-update tests. Release publishing reads the executable version resource and
rejects a contradictory `--launcher-version`.

A manifest's `launcher` entry offers an update only when its version is newer and its
SHA-256 differs from the running executable. This is available even when the release
requires a newer launcher/schema. The replacement downloads beside the executable,
checks size and SHA-256, logs optional signature information, renames the current file
to `.old`, and moves the new file into its place. A failed swap attempts rollback.
The GUI offers a restart; the CLI reports the update for the next run. Old executable
cleanup happens after the previous process exits. Signing is a separate release step
via `tools/sign_launcher.py`; no signing certificate is required by self-update.

## Release and signing

The build leaves the unsigned exe and its `.sha256`. `tools/sign_launcher.py` turns that pair into the exe to publish
(`--out`), unsigned, signed by a local command (`--command`), or signed elsewhere (`--signed FILE`). It refuses an exe whose
bytes differ from the build beyond the signature, a version resource a signing service would refuse (ProductName not
`D2R-XL 2012`, FileVersion not equal to ProductVersion, OriginalFilename not `D2R-XL-2012-Launcher.exe`), and a signature
that is not valid, not SHA-256, has no RFC 3161 timestamp or is not by the publisher (`--publisher`, default **Wyrd**: the
signer certificate's O= or CN=). Windows checks with `Get-AuthenticodeSignature`, Linux with osslsigncode (below).
**No certificate thumbprint is pinned** for our own signature: Artifact Signing certificates last 72 hours and are renewed
daily. The launcher's self-update only logs the new exe's signer thumbprint; it trusts the release manifest's sha256.

Signed releases use **Azure Artifact Signing** (Wyrd's account: a Public Trust certificate profile on the Basic plan;
Microsoft validated the organisation on 2026-12-03, so Windows shows the publisher **Wyrd**; policy, roles and privacy
statement: [docs/code-signing-policy.md](code-signing-policy.md)). `tools/artifact_signing.py` drives one of two signers
through `sign_launcher.py --command`; both sign with SHA-256 and timestamp at Microsoft's TSA
`http://timestamp.acs.microsoft.com` (RFC 3161 only). Nothing is installed on the PC; the tools go to
`work/signing-tools/` (git-ignored):

| | Linux (default there) | Windows (default there) |
|-|-|-|
| Signer | **Jsign 7.6** jar, pinned by SHA-256 (Maven Central, the same bytes as the GitHub release), run with the system `java` | x64 `signtool.exe` of Windows SDK 10.0.22621 or newer (`MXL_SIGNTOOL` to choose) + NuGet `Microsoft.ArtifactSigning.Client` **1.0.146** dlib (pinned; the last build for .NET 8) and the .NET 8 runtime |
| Call | `java -jar jsign-7.6.jar sign --storetype TRUSTEDSIGNING --keystore <region>.codesigning.azure.net --storepass env:MXL_SIGNING_TOKEN --alias <account>/<profile> --alg SHA-256 --tsaurl http://timestamp.acs.microsoft.com --tsmode RFC3161 <exe>` (Jsign's default timestamp mode, Authenticode, is refused by Microsoft's TSA) | `signtool sign /v /fd SHA256 /tr http://timestamp.acs.microsoft.com /td SHA256 /dlib <dlib> /dmdf work/signing-tools/metadata.json <exe>` (metadata.json: Endpoint, CodeSigningAccountName, CertificateProfileName, every other Azure SDK credential excluded) |
| Token | from `az account get-access-token --resource https://codesigning.azure.net` (`auth cli`), a service principal (`env`), or `MXL_SIGNING_ACCESS_TOKEN` (`token`); handed to Jsign only in the signing process's environment, never written, printed or logged | the dlib's own credential: AzureCliCredential (`cli`) or EnvironmentCredential (`env`) |
| Verify | `artifact_signing.py verify --exe FILE`: **osslsigncode 2.16** (pinned source, built in `work/signing-tools` with the system OpenSSL) with the system CA bundle plus Microsoft's pinned roots (Identity Verification Root CA 2020, Root CA 2010); prints signer subject, digest, timestamp and its issuer | `signtool verify /pa /v` (`artifact_signing.py verify` there) |

Expected result of a good signature: valid Authenticode, SHA-256, signer O=/CN= **Wyrd**, RFC 3161 timestamp from
Microsoft's TSA. osslsigncode checks the CRLs it names (plain HTTP GETs to Microsoft's PKI), nothing else.

The account is given at run time, never in git: `MXL_SIGNING_ENDPOINT` (`https://<region>.codesigning.azure.net/`, the
region the account was created in, e.g. `https://jpe.codesigning.azure.net/` for Japan East; a wrong region usually
shows as HTTP 403), `MXL_SIGNING_ACCOUNT`, `MXL_SIGNING_PROFILE` and `MXL_SIGNING_AUTH`, or `--config FILE` (JSON with
`endpoint`, `account`, `profile`, `auth`) outside git, e.g. `work/signing-tools/account.json`. Placeholders until the owner
gives them: `<REGION_ENDPOINT>`, `<ACCOUNT>`, `<PROFILE>` (and `<RESOURCE_GROUP>`, needed only for the role assignment, not by
the tools). No subscription id, e-mail address or other account identifier goes into git.

- `cli` (default): the Azure CLI's sign-in. The owner runs `az login` themselves, as a user who holds the role
  **Artifact Signing Certificate Profile Signer** on the certificate profile (Owner or Contributor is not enough). On Linux
  `setup --azure-cli` puts the Azure CLI into a venv in `work/signing-tools/azcli` (or `MXL_AZ` names one); it keeps its
  sign-in in its usual `~/.azure`. Set `AZURE_CORE_COLLECT_TELEMETRY=false` when running `az` yourself (the tool does).
- `env`: a service principal with that role, from `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and `AZURE_CLIENT_SECRET` set in the
  signing process only (Linux: OAuth client credentials for `https://codesigning.azure.net/.default`).
- `token` (Linux): an access token for `https://codesigning.azure.net` in `MXL_SIGNING_ACCESS_TOKEN`.

A release, step by step (`python -I` = the project venv's Python; `py -3` on Windows):

1. Build and test (Linux: msvc-wine and Ninja, "Command line and build"; Windows: `cmake --build build/launcher --config
   Release`), `launcher_tests`.
2. `python -I tools/artifact_signing.py setup` once (and after a pin change); `check` repeats the checks, with the
   account when it is set.
3. `python -I tools/artifact_signing.py sign --exe build/launcher/Release/D2R-XL-2012-Launcher.exe --out dist-launcher`
   (`--dry-run`: everything up to the signing call, no token and no Azure call; `command` prints the `--command` for
   running `sign_launcher.py` by hand). `sign_launcher.py` verifies the result as above; `artifact_signing.py verify
   --exe dist-launcher/D2R-XL-2012-Launcher.exe` shows the facts again.
4. `python -I tools/publish_release.py ... --launcher dist-launcher/D2R-XL-2012-Launcher.exe` (published as
   `launcher/<v>/D2R-XL-2012-Downloader.exe` until the host's name changes, "Name" above).

Optional CI (a plan, nothing active): `docs/ci/artifact-signing.github.yml` is a GitHub Actions workflow for the public
mirror (copy it into the mirror's .github/workflows folder to use it). It builds and tests on `windows-latest` and, from
**Run workflow** with *sign* ticked, signs with `azure/artifact-signing-action` after `azure/login` with OpenID Connect (a
federated credential on an app registration with the signer role; repository secrets `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`,
`AZURE_SUBSCRIPTION_ID`, variables `ARTIFACT_SIGNING_ENDPOINT`, `ARTIFACT_SIGNING_ACCOUNT`, `ARTIFACT_SIGNING_PROFILE`),
then checks the result with `sign_launcher.py --signed`. The forge's runners cannot use OpenID Connect with Azure; a forge
job would run the Linux path above (`setup`, then `sign` with `MXL_SIGNING_AUTH=env` and the service principal's secret as a
runner secret, Java in the runner image), which needs a client secret stored on the forge. Until the owner chooses, the
release PC path above is the default; no service principal, federated credential or role assignment exists for CI.

**On hold (owner, 2026-11-17): SignPath Foundation.** The application, `launcher/signpath-artifact-configuration.xml`,
`tools/downloader_repo.py` (export of the launcher into its own repository) and its `downloader-repo/` files, with the
SignPath workflow at `downloader-repo/.github/workflows/sign-launcher.yml`, are kept but not used; nothing under
.github/workflows runs them.

The download host's `tools/dl_ingest.py` is told the exe's name on the host by its unit (`--launcher-name D2R-XL-2012-Downloader.exe`, the name
the launcher is still published under, "Name" above;
docs/hosting.md) and refuses any other file name. The host needs this multi-product `dl_ingest.py` (docs/hosting.md,
"Owner steps") before the first release with a launcher is published.

## Command line and build

```text
D2R-XL-2012-Launcher.exe --cli status|detect|install|update|repair|uninstall|cleanup|self-update|fix-default-mod|remove-stray-plugins|install-loader|play
  --game-dir DIR --data-dir DIR --site URL|DIR --channel stable|test
  --replace --via auto|7z|objects
```

`--snapshot FILE` renders the window to PNG. The GUI-subsystem executable should be
waited for with `Start-Process -NoNewWindow -Wait` when used from PowerShell.

```text
cmake -S launcher -B build/launcher -A x64
cmake --build build/launcher --config Release
build/launcher/tests/Release/launcher_tests.exe
```

On Linux (lane launcher-signing, 2026-12-04) the same CMake project builds with MSVC under wine (msvc-wine in
`/d2work/toolchains/msvc`, `WINEPREFIX=/d2work/prefixes/msvc-build`, as docs/bundled-plugins.md) and Ninja; the tests run
under wine, and the portable core tests also build with the host g++ (`cmake -S launcher/tests -B <dir> -G Ninja`):

```text
M=/d2work/toolchains/msvc/bin/x64
cmake -S launcher -B <build> -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_C_COMPILER=$M/cl -DCMAKE_CXX_COMPILER=$M/cl -DCMAKE_LINKER=$M/link -DCMAKE_RC_COMPILER=$M/rc -DCMAKE_MT=$M/mt \
  -DCMAKE_AR=$M/lib -DCMAKE_POLICY_DEFAULT_CMP0141=NEW -DCMAKE_MSVC_DEBUG_INFORMATION_FORMAT=Embedded
cmake --build <build> && wine <build>/tests/launcher_tests.exe
```

The existing Visual Studio CMake location is documented in `docs/setup.md`. This builds
one static-runtime C++20 Win32/GDI+/WinHTTP executable plus the portable core tests.
The unsigned executable and its `.sha256` are under `build/launcher/Release`.
Tests can also be configured separately with `cmake -S launcher/tests -B build/launcher-tests -A x64`.
CI cross-builds with the existing xwin toolchain and runs portable tests on Linux.

Tests cover detection, manifest/installation plans, hashes, marker/path protection,
7z decoding and corruption, the ZIP reader and the D2RLoader package (`TestZip`, `TestLoaderPackage`), coexistence, TOML preservation, the save format key (`TestSaveFormat`), the stat ranges key (`TestStatRangesMigration`), the RotW G key (`TestModConfigKeys`), Play's enable rules and command line (`TestPlay`), plugin identification,
other-mod warnings, and protection of other mods from automatic cleanup. No launcher or
in-game integration run is required for this cleanup; unit tests do not access a real
D2R installation. Previous copied documentation's release/game test results are not
validation of this new port.

Validation for lane `dlclean` (2026-10-28): CMake / Visual Studio 18 2026, MSVC
19.51.36260.0, x64 Release build passed. `launcher_tests.exe`: **208 checks, 0 failures**.
The unsigned launcher is **2,859,008 bytes**; FileVersion and ProductVersion both read
**0.1.0**. Only the unit-test executable was run; the launcher executable was not run
against any D2R folder. No downloaded mod executable, DLL or script was executed.

## Testing

Never against a real D2R folder: give every run its own `--data-dir` and a fake `--game-dir`
(a folder with `D2R.exe` (any bytes), an empty `Data` folder and a `.build.info` whose active
row is `3.3.93847`; a `D2RLoader.exe` with FileVersion `1.3.1-beta` for the loader check).
Relative `--game-dir` / `--data-dir` are made absolute. `tools/launcher_isolation.py snapshot`
before and `compare` after (with `--exclude mods/mxl2012`) shows that nothing else changed.

- **Download host:** `--channel test` against the default site installs the published test
  package; a second `update` reports "installed and up to date"; a `<name>.7z.part` in
  `<data>\download` (or an object `.part` in `mods\mxl2012\mxl2012-download`) resumes with a
  Range request.
- **Local update test:** build a release (`tools/package_release.py`, or `package_release.stage`
  + `write_7z` + `manifest` on a small data folder), `tools/launcher_testsite.py derive` the next
  version with `--put` (added), `--append` (changed, also on a `preserve` file) and `--remove`,
  `publish_release.publish` both into `dir:<x>/mxl2012` with `<x>/incoming-mxl2012` next to it,
  run `dl_ingest.Ingest(<x>, ...)`, `promote` the first to `test` and serve `<x>/mxl2012` with
  `tools/serve_dir.py`. Install, edit the preserved `d2rloader/config/d2rloader.toml`, add a
  `d2rloader/logs` file, `promote` the second, `update`: added/changed files arrive as objects,
  removed ones go, the player's toml and the log stay, unchanged files are not rewritten.
- **Play without D2R:** `tools/launcher_play_stress.py --exe <launcher> --fake-loader <build>\Release\fake_loader.exe
  --work DIR` (the build's `fake_loader` target: a stand-in `D2RLoader.exe` with FileVersion 1.3.1-beta that runs a few seconds
  and starts nothing) makes a fake D2R folder with a marked `mods\mxl2012`, an empty site, and checks WM_CLOSE, many Play /
  game-end cycles with close-after-start off and the close after Play, with their log lines. Start it from a terminal that
  stays open: a tool that ends the script's process tree ends the launcher too.
- **Window:** `--snapshot FILE` renders the start-up state. Install / Stop can be driven with
  `WM_COMMAND` messages to the button ids (`window.cpp`), no input injection; after Stop the
  panel says "Stopped. Install again to continue ..." without a message box.

Validation for lane `launcher` (2026-10-29), MSVC x64 Release, 2,205,184 bytes, `launcher_tests.exe`
**210 checks, 0 failures**. Live host (`files.wyrd.games`, channel `test` = 0.0.1, a no-data
package, read-only GETs): status, install (7z), second run up to date, resume from a partial 7z,
uninstall, window install by message, fake folder unchanged. Local site (0.0.2-lt1 -> 0.0.3-lt2,
42 MB 7z served at 4 MB/s): 7z download killed after 4 s and resumed, object download killed and
resumed, Stop in the window and Install again resumed, update with changed/added/removed files and
a preserved toml, second update up to date, Repair; every installed file matched the manifest.
