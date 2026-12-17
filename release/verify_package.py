#!/usr/bin/env python3
"""Verify a release folder made by package_release.py (manifest rules, objects, SHA256SUMS, archive, launcher).

    python3 -I verify_package.py RELEASE_DIR --brand BRAND.json [--sevenzip PATH] [--allow-incomplete]

Exit 0 when clean, 1 with one line per problem otherwise.
"""
import argparse
import json
import sys
import tomllib
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

import common  # noqa: E402
from common import ReleaseError  # noqa: E402

MANIFEST_KEYS = {"schemaVersion", "product", "name", "version", "complete", "launcherMin", "objectsBase", "components",
                 "launch", "d2r", "emptyDirs", "archive", "launcher", "fileCount", "totalSize", "files"}
MANIFEST_REQUIRED = {"schemaVersion", "product", "name", "version", "complete", "objectsBase", "components", "launch",
                     "fileCount", "totalSize", "files"}


_MEMBER_TYPES = {"l": "symlink", "h": "hardlink", "p": "FIFO", "c": "character device", "b": "block device",
                 "s": "socket"}


def _is_count(value):
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def _read_json(path, label, problems):
    try:
        data = path.read_bytes()
    except OSError as error:
        problems.append(f"{label}: cannot read ({error.strerror or error})")
        return None, None
    try:
        return json.loads(data), data
    except ValueError as error:
        problems.append(f"{label}: not valid JSON ({error})")
        return None, data


def _check_files(manifest, brand, problems):
    """Per-file rules; returns {path: entry} of the well-formed entries."""
    files = manifest.get("files")
    if not isinstance(files, list):
        problems.append("manifest: files must be a list")
        return {}
    by_path, folded = {}, {}
    total = 0
    for entry in files:
        if not isinstance(entry, dict) or set(entry) != {"path", "size", "sha256"}:
            problems.append("manifest: every file entry must hold exactly path, size and sha256")
            continue
        path, size, digest = entry["path"], entry["size"], entry["sha256"]
        message = common.safe_relative_path(path)
        if message:
            problems.append(f"manifest: {message}")
            continue
        if not _is_count(size):
            problems.append(f"manifest: '{path}' has a bad size")
            continue
        if not common.is_sha256_hex(digest):
            problems.append(f"manifest: '{path}' has a bad sha256")
            continue
        if path in by_path or folded.setdefault(path.lower(), path) != path:
            problems.append(f"manifest: '{path}' is listed twice (or differs only by case)")
            continue
        reason = common.forbidden_reason(path, digest, brand)
        if reason:
            problems.append(f"manifest: forbidden content: {reason}")
        by_path[path] = entry
        total += size
    if manifest.get("fileCount") != len(files):
        problems.append(f"manifest: fileCount {manifest.get('fileCount')} != {len(files)} files")
    if manifest.get("totalSize") != total:
        problems.append(f"manifest: totalSize {manifest.get('totalSize')} != sum of sizes {total}")
    return by_path


def _check_empty_dirs(manifest, brand, by_path, problems):
    empty = manifest.get("emptyDirs", [])
    if not isinstance(empty, list):
        problems.append("manifest: emptyDirs must be a list")
        return []
    valid, folded = [], set()
    for path in empty:
        message = common.relative_dir_path(path) if isinstance(path, str) else "emptyDirs entry is not text"
        if message:
            problems.append(f"manifest: {message}")
        elif path.lower() in folded:
            problems.append(f"manifest: emptyDirs lists '{path}' twice")
        elif common.forbidden_dir_reason(path, brand):
            problems.append(f"manifest: forbidden content: {common.forbidden_dir_reason(path, brand)}")
        elif any(f.lower().startswith(path.lower() + "/") or f.lower() == path.lower() for f in by_path):
            problems.append(f"manifest: emptyDirs '{path}' is not empty")
        else:
            valid.append(path)
        folded.add(str(path).lower())
    return valid


