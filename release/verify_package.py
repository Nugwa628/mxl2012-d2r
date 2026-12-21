#!/usr/bin/env python3
"""Verify a release folder made by package_release.py (manifest rules, objects, SHA256SUMS, archive, launcher).

    python3 -I verify_package.py RELEASE_DIR --brand BRAND.json [--sevenzip PATH] [--allow-incomplete]
        [--channel NAME] [--require-login-brand MOD]... [--require-asset-lock SET]...

--channel stable (the default) refuses any dev-menu mod, path or archive member; a brand channel such as test allows them.
--require-login-brand MOD demands a valid login backdrop, logo and serviceName in that mod's client.json.
--require-asset-lock SET demands a valid assets.lock.json of that set whose files all match the manifest.
Every release is also checked for private keys, key files, certificate files, the realm CA and every client.json.

Exit 0 when clean, 1 with one line per problem otherwise.
"""
import argparse
import json
import os
import stat
import sys
import tomllib
from pathlib import Path
from typing import Sequence

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

import common  # noqa: E402
from common import ReleaseError  # noqa: E402

MANIFEST_KEYS = {"schemaVersion", "product", "name", "version", "complete", "launcherMin", "objectsBase", "components",
                 "launch", "d2r", "emptyDirs", "archive", "launcher", "fileCount", "totalSize", "files"}
LOWEND_SUFFIX = ".lowend.sprite"
KNOWN_ASSET_SETS = {
    "hd-items-v005": {
        "counts": {"visuals": 494, "selected": 96, "native": 398, "shrines": 20, "wired": 110, "unwired": 6,
                   "files": 220},
        "prefix": "data/hd/global/ui/items/",
        "pairs": 110,
    },
}
MANIFEST_REQUIRED = {"schemaVersion", "product", "name", "version", "complete", "objectsBase", "components", "launch",
                     "fileCount", "totalSize", "files"}
CHANNEL_REQUIRED = {"schemaVersion", "product", "version", "manifest", "manifestSha256", "publishedAt"}
CHANNEL_KEYS = CHANNEL_REQUIRED | {"launcher"}


_MEMBER_TYPES = {"l": "symlink", "h": "hardlink", "p": "FIFO", "c": "character device", "b": "block device",
                 "s": "socket"}


def _is_count(value):
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def _read_json(release_dir, rel, label, problems):
    path, reason = _release_file_state(release_dir, rel)
    if reason:
        problems.append(f"{label}: cannot read ({reason})")
        return None, None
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


def _check_components(manifest, brand, by_path, objects_dir, problems):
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
        _check_mod_toml(objects_dir, toml_entry, mod, problems)
    if manifest.get("complete") is True:
        problems += [f"manifest: required mod '{m}' is missing from a complete release"
                     for m in brand["requiredMods"] if m not in ids]


def _check_mod_toml(objects_dir, entry, mod, problems):
    raw = _object_bytes(objects_dir, entry, entry["size"])
    if raw is None:
        return  # a missing or unsafe object is reported by the object check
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


def _object_state(objects_dir, digest):
    """(path, None) for a regular object file below real directories, else (None, why not)."""
    path = objects_dir / digest[:2] / digest
    for part, directory, label in ((objects_dir, True, "objects/"), (path.parent, True, f"objects/{digest[:2]}/"),
                                   (path, False, "")):
        try:
            mode = os.lstat(part).st_mode
        except OSError:
            return None, "missing"
        if stat.S_ISLNK(mode):
            return None, f"{label} is a symlink, only regular files may ship".strip()
        if not (stat.S_ISDIR(mode) if directory else stat.S_ISREG(mode)):
            return None, f"{label} is not a {'directory' if directory else 'regular file'}".strip()
    return path, None


