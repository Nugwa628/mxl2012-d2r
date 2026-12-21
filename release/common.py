"""Shared rules of the release package v2: brand validation, safe paths, forbidden content, hashing, 7z listing."""
import argparse
import base64
import binascii
import copy
import hashlib
import json
import math
import re
import shutil
import struct
import subprocess
import tempfile
import unicodedata
from pathlib import Path, PurePosixPath
from typing import NamedTuple

SCHEMA_VERSION = 3
BRAND_SCHEMA_VERSION = 1
FIXED_MTIME = 1767225600  # 2026-01-01T00:00:00Z
PLATFORM_WIN = "windows-x64"
PLATFORM_LINUX = "linux-x64"
SHA256_RE = re.compile(r"[0-9a-f]{64}")
REVISION_RE = re.compile(r"[0-9a-f]{40}")
PUBLISHED_AT_RE = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
LAUNCHER_VERSION_RE = re.compile(
    r"[vV]?(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
    r"(?:-(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def is_valid_launcher_version(value):
    return isinstance(value, str) and is_safe_segment(value) and bool(LAUNCHER_VERSION_RE.fullmatch(value))
DEVICE_NAMES = frozenset(
    ["con", "prn", "aux", "nul"] + [f"com{i}" for i in range(1, 10)] + [f"lpt{i}" for i in range(1, 10)]
)
PLAYER_DATA_DIRS = ("client/d2r-saves", "client/1.14d-saves")
PLAYER_DATA_FILES = ("client/mods/mods-state.json",)
BINARY_SUFFIXES = (".dll", ".exe", ".so", ".dylib")
LOADER_NAMES = ("openloader", "d2rloader")
STABLE_CHANNEL = "stable"
DEV_ONLY_SUFFIX = "-dev-menu"
REALM_CA_PATH = "client/realm/realm-ca.pem"
MAX_REALM_CA_BYTES = 1 << 20
MAX_SPKI_PINS = 4
PLAY_MODES = ("offline", "online")
REALM_KEYS = frozenset({"name", "host", "port", "rustGateway", "d2r", "quicOnly", "caCert", "spkiPins", "defaultMode"})
CERT_SUFFIXES = (".pem", ".crt", ".cer")
KEY_SUFFIXES = (".key", ".p12", ".pfx", ".p8")
PRIVATE_KEY_RE = re.compile(rb"-----BEGIN [A-Z0-9 ]{0,64}PRIVATE KEY-----", re.IGNORECASE)
PRIVATE_KEY_OVERLAP = 128  # at least the longest PRIVATE_KEY_RE match (91 bytes)
CLIENT_JSON = "client.json"
ASSET_LOCK = "assets.lock.json"
MAX_CLIENT_JSON_BYTES = 1 << 20
MAX_SPRITE_BYTES = 16 << 20
MAX_LOGIN_DIM = 4096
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


# ---------------------------------------------------------------- dev-only mods

def is_dev_only_mod(mod_id):
    """True for the dev menu mod and any `<id>-dev-menu` mod (case-insensitive); these never ship in a stable release."""
    low = str(mod_id).lower()
    return low == "dev-menu" or low.endswith(DEV_ONLY_SUFFIX)


def dev_only_path(path):
    """The dev-only mod id when `path` is `client/mods/<id>` or below it, else None (client and mods match any case)."""
    parts = str(path).split("/")
    if len(parts) >= 3 and parts[0].lower() == "client" and parts[1].lower() == "mods" and is_dev_only_mod(parts[2]):
        return parts[2]
    return None


# ---------------------------------------------------------------- realm (port of launcher-core BrandRealm)

def is_realm_host(host):
    """An RFC 1123 host name (labels of letters, digits and inner hyphens) or a dotted IPv4 address without leading zeros."""
    if not isinstance(host, str) or not host or len(host.encode("utf-8")) > 253:
        return False
    if all(c in "0123456789." for c in host):
        octets = host.split(".")
        return len(octets) == 4 and all(
            0 < len(o) <= 3 and (o == "0" or not o.startswith("0")) and int(o) <= 255 for o in octets)
    return all(
        1 <= len(label) <= 63 and not label.startswith("-") and not label.endswith("-")
        and all(c in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-" for c in label)
        for label in host.split("."))


def _realm_shape_problems(realm):
    problems = [f"realm has an unknown field '{k}'" for k in sorted(set(realm) - REALM_KEYS)]
    if not isinstance(realm.get("name", ""), str):
        problems.append("realm.name must be text")
    if "host" not in realm:
        problems.append("realm.host is required")
    elif not isinstance(realm["host"], str):
        problems.append("realm.host must be text")
    port = realm.get("port")
    if port is not None and not (type(port) is int and 1 <= port <= 65535):
        problems.append("realm.port must be 1-65535")
    for key in ("rustGateway", "d2r", "quicOnly"):
        if not isinstance(realm.get(key, False), bool):
            problems.append(f"realm.{key} must be true or false")
    if realm.get("caCert") is not None and not isinstance(realm["caCert"], str):
        problems.append("realm.caCert must be text")
    pins = realm.get("spkiPins", [])
    if not isinstance(pins, list):
        problems.append("realm.spkiPins must be a list")
    elif not all(isinstance(p, str) for p in pins):
        problems.append("realm.spkiPins entries must be text")
    if realm.get("defaultMode", PLAY_MODES[0]) not in PLAY_MODES:
        problems.append('realm.defaultMode must be "offline" or "online"')
    return problems


def _sidecar_ca_problem(path):
    """The client's rules for a mod sidecar `caCert`: a .pem/.crt path confined to the mod folder."""
    if not path.lower().endswith((".pem", ".crt")):
        return f"realm.caCert '{path}' must be a .pem or .crt file"
    segments = path.split("/")
    if any(c in path for c in "\\:") or any(is_control(c) for c in path) or path.startswith("/") \
            or any(s in ("", ".", "..") for s in segments):
        return f"realm.caCert '{path}' must be a relative path inside the mod folder (no '..', no absolute path)"
    return None


def realm_problems(realm, sidecar=False):
    """Every violation of the launcher's `BrandRealm` serde shape and `validate` (same messages); empty means valid.

    `sidecar=True` applies the client's `client.json` rules instead, which differ only in the `caCert` path check."""
    if not isinstance(realm, dict):
        return ["realm must be a JSON object"]
    problems = _realm_shape_problems(realm)
    if problems:
        return problems
    rust_gateway, d2r = realm.get("rustGateway", True), realm.get("d2r", True)
    quic_only, ca_cert, pins = realm.get("quicOnly", False), realm.get("caCert"), realm.get("spkiPins", [])
    if any(is_control(c) for c in realm.get("name", "")):
        problems.append("realm.name must not contain control characters")
    if not is_realm_host(realm["host"]):
        problems.append(f"realm.host '{realm['host']}' must be a DNS name or IPv4 address without port or scheme")
    if d2r and not rust_gateway:
        problems.append("realm.d2r requires realm.rustGateway")
    if ca_cert is not None and sidecar:
        message = _sidecar_ca_problem(ca_cert)
        if message:
            problems.append(message)
    elif ca_cert is not None and (not _is_asset_path(ca_cert) or not ca_cert.lower().endswith((".pem", ".crt"))):
        problems.append(f"realm.caCert '{ca_cert}' must be a safe relative path to a .pem or .crt file")
    if quic_only and ca_cert is None:
        problems.append("realm.quicOnly requires realm.caCert (the client fails closed without a realm CA root)")
    if not quic_only and (ca_cert is not None or pins):
        problems.append("realm.caCert and realm.spkiPins only apply with realm.quicOnly")
    if len(pins) > MAX_SPKI_PINS:
        problems.append(f"realm.spkiPins allows at most {MAX_SPKI_PINS} pins")
    for index, pin in enumerate(pins):
        if not is_sha256_hex(pin):
            problems.append(f"realm.spkiPins entry '{pin}' must be 64 lower-case hex characters")
        elif pin in pins[:index]:
            problems.append(f"realm.spkiPins entry '{pin}' is listed twice")
    return problems


def apply_realm(brand, overrides):
    """A deep copy of `brand` with the non-None `overrides` (camelCase realm keys) merged into its realm section."""
    result = copy.deepcopy(brand)
    effective = {k: v for k, v in (overrides or {}).items() if v is not None}
    if not effective:
        return result
    if result.get("realm") is None and "host" not in effective:
        raise ReleaseError("--realm-host is required to add a realm")
    realm = dict(result.get("realm") or {})
    realm.update(copy.deepcopy(effective))
    result["realm"] = realm
    return result


def add_realm_arguments(parser):
    """Adds the --realm-* flags; every one defaults to None so only given flags override the brand's realm."""
    group = parser.add_argument_group("realm", "override or add the brand's online realm section")
    group.add_argument("--realm-name", default=None, help="realm label shown in the launcher")
    group.add_argument("--realm-host", default=None, help="realm DNS name or IPv4 address, no port or scheme")
    group.add_argument("--realm-port", type=int, default=None, help="realm port, 1-65535")
    group.add_argument("--realm-rust-gateway", action=argparse.BooleanOptionalAction, default=None,
                       help="the realm speaks the Rust gateway protocol")
    group.add_argument("--realm-d2r", action=argparse.BooleanOptionalAction, default=None,
                       help="the realm runs D2R rules (needs the Rust gateway)")
    group.add_argument("--realm-quic-only", action=argparse.BooleanOptionalAction, default=None,
                       help="never fall back to TCP (needs --realm-ca)")
    group.add_argument("--realm-ca", type=Path, default=None, help="realm CA root PEM file to ship in the client")
    group.add_argument("--realm-spki-pin", action="append", default=None, dest="realm_spki_pins",
                       help="SHA-256 of the gateway leaf SPKI, 64 lower-case hex; repeat to replace the brand's pins")
    group.add_argument("--realm-default-mode", choices=PLAY_MODES, default=None,
                       help="play mode used until the player picks one")


def realm_overrides(args, existing_realm=None):
    """The camelCase realm keys the parsed --realm-* flags set; flags left unset add nothing.

    `--realm-ca` maps to the brand's own caCert path (else REALM_CA_PATH); callers read `args.realm_ca` for the source file."""
    given = {
        "name": getattr(args, "realm_name", None),
        "host": getattr(args, "realm_host", None),
        "port": getattr(args, "realm_port", None),
        "rustGateway": getattr(args, "realm_rust_gateway", None),
        "d2r": getattr(args, "realm_d2r", None),
        "quicOnly": getattr(args, "realm_quic_only", None),
        "defaultMode": getattr(args, "realm_default_mode", None),
    }
    overrides = {key: value for key, value in given.items() if value is not None}
    pins = getattr(args, "realm_spki_pins", None)
    if pins is not None:
        overrides["spkiPins"] = list(pins)
    if getattr(args, "realm_ca", None) is not None:
        current = existing_realm.get("caCert") if isinstance(existing_realm, dict) else None
        overrides["caCert"] = current or REALM_CA_PATH
    return overrides


# ---------------------------------------------------------------- PEM certificates and private keys

_PEM_BEGIN_RE = re.compile(r"-----BEGIN ([^-]*)-----")
_PEM_END_RE = re.compile(r"-----END ([^-]*)-----")


def pem_certificate_problems(data, label="certificate"):
    """Why `data` is not a PEM bundle of CERTIFICATE blocks only (a private key is reported first); empty means valid."""
    problems = []
    if PRIVATE_KEY_RE.search(data):
        problems.append(f"{label} holds a private key")
    if len(data) > MAX_REALM_CA_BYTES:
        problems.append(f"{label} is {len(data)} bytes, over the {MAX_REALM_CA_BYTES} byte limit")
        return problems
    try:
        text = data.decode("ascii")
    except UnicodeDecodeError:
        problems.append(f"{label} is not ASCII text")
        return problems
    blocks, current, body = 0, None, []
    for raw in text.splitlines():
        line = raw.strip()
        begin, end = _PEM_BEGIN_RE.fullmatch(line), _PEM_END_RE.fullmatch(line)
        if begin:
            if current is not None:
                problems.append(f"{label} has a BEGIN inside an unclosed block")
            if begin.group(1) != "CERTIFICATE":
                problems.append(f"{label} has a '{begin.group(1)}' block, only CERTIFICATE is allowed")
            current, body = begin.group(1), []
        elif end:
            if current is None:
                problems.append(f"{label} has an END without a BEGIN")
            else:
                if end.group(1) != current:
                    problems.append(f"{label} block '{current}' ends with '{end.group(1)}'")
                blocks += 1
                problem = _pem_body_problem("".join("".join(body).split()))
                if problem:
                    problems.append(f"{label} block {blocks}: {problem}")
            current, body = None, []
        elif current is not None:
            body.append(line)
        elif line:
            problems.append(f"{label} has text outside a PEM block")
    if current is not None:
        problems.append(f"{label} has an unclosed '{current}' block")
    if not blocks and not problems:
        problems.append(f"{label} holds no PEM certificate block")
    return list(dict.fromkeys(problems))


def _pem_body_problem(body):
    try:
        der = base64.b64decode(body, validate=True)
    except (binascii.Error, ValueError):
        return "body is not valid base64"
    if not der:
        return "body is empty"
    reason = _x509_problem(der)
    return f"body is not a valid X.509 certificate: {reason}" if reason else None


_DER_MAX_DEPTH = 16
_SEQUENCE, _INTEGER, _BIT_STRING, _OID = 0x30, 0x02, 0x03, 0x06


class _DerError(Exception):
    pass


def _der_tlv(data, pos, end):
    """The (tag, content start, content end) of the DER element at `pos`, within `end`; canonical lengths only."""
    if pos + 2 > end:
        raise _DerError("truncated element")
    tag, first = data[pos], data[pos + 1]
    if tag & 0x1F == 0x1F:
        raise _DerError("high tag numbers are not used in certificates")
    pos += 2
    if first < 0x80:
        length = first
    else:
        count = first & 0x7F
        if not 1 <= count <= 4 or pos + count > end:
            raise _DerError("bad length encoding")
        if data[pos] == 0:
            raise _DerError("non-canonical length")
        length = int.from_bytes(data[pos:pos + count], "big")
        if length < 0x80:
            raise _DerError("non-canonical length")
        pos += count
    if pos + length > end:
        raise _DerError("element runs past its parent")
    return tag, pos, pos + length


def _der_children(data, start, end):
    items = []
    while start < end:
        tag, content, stop = _der_tlv(data, start, end)
        items.append((tag, content, stop))
        start = stop
    return items


def _der_check_tree(data, start, end, depth=0):
    """Every constructed element below `start..end` splits exactly into valid TLVs."""
    if depth > _DER_MAX_DEPTH:
        raise _DerError("nested too deeply")
    for tag, content, stop in _der_children(data, start, end):
        if tag & 0x20:
            _der_check_tree(data, content, stop, depth + 1)


def _der_expect(item, tag, what):
    if item[0] != tag:
        raise _DerError(f"{what} has tag 0x{item[0]:02x}, expected 0x{tag:02x}")
    return item


def _der_integer(data, item, what):
    _, start, stop = _der_expect(item, _INTEGER, what)
    if stop == start:
        raise _DerError(f"{what} is empty")
    if stop - start > 1 and ((data[start] == 0 and data[start + 1] < 0x80) or (data[start] == 0xFF and data[start + 1] >= 0x80)):
        raise _DerError(f"{what} is not minimally encoded")
    return data[start:stop]


def _der_algorithm(data, item, what):
    _, start, stop = _der_expect(item, _SEQUENCE, what)
    parts = _der_children(data, start, stop)
    if not 1 <= len(parts) <= 2:
        raise _DerError(f"{what} must hold an OID and optional parameters")
    _, oid_start, oid_stop = _der_expect(parts[0], _OID, f"{what} algorithm")
    if oid_stop == oid_start or data[oid_stop - 1] & 0x80:
        raise _DerError(f"{what} has a bad OID")


def _der_bit_string(data, item, what):
    _, start, stop = _der_expect(item, _BIT_STRING, what)
    if stop == start or data[start] > 7 or (stop - start == 1 and data[start] != 0):
        raise _DerError(f"{what} has bad unused bits")


def _der_tbs(data, tbs):
    items = _der_children(data, tbs[1], tbs[2])
    if items and items[0][0] == 0xA0:
        inner = _der_children(data, items[0][1], items[0][2])
        if len(inner) != 1 or _der_integer(data, inner[0], "version") not in (b"\x00", b"\x01", b"\x02"):
            raise _DerError("version must be one INTEGER 0, 1 or 2")
        items = items[1:]
    if len(items) < 6:
        raise _DerError("tbsCertificate is missing fields")
    serial, signature, issuer, validity, subject, spki, *optional = items
    _der_integer(data, serial, "serialNumber")
    _der_algorithm(data, signature, "signature")
    _der_expect(issuer, _SEQUENCE, "issuer")
    _, times_start, times_stop = _der_expect(validity, _SEQUENCE, "validity")
    times = _der_children(data, times_start, times_stop)
    if len(times) != 2 or any(t[0] not in (0x17, 0x18) or t[1] == t[2] for t in times):
        raise _DerError("validity must hold two non-empty UTCTime or GeneralizedTime values")
    _der_expect(subject, _SEQUENCE, "subject")
    _, key_start, key_stop = _der_expect(spki, _SEQUENCE, "subjectPublicKeyInfo")
    key = _der_children(data, key_start, key_stop)
    if len(key) != 2:
        raise _DerError("subjectPublicKeyInfo must hold an algorithm and a key")
    _der_algorithm(data, key[0], "subjectPublicKeyInfo algorithm")
    _der_bit_string(data, key[1], "subjectPublicKey")
    tags = [item[0] for item in optional]
    if any(t not in (0x81, 0x82, 0xA3) for t in tags) or tags != sorted(set(tags)):
        raise _DerError("tbsCertificate has unexpected or misordered trailing fields")


def _x509_problem(der):
    """Why `der` is not an RFC 5280 `Certificate` (structure only, no signature or time checks), or None."""
    try:
        if der[0] != _SEQUENCE:
            raise _DerError("not a SEQUENCE")
        _, start, stop = _der_tlv(der, 0, len(der))
        if stop != len(der):
            raise _DerError("trailing bytes after the certificate")
        _der_check_tree(der, start, stop)
        outer = _der_children(der, start, stop)
        if len(outer) != 3:
            raise _DerError("a certificate holds exactly tbsCertificate, signatureAlgorithm and signatureValue")
        _der_tbs(der, _der_expect(outer[0], _SEQUENCE, "tbsCertificate"))
        _der_algorithm(der, outer[1], "signatureAlgorithm")
        _der_bit_string(der, outer[2], "signatureValue")
    except _DerError as error:
        return str(error)
    return None


def sha256_and_private_key(path):
    """(sha256 hex, whether a PEM private key header occurs) from one chunked read; a header split across chunks is found."""
    digest, found, tail = hashlib.sha256(), False, b""
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
            found = found or PRIVATE_KEY_RE.search(tail + chunk) is not None
            tail = chunk[-PRIVATE_KEY_OVERLAP:]
    return digest.hexdigest(), found


# ---------------------------------------------------------------- SpA1 sprites (port of d2r-assets sprite.rs)

SPA1_HEADER = struct.Struct("<4sHHIIIIIIII")
SPA1_BC1_VERSIONS = (57, 58)
SPA1_BC3_VERSIONS = (61, 62)


def spa1_header(data):
    """(header dict, None) for a readable SpA1 sprite, or (None, error text); mirrors `sprite::header` including its leniency."""
    if len(data) < SPA1_HEADER.size:
        return None, f"sprite: {len(data)} bytes, header needs {SPA1_HEADER.size}"
    magic, version, frame_width, strip_width, height, _, frames, _, _, data_bytes, _ = SPA1_HEADER.unpack_from(data)
    if magic != b"SpA1":
        return None, f"sprite: magic {magic.hex()} is not SpA1"
    if version in SPA1_BC1_VERSIONS or version in SPA1_BC3_VERSIONS:
        block = 16 if version in SPA1_BC3_VERSIONS else 8
        need = ((strip_width + 3) // 4) * ((height + 3) // 4) * block
    else:
        need = strip_width * height * 4
    stride = strip_width // max(frames, 1)
    if frames == 0 or frame_width == 0 or frame_width > stride or len(data) < SPA1_HEADER.size + need:
        return None, f"sprite: inconsistent header for {len(data)} bytes"
    return {"version": version, "frame_width": frame_width, "strip_width": strip_width, "height": height,
            "frames": frames, "data_bytes": data_bytes, "stride": stride}, None


# ---------------------------------------------------------------- client.json (port of d2r-client login_brand + online_preset)

_SIDECAR_KEYS = frozenset({"schemaVersion", "login", "realm"})
_LOGIN_KEYS = ("backdrop", "logo", "panel", "serviceName", "title", "instructions")
_BACKDROP_KEYS = ("sprite", "frame", "fit")
_LOGO_KEYS = ("sprite", "frame", "anchor", "pivot", "offset", "scale")
_BACKDROP_FITS = ("cover", "contain", "stretch")


def _reject_duplicate_keys(pairs):
    seen = set()
    for key, _ in pairs:
        if key in seen:
            raise ValueError(f"duplicate JSON key '{key}'")
        seen.add(key)
    return dict(pairs)


def _reject_constant(name):
    raise ValueError(f"non-finite number {name}")


def _is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _as_f32(value):
    """The JSON number as the IEEE-754 single the client reads, or None when it is no number or not finite as one."""
    if not _is_number(value):
        return None
    try:
        single = struct.unpack("<f", struct.pack("<f", float(value)))[0]
    except (OverflowError, struct.error):
        return None
    return single if math.isfinite(single) else None


def _sprite_path_problem(rel):
    if not isinstance(rel, str) or not rel or "\\" in rel or "\0" in rel:
        return f"sprite path {rel!r} is not a relative path with forward slashes"
    segments = rel.split("/")
    if rel.startswith("/") or any(s in ("", ".", "..") for s in segments):
        return f"sprite path {rel!r} must be relative with no `..`, `.` or root"
    if not all(is_safe_segment(s) for s in segments):
        return f"sprite path {rel!r} has an unsafe segment"
    suffix = PurePosixPath(rel).suffix.lower()
    if suffix == ".png":
        return f"sprite path {rel!r}: PNG is not supported, ship a SpA1 .sprite"
    if suffix != ".sprite":
        return f"sprite path {rel!r} must end in .sprite"
    return None


def _layer_problems(layer, what, allowed, sprites, name):
    """Checks one login layer object; records (sprite path, frame) in `sprites[name]` when it is valid."""
    if not isinstance(layer, dict):
        return [f"{what} must be an object"]
    problems = [f"{what}: unknown key {k!r} (allowed: {', '.join(allowed)})" for k in sorted(set(layer) - set(allowed))]
    rel = layer.get("sprite")
    if not isinstance(rel, str):
        problems.append(f"{what}.sprite must be a string")
    else:
        message = _sprite_path_problem(rel)
        if message:
            problems.append(f"{what}: {message}")
    frame = layer.get("frame", 0)
    if type(frame) is not int or not 0 <= frame <= 0xFFFFFFFF:
        problems.append(f"{what}.frame must be a non-negative integer")
    if name == "backdrop" and "fit" in layer and layer["fit"] not in _BACKDROP_FITS:
        problems.append(f'{what}.fit must be "cover", "contain" or "stretch", not {json.dumps(layer["fit"])}')
    if name == "logo":
        for key in ("anchor", "pivot", "offset"):
            value = layer.get(key, [0.0, 0.0])
            if not (isinstance(value, list) and len(value) == 2 and all(_as_f32(v) is not None for v in value)):
                problems.append(f"{what}.{key} must be an array of two finite numbers")
        if "scale" in layer and not ((_as_f32(layer["scale"]) or 0.0) > 0.0):
            problems.append(f"{what}.scale must be a positive finite number")
    if not problems:
        sprites[name] = (rel, frame)
    return problems


def client_json_problems(data):
    """(problems, sprites) for a mod's `client.json`; `sprites` maps backdrop/logo to the valid (relative path, frame)."""
    sprites = {}
    if len(data) > MAX_CLIENT_JSON_BYTES:
        return [f"{CLIENT_JSON} is {len(data)} bytes, over the {MAX_CLIENT_JSON_BYTES} byte limit"], sprites
    try:
        root = json.loads(data.decode("utf-8"), object_pairs_hook=_reject_duplicate_keys, parse_constant=_reject_constant)
    except (UnicodeDecodeError, ValueError) as error:
        return [f"{CLIENT_JSON} is not valid JSON: {error}"], sprites
    except RecursionError:
        return [f"{CLIENT_JSON} is not valid JSON: nested too deeply"], sprites
    if not isinstance(root, dict):
        return [f"{CLIENT_JSON} must be an object"], sprites
    problems = [f"{CLIENT_JSON}: unknown key '{k}'" for k in sorted(set(root) - _SIDECAR_KEYS)]
    version = root.get("schemaVersion", 1)
    if type(version) is not int or version != 1:
        problems.append(f"{CLIENT_JSON}: schemaVersion must be 1, found {json.dumps(version)}")
    if root.get("realm") is not None:
        problems += realm_problems(root["realm"], sidecar=True)
    if "login" not in root:
        return problems, sprites
    login = root["login"]
    if not isinstance(login, dict):
        return problems + ["login must be an object"], sprites
    problems += [f"login: unknown key {k!r} (allowed: {', '.join(_LOGIN_KEYS)})" for k in sorted(set(login) - set(_LOGIN_KEYS))]
    for name, allowed in (("backdrop", _BACKDROP_KEYS), ("logo", _LOGO_KEYS)):
        if name in login:
            problems += _layer_problems(login[name], f"login.{name}", allowed, sprites, name)
    if "panel" in login and not isinstance(login["panel"], bool):
        problems.append("login.panel must be a boolean")
    for key in ("serviceName", "title", "instructions"):
        if key in login:
            if not isinstance(login[key], str):
                problems.append(f"login.{key} must be a string")
            elif not login[key].strip():
                problems.append(f"login.{key} must not be empty")
    return problems, sprites


# ---------------------------------------------------------------- assets.lock.json

_ASSET_LOCK_KEYS = {"schemaVersion", "set", "counts", "files"}
_ASSET_FILE_KEYS = {"path", "sha256", "size"}
_ASSET_SET_RE = re.compile(r"[a-z0-9-]{1,64}")


def _is_count(value):
    return type(value) is int and value >= 0


def asset_lock_problems(lock):
    """Every violation of the `assets.lock.json` shape; empty means valid."""
    if not isinstance(lock, dict):
        return [f"{ASSET_LOCK} must be a JSON object"]
    if set(lock) != _ASSET_LOCK_KEYS:
        return [f"{ASSET_LOCK} must hold exactly schemaVersion, set, counts and files"]
    problems = []
    if type(lock["schemaVersion"]) is not int or lock["schemaVersion"] != 1:
        problems.append(f"{ASSET_LOCK}: schemaVersion must be 1")
    if not isinstance(lock["set"], str) or _ASSET_SET_RE.fullmatch(lock["set"]) is None:
        problems.append(f"{ASSET_LOCK}: set must match [a-z0-9-]{{1,64}}")
    counts = lock["counts"]
    if not isinstance(counts, dict) or not all(isinstance(k, str) and k and _is_count(v) for k, v in counts.items()):
        problems.append(f"{ASSET_LOCK}: counts must map non-empty names to non-negative integers")
    files = lock["files"]
    if not isinstance(files, list) or not files:
        return problems + [f"{ASSET_LOCK}: files must be a non-empty list"]
    paths, seen = [], {}
    for entry in files:
        if not isinstance(entry, dict) or set(entry) != _ASSET_FILE_KEYS:
            problems.append(f"{ASSET_LOCK}: every file entry must hold exactly path, sha256 and size")
            continue
        path = entry["path"]
        if not _is_asset_path(path):
            problems.append(f"{ASSET_LOCK}: path {path!r} must be a safe relative /-separated path")
        else:
            paths.append(path)
            clash = seen.setdefault(path.lower(), path)
            if clash != path:
                problems.append(f"{ASSET_LOCK}: '{path}' and '{clash}' differ only by case")
        if not is_sha256_hex(entry["sha256"]):
            problems.append(f"{ASSET_LOCK}: sha256 of {path!r} must be 64 lower-case hex characters")
        if not _is_count(entry["size"]):
            problems.append(f"{ASSET_LOCK}: size of {path!r} must be a non-negative integer")
    if paths != sorted(paths):
        problems.append(f"{ASSET_LOCK}: files must be sorted by path")
    if len(set(paths)) != len(paths):
        problems.append(f"{ASSET_LOCK}: files hold a path twice")
    return problems


# ---------------------------------------------------------------- brand (port of launcher-core brand.rs)

_BRAND_KEYS = {
    "schemaVersion", "productId", "displayName", "launcherName", "exeBaseName", "userAgent", "site", "backupSites",
    "siteMoves", "defaultChannel", "channels", "dataFolder", "installFolder", "archiveBase", "requiredMods",
    "playerData", "allowedDlls", "protectedPaths", "links", "footerCredit", "assets", "realm",
}
_BRAND_REQUIRED = _BRAND_KEYS - {"backupSites", "siteMoves", "requiredMods", "playerData", "allowedDlls",
                                 "protectedPaths", "links", "footerCredit", "assets", "realm"}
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
    if brand.get("realm") is not None:
        problems += realm_problems(brand["realm"])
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