def _check_components(manifest, brand, by_path, release_dir, problems):
    components = manifest.get("components")
    if not isinstance(components, dict):
        problems.append("manifest: components must be an object")
        return
    for key, extra in (("client", {"platform"}), ("server", set())):
        entry = components.get(key)
        keys = {"version", "revision", "exe"} | extra
        if not isinstance(entry, dict) or set(entry) != keys:
            problems.append(f"manifest: components.{key} must hold exactly {sorted(keys)}")
            continue
        if not isinstance(entry["version"], str) or not entry["version"]:
            problems.append(f"manifest: components.{key}.version must be text")
        if not isinstance(entry["revision"], str) or not common.REVISION_RE.fullmatch(entry["revision"]):
            problems.append(f"manifest: components.{key}.revision must be 40 lower-case hex characters")
        if entry["exe"] not in by_path:
            problems.append(f"manifest: components.{key}.exe '{entry['exe']}' is not a listed file")
        if key == "client" and entry["platform"] != common.PLATFORM_WIN:
            problems.append(f"manifest: components.client.platform must be {common.PLATFORM_WIN}")
    mods = components.get("mods", [])
    if not isinstance(mods, list):
        problems.append("manifest: components.mods must be a list")
        return
    ids = set()
    for mod in mods:
        if not isinstance(mod, dict) or set(mod) != {"id", "version", "dir"}:
            problems.append("manifest: every mods entry must hold exactly id, version and dir")
            continue
        mod_id = mod["id"]
        if not common.is_safe_segment(mod_id) or mod["dir"] != f"client/mods/{mod_id}":
            problems.append(f"manifest: mod '{mod_id}' must live in client/mods/<id>")
            continue
        if mod_id in ids:
            problems.append(f"manifest: mod '{mod_id}' is listed twice")
        ids.add(mod_id)
        toml_entry = by_path.get(f"{mod['dir']}/mod.toml")
        if toml_entry is None:
            problems.append(f"manifest: mod '{mod_id}' has no mod.toml file")
            continue
        _check_mod_toml(release_dir, toml_entry, mod, problems)
    if manifest.get("complete") is True:
        problems += [f"manifest: required mod '{m}' is missing from a complete release"
                     for m in brand["requiredMods"] if m not in ids]


def _check_mod_toml(release_dir, entry, mod, problems):
    path = release_dir / "objects" / entry["sha256"][:2] / entry["sha256"]
    try:
        raw = path.read_bytes()
    except OSError:
        return  # a missing object is reported by the object check
    where = f"mod.toml of '{mod['id']}' (objects/{entry['sha256'][:2]}/{entry['sha256']})"
    try:
        meta = tomllib.loads(raw.decode("utf-8"))
    except UnicodeDecodeError as error:
        problems.append(f"manifest: {where} is not valid UTF-8 ({error})")
        return
    except tomllib.TOMLDecodeError as error:
        problems.append(f"manifest: {where} is not valid TOML ({error})")
        return
    if meta.get("id") != mod["id"]:
        problems.append(f"manifest: mod.toml of '{mod['id']}' has id '{meta.get('id')}'")
    if meta.get("version") != mod["version"]:
        problems.append(f"manifest: mod '{mod['id']}' version {mod['version']} != mod.toml {meta.get('version')}")


def _check_launch(manifest, problems):
    launch = manifest.get("launch")
    if not isinstance(launch, dict) or not set(launch) <= {"rules", "sharedStash"} or launch.get("rules") != "d2r":
        problems.append("manifest: launch must be {rules: 'd2r', sharedStash: bool}")
    elif "sharedStash" in launch and not isinstance(launch["sharedStash"], bool):
        problems.append("manifest: launch.sharedStash must be a bool")
    d2r = manifest.get("d2r")
    if d2r is not None and (not isinstance(d2r, dict) or not set(d2r) <= {"build", "version"}):
        problems.append("manifest: d2r may hold only build and version")


