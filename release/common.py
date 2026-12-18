"""Shared rules of the release package v2: brand validation, safe paths, forbidden content, hashing, 7z listing."""
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
import unicodedata
from pathlib import Path
from typing import NamedTuple

SCHEMA_VERSION = 3
BRAND_SCHEMA_VERSION = 1
FIXED_MTIME = 1767225600  # 2026-01-01T00:00:00Z
PLATFORM_WIN = "windows-x64"
PLATFORM_LINUX = "linux-x64"
SHA256_RE = re.compile(r"[0-9a-f]{64}")
REVISION_RE = re.compile(r"[0-9a-f]{40}")
PUBLISHED_AT_RE = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
DEVICE_NAMES = frozenset(
    ["con", "prn", "aux", "nul"] + [f"com{i}" for i in range(1, 10)] + [f"lpt{i}" for i in range(1, 10)]
)
PLAYER_DATA_DIRS = ("client/d2r-saves", "client/1.14d-saves")
PLAYER_DATA_FILES = ("client/mods/mods-state.json",)
BINARY_SUFFIXES = (".dll", ".exe", ".so", ".dylib")
LOADER_NAMES = ("openloader", "d2rloader")
SEVENZIP_NAMES = ("7z", "7zz", "7za", "7zr")
SEVENZIP_ARGS = ["a", "-t7z", "-m0=lzma2", "-mx=7", "-mf=off", "-mhc=off", "-ms=on", "-mmt=on",
                 "-mtm=off", "-mtc=off", "-mta=off", "-bd", "-y"]


class ReleaseError(Exception):
    """A refusal or malformed input; the message is one line."""


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def is_sha256_hex(text):
    return isinstance(text, str) and SHA256_RE.fullmatch(text) is not None


def is_control(ch):
    return unicodedata.category(ch) == "Cc"


def is_product_id(text):
    return isinstance(text, str) and 3 <= len(text) <= 64 and re.fullmatch(r"[a-z0-9-]+", text) is not None


def is_safe_segment(text):
    """One portable path segment (port of the launcher's `is_safe_segment`)."""
    if not isinstance(text, str) or text in ("", ".", "..") or text.endswith((".", " ")):
        return False
    if any(is_control(c) or c in '/\\<>:"|?*' for c in text):
        return False
    return text.split(".")[0].lower() not in DEVICE_NAMES


def is_client_path(text):
    if not isinstance(text, str):
        return False
    parts = text.split("/")
    return parts[0] == "client" and len(parts) > 1 and all(is_safe_segment(p) for p in parts[1:])


def safe_relative_path(path):
    """Port of `SafeRelativePath` for manifest paths; returns a problem text or None."""
    if not isinstance(path, str) or not path:
        return "path is empty"
    if "\\" in path:
        return f"path '{path}' contains a backslash"
    if path.startswith("/"):
        return f"path '{path}' is absolute"
    for segment in path.split("/"):
        if not is_safe_segment(segment):
            return f"path '{path}' has an unsafe segment '{segment}'"
    if path.split("/")[0] != "client" or "/" not in path:
        return f"path '{path}' does not start with client/"
    return None


def relative_dir_path(path):
    """Like `safe_relative_path` for a directory entry (also accepts the bare `client`)."""
    return None if path == "client" else safe_relative_path(path)


# ---------------------------------------------------------------- brand (port of launcher-core brand.rs)

_BRAND_KEYS = {
    "schemaVersion", "productId", "displayName", "launcherName", "exeBaseName", "userAgent", "site", "backupSites",
    "siteMoves", "defaultChannel", "channels", "dataFolder", "installFolder", "archiveBase", "requiredMods",
    "playerData", "allowedDlls", "protectedPaths", "links", "footerCredit", "assets",
}
_BRAND_REQUIRED = _BRAND_KEYS - {"backupSites", "siteMoves", "requiredMods", "playerData", "allowedDlls",
                                 "protectedPaths", "links", "footerCredit", "assets"}
_BRAND_ASSET_KEYS = {"backgroundPng", "panelPng", "titleFont", "bodyFont", "iconIco"}


def _is_asset_path(value):
    if not isinstance(value, str) or not value or value.startswith("/") or "\\" in value:
        return False
    return all(is_safe_segment(segment) for segment in value.split("/"))


def _site_problem(what, site):
    ok = isinstance(site, str) and site.startswith(("http://", "https://", "file://")) and \
        not any(is_control(c) or c.isspace() for c in site)
    return None if ok else f"{what} '{site}' must be an http://, https:// or file:// URL"


def _text_problem(name, value):
    if not isinstance(value, str) or not value.strip() or any(is_control(c) for c in value):
        return f"{name} must be non-empty text without control characters"
    return None


