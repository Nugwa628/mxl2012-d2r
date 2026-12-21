#!/usr/bin/env python3
"""Release package v2: stage a client build plus mod packages into a verifiable `<out>/<version>/` folder.

    python3 -I package_release.py --brand BRAND.json --version V (--client-zip ZIP | --client-dir DIR) --out DIR
        [--mods-root DIR] [--mod ID]... [--launcher-win EXE] [--launcher-linux BIN] [--launcher-version V]
        [--no-archive] [--allow-incomplete] [--require-license] [--sevenzip PATH] [--no-shared-stash]
        [--channel NAME] [--include-dev-mods] [--brand-out FILE]
        [--realm-host H --realm-ca PEM --realm-quic-only --realm-port N --realm-spki-pin HEX ...]

The stable channel never carries a dev-only mod (an id ending in -dev-menu): discovered ones are skipped with a note,
requested, required or client-supplied ones are refused. Other channels pack them only with --mod or --include-dev-mods.
--realm-* flags add or override the brand's online realm; --realm-ca ships the CA root at the brand's realm.caCert path
under client/, and --brand-out writes the effective brand.json to build the launcher with. Any private key, key file or
non-certificate PEM/CRT in the client is refused.

Output: release-manifest.json (schema 3), channel-preview.json, SHA256SUMS, objects/<aa>/<sha>, the 7z archive and the
optional launcher binaries. Publishing is not part of this tool; verify the result with verify_package.py.
"""
import argparse
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

import common  # noqa: E402
from common import ReleaseError  # noqa: E402

DEFAULT_MODS_ROOT = "/d2work/cache/d2r-rust/mods"
CLIENT_EXE = "client/d2r-client.exe"
SERVER_EXE = "client/d2-server.exe"
SKIPPED_TOP_LEVEL = ("d2r-saves", "1.14d-saves")


def _warn(message):
    print(f"warning: {message}", file=sys.stderr)


def _skipped_client_path(rel, brand):
    low = rel.lower()
    top = low.split("/")[0]
    if top in SKIPPED_TOP_LEVEL:
        return True
    return any(common.under("client/" + low, p.lower()) for p in brand["playerData"])


def _copy_stream(src, dst):
    with open(dst, "wb") as out:
        shutil.copyfileobj(src, out, 1 << 20)


def _copy_client_dir(src, stage_client, brand, problems):
    for root, dirs, files in os.walk(src):
        dirs.sort()
        rel_root = Path(root).relative_to(src).as_posix()
        dirs[:] = [d for d in dirs if not _skipped_client_path(d if rel_root == "." else f"{rel_root}/{d}", brand)]
        for name in sorted(dirs + files):
            full = Path(root) / name
            rel = name if rel_root == "." else f"{rel_root}/{name}"
            if _skipped_client_path(rel, brand):
                continue
            if full.is_symlink():
                problems.append(f"client input: '{rel}' is a link")
                continue
            message = common.safe_relative_path("client/" + rel)
            if message:
                problems.append(f"client input: {message}")
                continue
            target = stage_client / rel
            if full.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            elif full.is_file():
                target.parent.mkdir(parents=True, exist_ok=True)
                with open(full, "rb") as handle:
                    _copy_stream(handle, target)
            else:
                problems.append(f"client input: '{rel}' is not a regular file")


def _copy_client_zip(src, stage_client, brand, problems):
    try:
        archive = zipfile.ZipFile(src)
    except (OSError, zipfile.BadZipFile) as error:
        raise ReleaseError(f"cannot read client zip {src}: {error}") from error
    seen = set()
    with archive:
        for info in archive.infolist():
            rel = info.filename.rstrip("/")
            if _skipped_client_path(rel, brand):
                continue
            if rel.lower() in seen:
                problems.append(f"client input: '{rel}' appears twice")
                continue
            seen.add(rel.lower())
            message = common.safe_relative_path("client/" + rel)
            if message:
                problems.append(f"client input: {message}")
                continue
            kind = stat.S_IFMT(info.external_attr >> 16)
            if kind not in (0, stat.S_IFREG, stat.S_IFDIR):
                problems.append(f"client input: '{rel}' is not a regular file")
                continue
            target = stage_client / rel
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(info) as handle:
                _copy_stream(handle, target)