def _check_objects(release_dir, by_path, problems):
    expected = {}
    for entry in by_path.values():
        expected[entry["sha256"]] = entry["size"]
    for digest, size in sorted(expected.items()):
        path = release_dir / "objects" / digest[:2] / digest
        if not path.is_file():
            problems.append(f"objects/{digest[:2]}/{digest}: missing")
        elif path.stat().st_size != size:
            problems.append(f"objects/{digest[:2]}/{digest}: size {path.stat().st_size} != manifest {size}")
        elif common.sha256_file(path) != digest:
            problems.append(f"objects/{digest[:2]}/{digest}: content does not match its sha256")
    objects = release_dir / "objects"
    if objects.is_dir():
        for path in sorted(p for p in objects.rglob("*") if p.is_file()):
            if path.name not in expected or path.parent.name != path.name[:2]:
                problems.append(f"{path.relative_to(release_dir).as_posix()}: object is not in the manifest")


def _check_sums(release_dir, problems):
    sums = release_dir / "SHA256SUMS"
    try:
        lines = sums.read_text(encoding="utf-8").splitlines()
    except OSError:
        problems.append("SHA256SUMS: missing")
        return
    listed = {}
    for line in lines:
        digest, separator, rel = line.partition("  ")
        if not separator or not common.is_sha256_hex(digest) or not rel:
            problems.append(f"SHA256SUMS: malformed line '{line}'")
        elif rel in listed:
            problems.append(f"SHA256SUMS: '{rel}' is listed twice")
        else:
            listed[rel] = digest
    for rel, digest in sorted(listed.items()):
        path = release_dir / rel
        if common.safe_relative_path("client/" + rel) or not path.is_file():
            problems.append(f"SHA256SUMS: '{rel}' does not exist in the release")
        elif common.sha256_file(path) != digest:
            problems.append(f"SHA256SUMS: '{rel}' does not match")
    actual = {p.relative_to(release_dir).as_posix() for p in release_dir.rglob("*")
              if p.is_file() and p.name != "SHA256SUMS"}
    problems += [f"SHA256SUMS: '{rel}' is not listed" for rel in sorted(actual - set(listed))]


def _check_file_entry(release_dir, label, entry, expected_path, problems):
    keys = {"name", "path", "size", "sha256"} if label == "archive" else {"version", "path", "size", "sha256"}
    if not isinstance(entry, dict) or set(entry) != keys:
        problems.append(f"manifest: {label} must hold exactly {sorted(keys)}")
        return None
    if entry["path"] != expected_path:
        problems.append(f"manifest: {label}.path '{entry['path']}' should be '{expected_path}'")
        return None
    if not _is_count(entry["size"]) or not common.is_sha256_hex(entry["sha256"]):
        problems.append(f"manifest: {label} has a bad size or sha256")
        return None
    return release_dir / entry["path"].split("/", 2)[-1] if label == "archive" else release_dir / entry["path"]


def _check_binary(label, path, entry, problems):
    if not path.is_file():
        problems.append(f"{label}: file {path.name} is missing")
    elif path.stat().st_size != entry["size"]:
        problems.append(f"{label}: size {path.stat().st_size} != manifest {entry['size']}")
    elif common.sha256_file(path) != entry["sha256"]:
        problems.append(f"{label}: sha256 does not match the manifest")
    else:
        return True
    return False


def _check_archive_members(listing, problems):
    """Reject duplicate, unsafe and non-regular members; True when the listing cannot be trusted for extraction."""
    structural, seen = False, set()
    for entry in listing:
        if entry.path in seen:
            problems.append(f"archive: '{entry.path}' is listed twice")
            structural = True
        seen.add(entry.path)
        if entry.file_type not in ("-", "d"):
            problems.append(f"archive: '{entry.path}' is a {_MEMBER_TYPES.get(entry.file_type, 'special')}, "
                            "only files and directories may ship")
            structural = True
        message = None if entry.path == "client" else common.safe_relative_path(entry.path)
        if message:
            problems.append(f"archive: {message}")
            structural = True
    return structural