def _list_of(brand, key, problems):
    value = brand.get(key, [])
    if not isinstance(value, list):
        problems.append(f"{key} must be a list")
        return []
    return value


def brand_problems(brand):
    """Every violation of the launcher's `Brand::validate` plus its serde shape; empty means valid."""
    if not isinstance(brand, dict):
        return ["brand must be a JSON object"]
    problems = [f"unknown brand field '{k}'" for k in sorted(set(brand) - _BRAND_KEYS)]
    problems += [f"missing brand field '{k}'" for k in sorted(_BRAND_REQUIRED - set(brand))]
    if problems:
        return problems
    if brand["schemaVersion"] != BRAND_SCHEMA_VERSION or isinstance(brand["schemaVersion"], bool):
        problems.append(f"schemaVersion must be {BRAND_SCHEMA_VERSION}, found {brand['schemaVersion']}")
    if not is_product_id(brand["productId"]):
        problems.append(f"productId '{brand['productId']}' must match [a-z0-9-]{{3,64}}")
    for name in ("displayName", "launcherName", "userAgent"):
        message = _text_problem(name, brand[name])
        if message:
            problems.append(message)
    for name in ("exeBaseName", "dataFolder", "installFolder", "archiveBase"):
        if not is_safe_segment(brand[name]):
            problems.append(f"{name} '{brand[name]}' must be a single safe path segment")
    if isinstance(brand["dataFolder"], str) and isinstance(brand["installFolder"], str) \
            and brand["dataFolder"].lower() == brand["installFolder"].lower():
        problems.append("dataFolder and installFolder must differ")
    message = _site_problem("site", brand["site"])
    if message:
        problems.append(message)
    for site in _list_of(brand, "backupSites", problems):
        message = _site_problem("backupSites entry", site)
        if message:
            problems.append(message)
    for move in _list_of(brand, "siteMoves", problems):
        if not isinstance(move, dict) or set(move) != {"hostSha256", "to"}:
            problems.append("siteMoves entries must hold exactly hostSha256 and to")
            continue
        if not is_sha256_hex(move["hostSha256"]):
            problems.append("siteMoves hostSha256 must be 64 lower-case hex characters")
        if not isinstance(move["to"], str) or not move["to"].strip() or "/" in move["to"] or "\\" in move["to"]:
            problems.append(f"siteMoves target '{move['to']}' must be a bare host name")
    channels = brand["channels"]
    if not isinstance(channels, list) or not channels or not all(is_safe_segment(c) for c in channels):
        problems.append("channels must be a non-empty list of safe names")
    elif brand["defaultChannel"] not in channels:
        problems.append(f"defaultChannel '{brand['defaultChannel']}' is not in channels")
    for mod_id in _list_of(brand, "requiredMods", problems):
        if not is_safe_segment(mod_id):
            problems.append(f"requiredMods entry '{mod_id}' must be a single safe path segment")
    for path in _list_of(brand, "playerData", problems):
        if not is_client_path(path):
            problems.append(f"playerData entry '{path}' must be a safe path under client/")
    for dll in _list_of(brand, "allowedDlls", problems):
        if not isinstance(dll, dict) or set(dll) != {"path", "sha256"}:
            problems.append("allowedDlls entries must hold exactly path and sha256")
            continue
        if not is_client_path(dll["path"]):
            problems.append(f"allowedDlls path '{dll['path']}' must be a safe path under client/")
        if not is_sha256_hex(dll["sha256"]):
            problems.append(f"allowedDlls sha256 for '{dll['path']}' must be 64 lower-case hex characters")
    for path in _list_of(brand, "protectedPaths", problems):
        if not isinstance(path, str) or not path.strip():
            problems.append("protectedPaths entries must not be empty")
    links = brand.get("links", {})
    if not isinstance(links, dict) or set(links) - {"homepage", "issues", "source"} \
            or not all(isinstance(v, str) for v in links.values()):
        problems.append("links must hold only the text fields homepage, issues and source")
    footer_credit = brand.get("footerCredit", "")
    if not isinstance(footer_credit, str) or any(is_control(c) for c in footer_credit):
        problems.append("footerCredit must be text without control characters")
    if "assets" in brand:
        assets = brand["assets"]
        if not isinstance(assets, dict):
            problems.append("assets must be a JSON object")
        else:
            problems += [f"unknown assets field '{k}'" for k in sorted(set(assets) - _BRAND_ASSET_KEYS)]
            for key, value in sorted(assets.items()):
                if key in _BRAND_ASSET_KEYS and value is not None and not _is_asset_path(value):
                    problems.append(f"assets.{key} '{value}' must be a non-empty safe relative /-separated path")
    return problems


def load_brand(path):
    try:
        brand = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ReleaseError(f"cannot read brand {path}: {error}") from error
    problems = brand_problems(brand)
    if problems:
        raise ReleaseError(f"brand {path}: " + "; ".join(problems))
    return brand