def _copy_mod(src, dest, problems, mod_id):
    for root, dirs, files in os.walk(src):
        dirs.sort()
        rel_root = Path(root).relative_to(src).as_posix()
        for name in sorted(dirs + files):
            full = Path(root) / name
            rel = name if rel_root == "." else f"{rel_root}/{name}"
            if full.is_symlink():
                problems.append(f"mod {mod_id}: '{rel}' is a link")
            elif full.is_dir():
                (dest / rel).mkdir(parents=True, exist_ok=True)
            elif full.is_file():
                (dest / rel).parent.mkdir(parents=True, exist_ok=True)
                with open(full, "rb") as handle:
                    _copy_stream(handle, dest / rel)
            else:
                problems.append(f"mod {mod_id}: '{rel}' is not a regular file")


def _read_mod_toml(src, mod_id):
    try:
        meta = tomllib.loads((src / "mod.toml").read_text(encoding="utf-8"))
    except OSError as error:
        raise ReleaseError(f"mod {mod_id}: cannot read mod.toml: {error}") from error
    except tomllib.TOMLDecodeError as error:
        raise ReleaseError(f"mod {mod_id}: mod.toml is not valid TOML: {error}") from error
    if meta.get("id") != mod_id:
        raise ReleaseError(f"mod {mod_id}: mod.toml id '{meta.get('id')}' does not match the directory name")
    version = meta.get("version")
    if not isinstance(version, str) or not version.strip():
        raise ReleaseError(f"mod {mod_id}: mod.toml needs a text version")
    return meta


def _default_mod_ids(mods_root, required, channel, include_dev_mods):
    found = sorted(p.name for p in mods_root.iterdir() if (p / "mod.toml").is_file()) if mods_root.is_dir() else []
    extra = []
    for mod_id in found:
        if mod_id in required:
            continue
        if common.is_dev_only_mod(mod_id) and not (include_dev_mods and channel != common.STABLE_CHANNEL):
            print(f"skipping dev-only mod on {channel} channel: {mod_id}", file=sys.stderr)
            continue
        extra.append(mod_id)
    return list(required) + extra


def _stage_mods(brand, mods_root, requested, allow_incomplete, require_license, stage_client, problems,
                channel=None, include_dev_mods=False):
    channel = channel or brand["defaultChannel"]
    stable = channel == common.STABLE_CHANNEL
    required = brand["requiredMods"]
    wanted = list(requested) if requested else _default_mod_ids(mods_root, required, channel, include_dev_mods)
    if stable:
        for mod_id in dict.fromkeys(list(required) + list(requested)):
            if common.is_dev_only_mod(mod_id):
                where = "requested with --mod" if mod_id in requested else "listed in requiredMods"
                problems.append(f"dev-only mod {mod_id} is {where} but never ships on the {channel} channel")
        wanted = [m for m in wanted if not common.is_dev_only_mod(m)]
    components = []
    for mod_id in dict.fromkeys(wanted):
        if not common.is_safe_segment(mod_id):
            problems.append(f"mod id '{mod_id}' is not a single safe path segment")
            continue
        src = mods_root / mod_id
        if not (src / "mod.toml").is_file():
            if requested or mod_id not in required:
                problems.append(f"mod {mod_id}: no mod.toml under {mods_root}")
            continue
        try:
            meta = _read_mod_toml(src, mod_id)
        except ReleaseError as error:
            problems.append(str(error))
            continue
        license_text = meta.get("license")
        if not isinstance(license_text, str) or not license_text.strip():
            if require_license:
                problems.append(f"mod {mod_id}: mod.toml has no license")
            else:
                _warn(f"mod {mod_id}: mod.toml has no license")
            license_text = None
        dest = stage_client / "mods" / mod_id
        dest.mkdir(parents=True, exist_ok=True)
        _copy_mod(src, dest, problems, mod_id)
        components.append({"id": mod_id, "version": meta["version"], "dir": f"client/mods/{mod_id}",
                           "license": license_text})
    for mod_id in required:
        if mod_id in {c["id"] for c in components} or any(p.startswith(f"mod {mod_id}") for p in problems):
            continue
        if stable and common.is_dev_only_mod(mod_id):
            continue
        if allow_incomplete:
            _warn(f"required mod {mod_id} is not part of this release")
        else:
            problems.append(f"required mod {mod_id} is not part of this release")
    return components