def _check_objects(release_dir, by_path, problems):
    expected, names = {}, {}
    for path, entry in by_path.items():
        expected[entry["sha256"]] = entry["size"]
        names.setdefault(entry["sha256"], []).append(path)
    objects = release_dir / "objects"
    if objects.is_symlink() or (objects.exists() and not objects.is_dir()):
        problems.append("objects: must be a real directory, not a symlink or a file")
        return
    bad_buckets = set()
    if objects.is_dir():
        for bucket in sorted(os.scandir(objects), key=lambda e: e.name):
            if bucket.is_symlink():
                problems.append(f"objects/{bucket.name}: is a symlink, only real directories may hold objects")
                bad_buckets.add(bucket.name)
    for digest, size in sorted(expected.items()):
        if digest[:2] in bad_buckets:
            continue
        path, reason = _object_state(objects, digest)
        if reason:
            problems.append(f"objects/{digest[:2]}/{digest}: {reason}")
        elif path.stat().st_size != size:
            problems.append(f"objects/{digest[:2]}/{digest}: size {path.stat().st_size} != manifest {size}")
        else:
            actual, has_key = common.sha256_and_private_key(path)
            if actual != digest:
                problems.append(f"objects/{digest[:2]}/{digest}: content does not match its sha256")
            elif has_key:
                problems.append(f"objects/{digest[:2]}/{digest}: holds a private key ({', '.join(sorted(names[digest]))})")
    if objects.is_dir():
        for path in sorted(p for p in objects.rglob("*") if p.is_file() or p.is_symlink()):
            if path.parent == objects and path.name in bad_buckets:
                continue
            if path.name not in expected or path.parent.name != path.name[:2]:
                problems.append(f"{path.relative_to(release_dir).as_posix()}: object is not in the manifest")


def _object_bytes(objects_dir, entry, limit):
    """Up to `limit` + 1 bytes of the entry's object, or None when it is missing or unsafe (the object check reports that)."""
    path, reason = _object_state(objects_dir, entry["sha256"])
    if reason:
        return None
    try:
        with open(path, "rb") as handle:
            return handle.read(limit + 1)
    except OSError:
        return None


def _cert_problems(objects_dir, path, entry):
    if entry["size"] > common.MAX_REALM_CA_BYTES:
        return [f"{path} is {entry['size']} bytes, over the {common.MAX_REALM_CA_BYTES} byte limit"]
    data = _object_bytes(objects_dir, entry, common.MAX_REALM_CA_BYTES)
    return [] if data is None else common.pem_certificate_problems(data, label=path)


def _check_key_files(objects_dir, by_path, skip, problems):
    """Key files never ship and certificate files must be certificate-only PEM; `skip` is checked elsewhere."""
    for path, entry in sorted(by_path.items()):
        low = path.lower()
        if low.endswith(common.KEY_SUFFIXES):
            problems.append(f"manifest: '{path}' is a key file")
        elif low.endswith(common.CERT_SUFFIXES) and path != skip:
            problems += _cert_problems(objects_dir, path, entry)


def _check_stable(manifest, brand, by_path, problems):
    """A stable release carries no dev-only mod: not in the components, files, empty dirs, archive or required mods."""
    components = manifest.get("components")
    mods = components.get("mods", []) if isinstance(components, dict) else []
    for mod in mods if isinstance(mods, list) else []:
        if isinstance(mod, dict) and common.is_dev_only_mod(mod.get("id")):
            problems.append(f"stable: components.mods lists the dev-only mod '{mod.get('id')}'")
    for path in sorted(by_path):
        if common.dev_only_path(path):
            problems.append(f"stable: file '{path}' belongs to the dev-only mod '{common.dev_only_path(path)}'")
    empty = manifest.get("emptyDirs", [])
    for path in empty if isinstance(empty, list) else []:
        if common.dev_only_path(path):
            problems.append(f"stable: emptyDirs '{path}' belongs to the dev-only mod '{common.dev_only_path(path)}'")
    for mod_id in brand.get("requiredMods", ()):
        if common.is_dev_only_mod(mod_id):
            problems.append(f"stable: brand requiredMods lists the dev-only mod '{mod_id}'")