def _check_archive(manifest, brand, release_dir, by_path, empty_dirs, sevenzip, problems):
    entry = manifest.get("archive")
    if entry is None:
        return
    version = manifest.get("version")
    name = f"{brand['archiveBase']}-{version}.7z"
    path = _check_file_entry(release_dir, "archive", entry, f"releases/{version}/{name}", problems)
    if path is None:
        return
    if entry["name"] != name:
        problems.append(f"manifest: archive.name '{entry['name']}' should be '{name}'")
        return
    if not _check_binary("archive", path, entry, problems):
        return
    binary = common.find_sevenzip(sevenzip)
    if binary is None:
        problems.append("archive: no 7z binary found to list the archive (use --sevenzip PATH)")
        return
    try:
        listing = common.list_archive(binary, path)
    except ReleaseError as error:
        problems.append(f"archive: {error}")
        return
    structural = _check_archive_members(listing, problems)
    folders = {e.path for e in listing if e.is_dir}
    files = {e.path: e.size for e in listing if not e.is_dir}
    if not structural:
        try:
            streamed = common.hash_archive_members(
                binary, path, [(e.path, e.size) for e in listing if not e.is_dir and e.size])
        except ReleaseError as error:
            problems.append(f"archive: {error}")
            streamed = {}
        for member, size in sorted(files.items()):
            wanted = by_path.get(member)
            if wanted is None or wanted["size"] != size:
                continue  # reported below as extra or wrong size
            digest = common.sha256_bytes(b"") if size == 0 else streamed.get(member)
            if digest is not None and digest != wanted["sha256"]:
                problems.append(f"archive: '{member}' content does not match its manifest sha256")
    expected = {p: e["size"] for p, e in by_path.items()}
    for missing in sorted(expected.keys() - files.keys()):
        problems.append(f"archive: '{missing}' is missing")
    for extra in sorted(files.keys() - expected.keys()):
        problems.append(f"archive: '{extra}' is not in the manifest")
    for shared in sorted(expected.keys() & files.keys()):
        if expected[shared] != files[shared]:
            problems.append(f"archive: '{shared}' has size {files[shared]}, manifest says {expected[shared]}")
    allowed = {"client"}
    for source in (*expected, *empty_dirs):
        parts = source.split("/")
        allowed.update("/".join(parts[:i]) for i in range(1, len(parts)))
    allowed.update(empty_dirs)
    for missing in sorted(set(empty_dirs) - folders):
        problems.append(f"archive: empty directory '{missing}' is missing")
    for extra in sorted(folders - allowed):
        problems.append(f"archive: directory '{extra}' is not in the manifest")


def _check_launcher(manifest, brand, release_dir, problems):
    launcher = manifest.get("launcher", {})
    if not isinstance(launcher, dict):
        problems.append("manifest: launcher must be an object")
        return
    names = {common.PLATFORM_WIN: brand["exeBaseName"] + ".exe", common.PLATFORM_LINUX: brand["exeBaseName"]}
    for platform, entry in sorted(launcher.items()):
        if platform not in names:
            problems.append(f"manifest: launcher platform '{platform}' is unknown")
            continue
        version = entry.get("version") if isinstance(entry, dict) else None
        if not common.is_safe_segment(version):
            problems.append(f"manifest: launcher.{platform}.version is not a safe segment")
            continue
        path = _check_file_entry(release_dir, f"launcher.{platform}", entry,
                                 f"launcher/{version}/{names[platform]}", problems)
        if path is not None:
            _check_binary(f"launcher.{platform}", path, entry, problems)