def realm_ca_path(brand):
    """The brand's realm.caCert (a safe path under client/), or None when the brand has no realm CA."""
    realm = brand.get("realm")
    ca_cert = realm.get("caCert") if isinstance(realm, dict) else None
    if ca_cert is not None and (not ca_cert.startswith("client/") or common.safe_relative_path(ca_cert)):
        raise ReleaseError(f"realm.caCert '{ca_cert}' must be a safe path under client/")
    return ca_cert


def load_realm_ca(path):
    """The bytes of a --realm-ca file: a regular file (never a link) holding certificates only."""
    try:
        if stat.S_ISLNK(os.lstat(path).st_mode):
            raise ReleaseError(f"realm CA {path} is a link; give the certificate file itself")
        if not stat.S_ISREG(os.lstat(path).st_mode):
            raise ReleaseError(f"realm CA {path} is not a regular file")
        with open(os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)), "rb") as handle:
            if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
                raise ReleaseError(f"realm CA {path} is not a regular file")
            data = handle.read(common.MAX_REALM_CA_BYTES + 1)
    except OSError as error:
        raise ReleaseError(f"cannot read realm CA {path}: {error}") from error
    found = common.pem_certificate_problems(data, label=str(path))
    if found:
        raise ReleaseError("\n".join(found))
    return data


def write_brand_file(path, brand):
    """Writes the brand JSON through an exclusive temp file and an atomic rename; refuses a link as the destination."""
    path = Path(path)
    if path.is_symlink():
        raise ReleaseError(f"brand output {path} is a link; give a regular file path")
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, prefix=f".{path.name}.",
                                         suffix=".tmp", delete=False)
    try:
        with handle:
            handle.write(json.dumps(brand, indent=2, ensure_ascii=False) + "\n")
            handle.flush()
        os.chmod(handle.name, 0o644)
        os.replace(handle.name, path)
    except BaseException:
        Path(handle.name).unlink(missing_ok=True)
        raise


def _stage_realm_ca(brand, realm_ca, stage_root):
    """Copies the --realm-ca PEM to realm.caCert once client input and mods are staged; any other copy there must match."""
    ca_cert = realm_ca_path(brand)
    if realm_ca is not None:
        if ca_cert is None:
            raise ReleaseError("--realm-ca needs a brand realm with caCert (add --realm-host and --realm-quic-only)")
        data = load_realm_ca(realm_ca)
        target = stage_root / ca_cert
        if target.is_file():
            if target.read_bytes() != data:
                raise ReleaseError(f"realm CA {realm_ca} differs from the staged {ca_cert}; refusing to pick one")
        elif target.exists():
            raise ReleaseError(f"{ca_cert} is staged as something other than a file")
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    if ca_cert is not None and not (stage_root / ca_cert).is_file():
        raise ReleaseError(f"realm.caCert {ca_cert} is not in the release: pass --realm-ca or supply it in the client input")