def _check_realm(brand, by_path, objects_dir, problems):
    """The realm CA named by the brand must be a listed, small, certificate-only `client/` file."""
    realm = brand.get("realm")
    ca_cert = realm.get("caCert") if isinstance(realm, dict) else None
    if ca_cert is None:
        return None
    if not isinstance(ca_cert, str) or not ca_cert.startswith("client/"):
        problems.append(f"realm: caCert '{ca_cert}' must be a path under client/")
    elif ca_cert not in by_path:
        problems.append(f"realm: caCert '{ca_cert}' is not a listed file")
    else:
        problems += _cert_problems(objects_dir, ca_cert, by_path[ca_cert])
    return ca_cert


def _declared_mods(manifest):
    components = manifest.get("components")
    mods = components.get("mods", []) if isinstance(components, dict) else []
    return {m["id"] for m in mods if isinstance(m, dict) and isinstance(m.get("id"), str)} if isinstance(mods, list) else set()


def _sidecars(by_path, name):
    """Every `client/mods/<dir>/<name>` path in any letter case, as its split segments."""
    return [path.split("/") for path in sorted(by_path)
            if path.count("/") == 3 and path.split("/")[3].lower() == name
            and path.split("/")[0].lower() == "client" and path.split("/")[1].lower() == "mods"]


def _sidecar_owner(parts, declared, problems):
    """The declared mod id that owns this sidecar; None (with a problem) when its spelling or mod does not fit."""
    path, name, mod_id = "/".join(parts), parts[3].lower(), parts[2]
    owned = True
    if parts[0] != "client" or parts[1] != "mods" or parts[3] != name:
        problems.append(f"{path}: must be spelled exactly client/mods/{mod_id}/{name}")
        owned = False
    if mod_id not in declared:
        hint = next((f" (declared as '{d}')" for d in sorted(declared) if d.lower() == mod_id.lower()), "")
        problems.append(f"{path}: mod '{mod_id}' is not in components.mods{hint}")
        owned = False
    return mod_id if owned else None


def _strict_json(data):
    """json.loads of UTF-8 `data` that rejects duplicate keys at any depth and non-finite numbers."""
    def pairs(items):
        seen = set()
        for key, _ in items:
            if key in seen:
                raise ValueError(f"duplicate JSON key '{key}'")
            seen.add(key)
        return dict(items)

    def constant(name):
        raise ValueError(f"non-finite number {name}")
    return json.loads(data.decode("utf-8"), object_pairs_hook=pairs, parse_constant=constant)


def _check_sprite(objects_dir, by_path, base, role, rel, frame, problems):
    path = f"{base}/{rel}"
    where = f"{path} ({role} of {base.rsplit("/", 1)[-1]}/{common.CLIENT_JSON})"
    entry = by_path.get(path)
    if entry is None:
        problems.append(f"login brand: {where} is not a listed file")
        return
    if entry["size"] > common.MAX_SPRITE_BYTES:
        problems.append(f"login brand: {where} is {entry['size']} bytes, over the {common.MAX_SPRITE_BYTES} byte limit")
        return
    data = _object_bytes(objects_dir, entry, common.MAX_SPRITE_BYTES)
    if data is None:
        return
    header, error = common.spa1_header(data)
    if error:
        problems.append(f"login brand: {where}: {error}")
        return
    width, height, frames = header["frame_width"], header["height"], header["frames"]
    if not (width > 0 and header["strip_width"] > 0 and height > 0 and frames > 0):
        problems.append(f"login brand: {where} has a zero dimension ({width}x{height}, {frames} frames)")
    elif frame >= frames:
        problems.append(f"login brand: {where} uses frame {frame} but has {frames}")
    elif width > common.MAX_LOGIN_DIM or height > common.MAX_LOGIN_DIM:
        problems.append(f"login brand: {where} is {width}x{height}, over {common.MAX_LOGIN_DIM}")


def _service_name(data):
    try:
        login = json.loads(data.decode("utf-8")).get("login")
    except (UnicodeDecodeError, ValueError, RecursionError, AttributeError):
        return None
    name = login.get("serviceName") if isinstance(login, dict) else None
    return name if isinstance(name, str) and name.strip() else None