# ---------------------------------------------------------------- forbidden content (spec 5)

def under(path, prefix):
    return path == prefix or path.startswith(prefix + "/")


def forbidden_dir_reason(path, brand):
    """Why a `client/...` directory may not ship, or None."""
    low = path.lower()
    for prefix in (*PLAYER_DATA_DIRS, *PLAYER_DATA_FILES, *brand["playerData"]):
        if under(low, prefix.lower()):
            return f"'{path}' is player data"
    for segment in low.split("/"):
        if segment in LOADER_NAMES or segment.startswith("openloader"):
            return f"'{path}' has a loader path segment '{segment}'"
    return None


def forbidden_reason(path, sha256, brand):
    """Why a `client/...` file may not ship, or None. `path` is already a safe relative path."""
    reason = forbidden_dir_reason(path, brand)
    if reason:
        return reason
    low = path.lower()
    if low.split("/")[-1] == "mods-state.json":
        return f"'{path}' is mods-state.json"
    if low.startswith("client/mods/") and low.endswith(BINARY_SUFFIXES):
        return f"'{path}' is a native binary under client/mods/"
    if low.endswith(".dll"):
        allowed = {(d["path"].lower(), d["sha256"]) for d in brand["allowedDlls"]}
        if (low, sha256) not in allowed:
            return f"'{path}' is a dll that is not in brand.allowedDlls with sha256 {sha256}"
    return None


# ---------------------------------------------------------------- 7z

def find_sevenzip(explicit=None):
    if explicit:
        found = shutil.which(str(explicit))
        if not found:
            raise ReleaseError(f"7z binary '{explicit}' not found")
        return found
    for name in SEVENZIP_NAMES:
        found = shutil.which(name)
        if found:
            return found
    return None


class ArchiveEntry(NamedTuple):
    path: str
    size: int
    is_dir: bool
    file_type: str  # "-" regular, "d" directory, "l" symlink, "h" hardlink, other unix mode letters (p, c, b, s)


def _entry_file_type(fields):
    if fields.get("Folder") == "+" or "D" in fields.get("Attributes", "").split(" ")[0]:
        return "d"
    if fields.get("Symbolic Link"):
        return "l"
    if fields.get("Hard Link"):
        return "h"
    parts = fields.get("Attributes", "").split(" ")
    mode = parts[1] if len(parts) > 1 else ""
    return mode[0] if mode and mode[0] in "lpcbsd" else "-"


def list_archive(sevenzip, archive):
    """`7z l -slt` entries in archive order as ArchiveEntry tuples; raises ReleaseError when 7z fails."""
    result = subprocess.run([sevenzip, "l", "-slt", "-bd", str(archive)], capture_output=True, text=True,
                            encoding="utf-8", errors="replace")
    if result.returncode != 0:
        raise ReleaseError(f"7z l failed: {result.stderr.strip() or result.stdout.strip()}")
    _, separator, body = result.stdout.partition("\n----------\n")
    if not separator:
        raise ReleaseError("7z l -slt printed no entries")
    entries = []
    for block in body.split("\n\n"):
        fields = {}
        for line in block.splitlines():
            key, eq, value = line.partition(" = ")
            if eq:
                fields[key] = value
        if "Path" not in fields:
            continue
        file_type = _entry_file_type(fields)
        entries.append(ArchiveEntry(fields["Path"].replace("\\", "/"), int(fields.get("Size") or 0),
                                    file_type == "d", file_type))
    return entries


def hash_archive_members(sevenzip, archive, members):
    """Stream `7z x -so` once and return {path: sha256} for `members`, a list of (path, size) in archive order.

    Nothing is written to disk. Raises ReleaseError when 7z fails or the stream is not exactly the listed sizes."""
    digests = {}
    with tempfile.TemporaryFile() as errors:
        process = subprocess.Popen([sevenzip, "x", "-so", "-bd", "-y", str(archive)], stdout=subprocess.PIPE,
                                   stderr=errors)
        try:
            for path, size in members:
                digest, remaining = hashlib.sha256(), size
                while remaining:
                    chunk = process.stdout.read(min(1 << 20, remaining))
                    if not chunk:
                        raise ReleaseError(f"7z x stream ended inside '{path}'")
                    digest.update(chunk)
                    remaining -= len(chunk)
                digests[path] = digest.hexdigest()
            if process.stdout.read(1):
                raise ReleaseError("7z x stream holds more data than the listed sizes")
        finally:
            process.stdout.close()
            code = process.wait()
        if code != 0:
            errors.seek(0)
            raise ReleaseError(f"7z x failed ({code}): {errors.read().decode('utf-8', 'replace').strip()}")
    return digests