def _scan_stage(stage_client, brand, problems, channel=None):
    """Every staged file as (path, size, sha256) and the empty directories, with every forbidden-content check."""
    stable = (channel or brand["defaultChannel"]) == common.STABLE_CHANNEL
    files, empty_dirs, seen = [], [], {}
    for root, dirs, names in os.walk(stage_client):
        dirs.sort()
        rel_root = "/".join(("client", *Path(root).relative_to(stage_client).parts))
        if not dirs and not names and rel_root != "client":
            empty_dirs.append(rel_root)
            reason = common.forbidden_dir_reason(rel_root, brand)
            if reason:
                problems.append(reason)
            if stable and common.dev_only_path(rel_root):
                problems.append(f"dev-only mod directory '{rel_root}' never ships on the stable channel")
        for name in sorted(names):
            path = f"{rel_root}/{name}"
            full = Path(root) / name
            digest, has_private_key = common.sha256_and_private_key(full)
            clash = seen.setdefault(path.lower(), path)
            if clash != path:
                problems.append(f"'{path}' and '{clash}' differ only by case")
            reason = common.forbidden_reason(path, digest, brand)
            if reason:
                problems.append(reason)
            low_name = name.lower()
            if has_private_key:
                problems.append(f"'{path}' holds a private key")
            key_suffix = next((x for x in common.KEY_SUFFIXES if low_name.endswith(x)), None)
            if key_suffix:
                problems.append(f"'{path}' is a key file ({key_suffix}); key files never ship")
            if low_name.endswith(common.CERT_SUFFIXES):
                with open(full, "rb") as handle:
                    problems += common.pem_certificate_problems(handle.read(common.MAX_REALM_CA_BYTES + 1), label=path)
            if stable and common.dev_only_path(path):
                problems.append(f"dev-only mod file '{path}' never ships on the stable channel")
            files.append({"path": path, "size": full.stat().st_size, "sha256": digest})
    return sorted(files, key=lambda f: f["path"]), sorted(empty_dirs)


def _normalise_stage(stage_client):
    for root, dirs, names in os.walk(stage_client, topdown=False):
        for name in names:
            path = Path(root) / name
            os.chmod(path, 0o644)
            os.utime(path, (common.FIXED_MTIME, common.FIXED_MTIME))
        os.chmod(root, 0o755)
        os.utime(root, (common.FIXED_MTIME, common.FIXED_MTIME))


def _client_metadata(stage_client, release_version, overrides):
    """Version and revision of the client and server: explicit options, else the build record in the client."""
    build = {}
    record = stage_client / "BUILD.json"
    if record.is_file():
        try:
            build = json.loads(record.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            raise ReleaseError("client/BUILD.json is not valid JSON") from None
        if not isinstance(build, dict):
            raise ReleaseError("client/BUILD.json must be a JSON object")
    server = build.get("d2_server") if isinstance(build.get("d2_server"), dict) else {}
    values = {
        "client_version": overrides.get("client_version") or build.get("zip_number"),
        "client_revision": overrides.get("client_revision") or build.get("client_tree"),
        "server_version": overrides.get("server_version"),
        "server_revision": overrides.get("server_revision") or server.get("revision"),
    }
    values["server_version"] = values["server_version"] or values["client_version"]
    for key, fallback in (("client_version", release_version), ("server_version", release_version),
                          ("client_revision", "0" * 40), ("server_revision", "0" * 40)):
        if not values[key]:
            _warn(f"{key.replace('_', ' ')} is unknown (no option, no client/BUILD.json); using '{fallback}'")
            values[key] = fallback
        values[key] = str(values[key])
    for key in ("client_revision", "server_revision"):
        if not common.REVISION_RE.fullmatch(values[key]):
            raise ReleaseError(f"{key.replace('_', ' ')} '{values[key]}' must be 40 lower-case hex characters")
    return values


def _run_sevenzip(sevenzip, stage_root, archive_path):
    command = [sevenzip, *common.SEVENZIP_ARGS, str(archive_path), "client"]
    result = subprocess.run(command, cwd=stage_root, capture_output=True, text=True, errors="replace")
    if result.returncode != 0:
        raise ReleaseError(f"7z failed ({result.returncode}): {(result.stderr or result.stdout).strip()}")


def _copy_launcher(src, dest, executable):
    src = Path(src)
    if src.is_symlink() or not src.is_file():
        raise ReleaseError(f"launcher binary {src} is not a regular file")
    if common.sha256_and_private_key(src)[1]:
        raise ReleaseError(f"launcher binary {src} holds a private key")
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dest)
    os.chmod(dest, 0o755 if executable else 0o644)