def _check_client_json(by_path, declared, objects_dir, require_login_brand, problems):
    """Every client.json must parse and point at small sprites that exist; required mods need a full login brand."""
    present, branded = {}, set()
    for parts in _sidecars(by_path, common.CLIENT_JSON):
        path, base = "/".join(parts), "/".join(parts[:3])
        owner = _sidecar_owner(parts, declared, problems)
        if owner:
            present[owner] = path
        data = _object_bytes(objects_dir, by_path[path], common.MAX_CLIENT_JSON_BYTES)
        if data is None:
            continue
        try:
            found, sprites = common.client_json_problems(data)
        except RecursionError:
            found, sprites = [f"{common.CLIENT_JSON} is nested too deeply"], {}
        problems += [f"{path}: {message}" for message in found]
        if found:
            continue
        for role, (rel, frame) in sorted(sprites.items()):
            _check_sprite(objects_dir, by_path, base, role, rel, frame, problems)
        if owner and "backdrop" in sprites and "logo" in sprites and _service_name(data):
            branded.add(owner)
    for mod_id in require_login_brand:
        if mod_id not in present:
            problems.append(f"login brand: required mod '{mod_id}' has no {common.CLIENT_JSON} among its declared mods")
        elif mod_id not in branded:
            problems.append(f"login brand: {present[mod_id]} must hold a valid login backdrop, logo and serviceName")


def _known_set_problems(lock):
    """Why a lock named after a set with fixed coverage does not cover it exactly; empty for other sets."""
    spec = KNOWN_ASSET_SETS.get(lock["set"])
    if spec is None:
        return []
    problems = []
    if lock["counts"] != spec["counts"]:
        problems.append(f"set '{lock['set']}' counts must be exactly {spec['counts']}, found {lock['counts']}")
    paths = [item["path"] for item in lock["files"]]
    outside = [p for p in paths if not p.startswith(spec["prefix"]) or not p.endswith(".sprite")]
    if outside:
        problems.append(f"set '{lock['set']}' lists {len(outside)} files outside {spec['prefix']}*.sprite (first: {outside[0]})")
    lowend = [p for p in paths if p.endswith(LOWEND_SUFFIX)]
    full = {p for p in paths if p not in set(lowend)}
    if len(full) != spec["pairs"] or set(lowend) != {p[:-len(".sprite")] + LOWEND_SUFFIX for p in full}:
        problems.append(f"set '{lock['set']}' must hold exactly {spec['pairs']} .sprite files, each with its "
                        f"{LOWEND_SUFFIX} twin; found {len(full)} and {len(lowend)}")
    return problems


def _check_asset_locks(by_path, declared, objects_dir, require_asset_locks, problems):
    """Every assets.lock.json must be well formed and match the manifest; each required set needs one clean lock."""
    sets, clean_sets = {}, set()
    for parts in _sidecars(by_path, common.ASSET_LOCK):
        path, base = "/".join(parts), "/".join(parts[:3])
        owner = _sidecar_owner(parts, declared, problems)
        data = _object_bytes(objects_dir, by_path[path], common.MAX_CLIENT_JSON_BYTES)
        if data is None:
            continue
        try:
            if len(data) > common.MAX_CLIENT_JSON_BYTES:
                raise ValueError(f"over the {common.MAX_CLIENT_JSON_BYTES} byte limit")
            lock = _strict_json(data)
        except RecursionError:
            problems.append(f"{path}: not valid JSON (nested too deeply)")
            continue
        except (UnicodeDecodeError, ValueError) as error:
            problems.append(f"{path}: not valid JSON ({error})")
            continue
        found = common.asset_lock_problems(lock)
        problems += [f"{path}: {message}" for message in found]
        if found:
            continue
        sets.setdefault(lock["set"], []).append(path)
        clean = owner is not None
        counted = lock["counts"].get("files")
        if counted != len(lock["files"]):
            problems.append(f"{path}: counts.files {counted} != {len(lock['files'])} listed files")
            clean = False
        known = _known_set_problems(lock)
        problems += [f"{path}: {message}" for message in known]
        clean = clean and not known
        for item in lock["files"]:
            target = f"{base}/{item['path']}"
            entry = by_path.get(target)
            if entry is None:
                problems.append(f"{path}: '{target}' is not a listed file")
            elif entry["sha256"] != item["sha256"] or entry["size"] != item["size"]:
                problems.append(f"{path}: '{target}' does not match the lock (sha256 or size)")
            else:
                continue
            clean = False
        if clean:
            clean_sets.add(lock["set"])
    for name, paths in sorted(sets.items()):
        if len(paths) > 1:
            problems.append(f"asset lock: set '{name}' is declared by {len(paths)} locks ({', '.join(paths)})")
            clean_sets.discard(name)
    for name in require_asset_locks:
        if name not in clean_sets:
            problems.append(f"asset lock: required set '{name}' has no valid {common.ASSET_LOCK} matching the manifest")


