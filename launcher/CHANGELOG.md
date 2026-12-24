# Changelog

Versions of the launcher, the command line and the standalone game server, which share one version number.

## 1.1.4

- Removed local build paths from the programs.
- When the game closes right after Play, the launcher says why and what to do, for example when the Battle.net sign-in is
  missing or has expired. Long lines in the main window are wrapped instead of cut off.

## 1.1.3

- Automatic downloads fall back from single files to the 7z archive when a file is missing or damaged on the site, as they
  already did the other way round. Updates and Repair both use this. Each way is tried once, every file is still checked
  by its SHA-256, and Cancel stops either one.
- When both ways fail, the message says what to do and that the install was not changed.
- The "Install Folder" label fits its button.
- The folder fields of the server window are wide enough to read a path.

## 1.1.2

- "Install Folder" button, and "Diagnostics & Logs" with a support log bundle.
