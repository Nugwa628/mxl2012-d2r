# Changelog

Versions of the launcher, the command line and the standalone game server, which share one version number.

## Unreleased

- New "Send" button when a crash report is ready. It uploads exactly the zip on disk to the brand's own server and shows a
  code for it. Nothing is sent before the click, and Play stays free during the upload. "Try again" after a problem never
  makes a second copy.
- "Delete this report" takes it back. The codes of sent reports stay in Settings under "Diagnostics & Logs" for 30 days.
- New optional brand field `links.reportUpload`, the upload address. Without it there is no Send button.

## 1.1.6

- Linux: Play no longer asks for the drive serial when the Wine prefix has no `.windows-serial` file. The launcher then uses
  the number Wine itself reports. It still asks when that file is not valid or drive C: is on a file system of its own.

## 1.1.5

- After a crash, a hang or a killed game, the main window asks "The game crashed. Create a report?". Play stays free. The
  same button is in Settings under "Diagnostics & Logs" for problems without a crash, in place of "Gather Support Logs".
- The report is one zip below 8 MB in the logs folder: the logs of that run, its crash report, an optional line from the
  player, and `report.txt` with versions, system, graphics card and exit code. The launcher lists what is in it, opens its
  folder with the file selected and never sends anything.
- User, computer and account names, home folders, e-mail and IP addresses, tokens, passwords and cookies are taken out of
  every file first. A file that is not text stays out and is named in `report.txt`.
- New optional brand fields: `links.reportChannel` (an https page such as a chat invite, shown as "Open Discord") and
  `reportBase` (the first part of the file name).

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