def _release_file_state(release_dir, rel):
    """(path, None) for a regular file below real directories in release_dir, else (None, why not)."""
    if common.safe_relative_path("client/" + rel):
        return None, "does not exist in the release"
    parts = rel.split("/")
    cur = release_dir
    for index, name in enumerate(parts):
        cur = cur / name
        is_dir = index < len(parts) - 1
        try:
            mode = os.lstat(cur).st_mode
        except OSError:
            return None, "does not exist in the release"
        if stat.S_ISLNK(mode):
            return None, "is a symlink, only regular files may ship"
        if not (stat.S_ISDIR(mode) if is_dir else stat.S_ISREG(mode)):
            return None, "does not exist in the release"
    return cur, None


def _check_sums(release_dir, problems):
    sums = release_dir / "SHA256SUMS"
    if sums.is_symlink():
        problems.append("SHA256SUMS: is a symlink, only regular files may ship")
        return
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
        path, reason = _release_file_state(release_dir, rel)
        if reason:
            problems.append(f"SHA256SUMS: '{rel}' {reason}")
        elif common.sha256_file(path) != digest:
            problems.append(f"SHA256SUMS: '{rel}' does not match")
    actual = set()
    for root, dirs, files in os.walk(release_dir, followlinks=False):
        root_path = Path(root)
        dirs[:] = [d for d in dirs if not (root_path / d).is_symlink()]
        for name in files:
            candidate = root_path / name
            if name == "SHA256SUMS" and root_path == release_dir:
                continue
            if not candidate.is_symlink() and candidate.is_file():
                actual.add(candidate.relative_to(release_dir).as_posix())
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
    return entry["path"].split("/", 2)[-1] if label == "archive" else entry["path"]


def _check_binary(release_dir, label, rel, entry, problems):
    name = rel.rsplit("/", 1)[-1]
    path, reason = _release_file_state(release_dir, rel)
    if reason:
        if "symlink" in reason:
            problems.append(f"{label}: file {name} {reason}")
        else:
            problems.append(f"{label}: file {name} is missing")
    elif path.stat().st_size != entry["size"]:
        problems.append(f"{label}: size {path.stat().st_size} != manifest {entry['size']}")
    else:
        digest, has_key = common.sha256_and_private_key(path)
        if digest != entry["sha256"]:
            problems.append(f"{label}: sha256 does not match the manifest")
        elif has_key:
            problems.append(f"{label}: file {name} holds a private key")
        else:
            return path
    return None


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


def _check_archive(manifest, brand, release_dir, by_path, empty_dirs, sevenzip, channel, problems):
    entry = manifest.get("archive")
    if entry is None:
        return
    version = manifest.get("version")
    name = f"{brand['archiveBase']}-{version}.7z"
    rel = _check_file_entry(release_dir, "archive", entry, f"releases/{version}/{name}", problems)
    if rel is None:
        return
    if entry["name"] != name:
        problems.append(f"manifest: archive.name '{entry['name']}' should be '{name}'")
        return
    path = _check_binary(release_dir, "archive", rel, entry, problems)
    if path is None:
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
    if channel == common.STABLE_CHANNEL:
        problems += [f"archive: '{e.path}' belongs to the dev-only mod '{common.dev_only_path(e.path)}', "
                     "not allowed in a stable release" for e in listing if common.dev_only_path(e.path)]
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
        if not common.is_valid_launcher_version(version):
            problems.append(f"manifest: launcher.{platform}.version is not a valid SemVer version")
            continue
        rel = _check_file_entry(release_dir, f"launcher.{platform}", entry,
                                f"launcher/{version}/{names[platform]}", problems)
        if rel is not None:
            _check_binary(release_dir, f"launcher.{platform}", rel, entry, problems)