def _check_channel(release_dir, brand, manifest, manifest_bytes, problems):
    channel, _ = _read_json(release_dir / "channel-preview.json", "channel-preview.json", problems)
    if channel is None:
        return
    keys = {"schemaVersion", "product", "version", "manifest", "manifestSha256", "publishedAt"}
    if not isinstance(channel, dict) or set(channel) != keys:
        problems.append(f"channel-preview.json: must hold exactly {sorted(keys)}")
        return
    if channel["schemaVersion"] != common.SCHEMA_VERSION:
        problems.append(f"channel-preview.json: schemaVersion must be {common.SCHEMA_VERSION}")
    if channel["product"] != brand["productId"]:
        problems.append(f"channel-preview.json: product '{channel['product']}' != brand productId")
    if channel["version"] != manifest.get("version"):
        problems.append("channel-preview.json: version differs from the manifest")
    if channel["manifest"] != f"releases/{manifest.get('version')}/release-manifest.json":
        problems.append(f"channel-preview.json: manifest path '{channel['manifest']}' is wrong")
    if channel["manifestSha256"] != common.sha256_bytes(manifest_bytes):
        problems.append("channel-preview.json: manifestSha256 does not match release-manifest.json")
    if not isinstance(channel["publishedAt"], str) or not common.PUBLISHED_AT_RE.fullmatch(channel["publishedAt"]):
        problems.append("channel-preview.json: publishedAt must look like 2026-01-01T00:00:00Z")


def verify_release(release_dir, brand, sevenzip=None, allow_incomplete=False):
    """Every problem found in `release_dir` as a list of one-line texts; empty means the release is valid."""
    release_dir = Path(release_dir)
    problems = []
    manifest, manifest_bytes = _read_json(release_dir / "release-manifest.json", "release-manifest.json", problems)
    if manifest is None:
        return problems
    if not isinstance(manifest, dict):
        return ["release-manifest.json: must be a JSON object"]
    problems += [f"manifest: unknown field '{k}'" for k in sorted(set(manifest) - MANIFEST_KEYS)]
    problems += [f"manifest: missing field '{k}'" for k in sorted(MANIFEST_REQUIRED - set(manifest))]
    if problems:
        return problems
    if manifest["schemaVersion"] != common.SCHEMA_VERSION:
        problems.append(f"manifest: schemaVersion {manifest['schemaVersion']} is not {common.SCHEMA_VERSION}")
    if manifest["product"] != brand["productId"]:
        problems.append(f"manifest: product '{manifest['product']}' != brand productId '{brand['productId']}'")
    if not common.is_safe_segment(manifest["version"]):
        problems.append("manifest: version is not a safe segment")
    if not isinstance(manifest["complete"], bool):
        problems.append("manifest: complete must be a bool")
    elif not manifest["complete"] and not allow_incomplete:
        problems.append("manifest: release is not complete (use --allow-incomplete to accept it)")
    if manifest["objectsBase"] != "objects/":
        problems.append("manifest: objectsBase must be 'objects/'")
    by_path = _check_files(manifest, brand, problems)
    empty_dirs = _check_empty_dirs(manifest, brand, by_path, problems)
    _check_components(manifest, brand, by_path, release_dir, problems)
    _check_launch(manifest, problems)
    _check_objects(release_dir, by_path, problems)
    _check_archive(manifest, brand, release_dir, by_path, empty_dirs, sevenzip, problems)
    _check_launcher(manifest, brand, release_dir, problems)
    _check_channel(release_dir, brand, manifest, manifest_bytes, problems)
    _check_sums(release_dir, problems)
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("release_dir", type=Path)
    parser.add_argument("--brand", required=True, type=Path)
    parser.add_argument("--sevenzip", help="7z binary (default: 7z, 7zz, 7za or 7zr on PATH)")
    parser.add_argument("--allow-incomplete", action="store_true", help="accept complete:false manifests")
    args = parser.parse_args(argv)
    try:
        brand = common.load_brand(args.brand)
        problems = verify_release(args.release_dir, brand, args.sevenzip, args.allow_incomplete)
    except ReleaseError as error:
        problems = [str(error)]
    for line in problems:
        print(f"verify_package: {line}", file=sys.stderr)
    if problems:
        return 1
    print(f"verify_package: {args.release_dir} ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