def _write_json(path, value):
    data = (json.dumps(value, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
    path.write_bytes(data)
    return data


def _write_sha256sums(release_dir):
    lines = []
    for path in sorted(p for p in release_dir.rglob("*") if p.is_file() and p.name != "SHA256SUMS"):
        lines.append(f"{common.sha256_file(path)}  {path.relative_to(release_dir).as_posix()}\n")
    (release_dir / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")


def package_release(brand, version, out, *, client_zip=None, client_dir=None, mods_root=None, mods=(),
                    launcher_win=None, launcher_linux=None, launcher_version=None, launcher_min=None, archive=True,
                    allow_incomplete=False, require_license=False, sevenzip=None, shared_stash=True,
                    d2r_build=95032, d2r_version="3.4", published_at=None, client_version=None,
                    client_revision=None, server_version=None, server_revision=None, channel=None,
                    include_dev_mods=False, realm_ca=None):
    """Build `<out>/<version>/`; returns the final directory. Raises ReleaseError listing every refusal."""
    brand_found = common.brand_problems(brand)
    if brand_found:
        raise ReleaseError("brand: " + "; ".join(brand_found))
    channel = brand["defaultChannel"] if channel is None else channel
    if channel not in brand["channels"]:
        raise ReleaseError(f"channel '{channel}' is not one of {', '.join(brand['channels'])}")
    if channel == common.STABLE_CHANNEL and include_dev_mods:
        raise ReleaseError(f"--include-dev-mods is refused on the {channel} channel")
    if (client_zip is None) == (client_dir is None):
        raise ReleaseError("give exactly one of --client-zip and --client-dir")
    if not common.is_safe_segment(version) or any(c.isspace() for c in version):
        raise ReleaseError(f"version '{version}' must be a single safe path segment without spaces")
    if launcher_version is None and (launcher_win or launcher_linux):
        raise ReleaseError("--launcher-version is required with a launcher binary")
    if launcher_version is not None and not common.is_valid_launcher_version(launcher_version):
        raise ReleaseError(f"launcher version '{launcher_version}' must be a valid SemVer version (e.g. 1.0.0)")
    if launcher_min is not None and not isinstance(launcher_min, str):
        raise ReleaseError("launcher-min must be text")
    if published_at is not None and not common.PUBLISHED_AT_RE.fullmatch(published_at):
        raise ReleaseError("published-at must look like 2026-01-01T00:00:00Z")
    sevenzip_bin = None
    if archive:
        sevenzip_bin = common.find_sevenzip(sevenzip)
        if sevenzip_bin is None:
            raise ReleaseError("no 7z binary found (use --sevenzip PATH or --no-archive)")
    out = Path(out)
    final = out / version
    if final.exists():
        raise ReleaseError(f"{final} already exists; refusing to overwrite it")
    mods_root = Path(mods_root or os.environ.get("D2MOD_OUT_ROOT") or DEFAULT_MODS_ROOT)
    out.mkdir(parents=True, exist_ok=True)
    stage_root = Path(tempfile.mkdtemp(prefix=".stage-", dir=out))
    partial = Path(tempfile.mkdtemp(prefix=f".{version}.partial-", dir=out))
    try:
        stage_client = stage_root / "client"
        stage_client.mkdir()
        problems = []
        if client_zip is not None:
            _copy_client_zip(client_zip, stage_client, brand, problems)
        else:
            if not Path(client_dir).is_dir():
                raise ReleaseError(f"client directory {client_dir} does not exist")
            _copy_client_dir(Path(client_dir), stage_client, brand, problems)
        components = _stage_mods(brand, mods_root, list(mods), allow_incomplete, require_license, stage_client,
                                 problems, channel, include_dev_mods)
        if problems:
            raise ReleaseError("\n".join(dict.fromkeys(problems)))
        _stage_realm_ca(brand, realm_ca, stage_root)
        files, empty_dirs = _scan_stage(stage_client, brand, problems, channel)
        paths = {f["path"] for f in files}
        problems += [f"client input has no {p}" for p in (CLIENT_EXE, SERVER_EXE) if p not in paths]
        if problems:
            raise ReleaseError("\n".join(dict.fromkeys(problems)))
        meta = _client_metadata(stage_client, version, {
            "client_version": client_version, "client_revision": client_revision,
            "server_version": server_version, "server_revision": server_revision})
        _normalise_stage(stage_client)
        objects = partial / "objects"
        for entry in files:
            target = objects / entry["sha256"][:2] / entry["sha256"]
            if not target.exists():
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(stage_root / entry["path"], target)
        manifest = {
            "schemaVersion": common.SCHEMA_VERSION,
            "product": brand["productId"],
            "name": brand["displayName"],
            "version": version,
            "complete": not allow_incomplete,
        }
        if launcher_min:
            manifest["launcherMin"] = launcher_min
        manifest["objectsBase"] = "objects/"
        manifest["components"] = {
            "client": {"version": meta["client_version"], "revision": meta["client_revision"], "exe": CLIENT_EXE,
                       "platform": common.PLATFORM_WIN},
            "server": {"version": meta["server_version"], "revision": meta["server_revision"], "exe": SERVER_EXE},
            "mods": [{k: c[k] for k in ("id", "version", "dir")} for c in sorted(components, key=lambda c: c["id"])],
        }
        manifest["launch"] = {"rules": "d2r", "sharedStash": bool(shared_stash)}
        manifest["d2r"] = {"build": int(d2r_build), "version": str(d2r_version)}
        if empty_dirs:
            manifest["emptyDirs"] = empty_dirs
        if archive:
            name = f"{brand['archiveBase']}-{version}.7z"
            _run_sevenzip(sevenzip_bin, stage_root, partial / name)
            archive_file = partial / name
            manifest["archive"] = {"name": name, "path": f"releases/{version}/{name}",
                                   "size": archive_file.stat().st_size, "sha256": common.sha256_file(archive_file)}
        launcher = {}
        for platform, src, file_name, executable in (
                (common.PLATFORM_WIN, launcher_win, brand["exeBaseName"] + ".exe", False),
                (common.PLATFORM_LINUX, launcher_linux, brand["exeBaseName"], True)):
            if src:
                dest = partial / "launcher" / launcher_version / file_name
                _copy_launcher(src, dest, executable)
                launcher[platform] = {"version": launcher_version, "path": f"launcher/{launcher_version}/{file_name}",
                                      "size": dest.stat().st_size, "sha256": common.sha256_file(dest)}
        if launcher:
            manifest["launcher"] = launcher
        manifest["fileCount"] = len(files)
        manifest["totalSize"] = sum(f["size"] for f in files)
        manifest["files"] = files
        manifest_bytes = _write_json(partial / "release-manifest.json", manifest)
        channel_preview = {
            "schemaVersion": common.SCHEMA_VERSION,
            "product": brand["productId"],
            "version": version,
            "manifest": f"releases/{version}/release-manifest.json",
            "manifestSha256": common.sha256_bytes(manifest_bytes),
            "publishedAt": published_at or time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        }
        if launcher:
            channel_preview["launcher"] = launcher
        _write_json(partial / "channel-preview.json", channel_preview)
        _write_sha256sums(partial)
        os.chmod(partial, 0o755)
        os.rename(partial, final)
        for item in components:
            print(f"mod {item['id']} {item['version']} license={item['license'] or 'none'}")
        return final
    finally:
        shutil.rmtree(stage_root, ignore_errors=True)
        shutil.rmtree(partial, ignore_errors=True)


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--brand", required=True, type=Path, help="brand.json (schemaVersion 1)")
    parser.add_argument("--version", required=True, help="release version")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--client-zip", type=Path, help="client zip from package_playtest.py")
    source.add_argument("--client-dir", type=Path, help="client directory (dry runs, tests)")
    parser.add_argument("--mods-root", type=Path, help=f"mod packages root (default $D2MOD_OUT_ROOT or {DEFAULT_MODS_ROOT})")
    parser.add_argument("--mod", action="append", default=[], dest="mods", metavar="ID",
                        help="mod package id (repeatable; default: brand requiredMods + every dir with a mod.toml)")
    parser.add_argument("--launcher-win", type=Path, help="Windows launcher exe")
    parser.add_argument("--launcher-linux", type=Path, help="Linux launcher binary")
    parser.add_argument("--launcher-version", help="version folder for the launcher binaries")
    parser.add_argument("--launcher-min", help="oldest launcher version that may install this release")
    parser.add_argument("--no-archive", dest="archive", action="store_false", help="skip the 7z archive")
    parser.add_argument("--allow-incomplete", action="store_true",
                        help="write complete:false (installs only from a non-stable channel) and tolerate missing required mods")
    parser.add_argument("--require-license", action="store_true", help="refuse mods whose mod.toml has no license")
    parser.add_argument("--sevenzip", help="7z binary (default: 7z, 7zz, 7za or 7zr on PATH)")
    parser.add_argument("--shared-stash", action=argparse.BooleanOptionalAction, default=True,
                        help="manifest launch.sharedStash (default: on)")
    parser.add_argument("--d2r-build", type=int, default=95032, help="informational D2R build (default 95032)")
    parser.add_argument("--d2r-version", default="3.4", help="informational D2R version (default 3.4)")
    parser.add_argument("--client-version", help="client component version (default: client/BUILD.json zip_number)")
    parser.add_argument("--client-revision", help="client revision, 40 hex (default: client/BUILD.json client_tree)")
    parser.add_argument("--server-version", help="server component version (default: the client version)")
    parser.add_argument("--server-revision", help="server revision, 40 hex (default: client/BUILD.json d2_server)")
    parser.add_argument("--published-at", help="channel-preview publishedAt (default: now, UTC)")
    parser.add_argument("--channel", help="release channel (default: the brand's defaultChannel); stable never carries dev-only mods")
    parser.add_argument("--include-dev-mods", action="store_true",
                        help="also pack discovered dev-only mods (not on the stable channel)")
    parser.add_argument("--brand-out", type=Path, help="write the effective brand.json (with the --realm-* overrides) here")
    common.add_realm_arguments(parser)
    parser.add_argument("--out", required=True, type=Path, help="output root; the release lands in <out>/<version>/")
    return parser


def _refuse_brand_out_in_release(brand_out, release_dir):
    target, release = Path(brand_out).resolve(), Path(release_dir).resolve()
    if target == release or release in target.parents:
        raise ReleaseError(f"--brand-out {brand_out} lies inside the release folder {release_dir}")


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        brand = common.load_brand(args.brand)
        brand = common.apply_realm(brand, common.realm_overrides(args, existing_realm=brand.get("realm")))
        found = common.brand_problems(brand)
        if found:
            raise ReleaseError("brand: " + "; ".join(found))
        if args.brand_out is not None:
            _refuse_brand_out_in_release(args.brand_out, Path(args.out) / args.version)
        final = package_release(
            brand, args.version, args.out, client_zip=args.client_zip, client_dir=args.client_dir,
            mods_root=args.mods_root, mods=args.mods, launcher_win=args.launcher_win,
            launcher_linux=args.launcher_linux, launcher_version=args.launcher_version,
            launcher_min=args.launcher_min, archive=args.archive, allow_incomplete=args.allow_incomplete,
            require_license=args.require_license, sevenzip=args.sevenzip, shared_stash=args.shared_stash,
            d2r_build=args.d2r_build, d2r_version=args.d2r_version, published_at=args.published_at,
            client_version=args.client_version, client_revision=args.client_revision,
            server_version=args.server_version, server_revision=args.server_revision, channel=args.channel,
            include_dev_mods=args.include_dev_mods, realm_ca=args.realm_ca)
        if args.brand_out is not None:
            write_brand_file(args.brand_out, brand)
    except (ReleaseError, OSError) as error:
        for line in str(error).splitlines():
            print(f"package_release: {line}", file=sys.stderr)
        return 1
    print(f"package_release: wrote {final}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