def _check_channel(release_dir, brand, manifest, manifest_bytes, problems):
    channel, _ = _read_json(release_dir, "channel-preview.json", "channel-preview.json", problems)
    if channel is None:
        return
    if not isinstance(channel, dict):
        problems.append("channel-preview.json: must be a JSON object")
        return
    unknown = sorted(set(channel) - CHANNEL_KEYS)
    missing = sorted(CHANNEL_REQUIRED - set(channel))
    if unknown or missing:
        problems += [f"channel-preview.json: unknown field '{k}'" for k in unknown]
        problems += [f"channel-preview.json: missing field '{k}'" for k in missing]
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
    manifest_launcher = manifest.get("launcher")
    if isinstance(manifest_launcher, dict) and manifest_launcher:
        if "launcher" not in channel:
            problems.append("channel-preview.json: missing launcher entry matching release-manifest.json")
        elif json.dumps(channel["launcher"], sort_keys=True) != json.dumps(manifest_launcher, sort_keys=True):
            problems.append("channel-preview.json: launcher does not match release-manifest.json")
    elif not manifest_launcher and "launcher" in channel:
        problems.append("channel-preview.json: unexpected launcher entry (release-manifest.json has no launcher)")


def verify_release(release_dir: Path, brand: dict, sevenzip: Path | None = None, allow_incomplete: bool = False, *,
                   channel: str = common.STABLE_CHANNEL, require_login_brand: Sequence[str] = (),
                   require_asset_locks: Sequence[str] = ()) -> list[str]:
    """Every problem found in `release_dir` as a list of one-line texts; empty means the release is valid."""
    release_dir = Path(release_dir)
    objects_dir = release_dir / "objects"
    problems = []
    if channel not in brand.get("channels", ()):
        problems.append(f"channel '{channel}' is not one of the brand channels {sorted(brand.get('channels', ()))}")
    manifest, manifest_bytes = _read_json(release_dir, "release-manifest.json", "release-manifest.json", problems)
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
    _check_objects(release_dir, by_path, problems)
    _check_components(manifest, brand, by_path, objects_dir, problems)
    _check_launch(manifest, problems)
    if channel == common.STABLE_CHANNEL:
        _check_stable(manifest, brand, by_path, problems)
    ca_cert = _check_realm(brand, by_path, objects_dir, problems)
    _check_key_files(objects_dir, by_path, ca_cert, problems)
    declared = _declared_mods(manifest)
    _check_client_json(by_path, declared, objects_dir, require_login_brand, problems)
    _check_asset_locks(by_path, declared, objects_dir, require_asset_locks, problems)
    _check_archive(manifest, brand, release_dir, by_path, empty_dirs, sevenzip, channel, problems)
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
    parser.add_argument("--channel", default=common.STABLE_CHANNEL,
                        help="channel the release is for; stable (default) refuses dev-only mods")
    parser.add_argument("--require-login-brand", metavar="MOD", action="append", default=[],
                        help="mod whose client.json must hold a full login brand (repeatable)")
    parser.add_argument("--require-asset-lock", metavar="SET", action="append", default=[],
                        help="asset set that needs a valid assets.lock.json (repeatable)")
    args = parser.parse_args(argv)
    try:
        brand = common.load_brand(args.brand)
        problems = verify_release(args.release_dir, brand, args.sevenzip, args.allow_incomplete, channel=args.channel,
                                  require_login_brand=args.require_login_brand,
                                  require_asset_locks=args.require_asset_lock)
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
