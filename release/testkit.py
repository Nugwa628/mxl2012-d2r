"""Shared fixtures for the release package tests (synthetic brand, client directories and mod packages)."""
import atexit
import base64
import contextlib
import copy
import io
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import common  # noqa: E402
import package_release  # noqa: E402
import verify_package  # noqa: E402

DLL_BYTES = b"pinned-runtime-dll"
BRAND = {
    "schemaVersion": 1,
    "productId": "test-mod",
    "displayName": "Test Mod",
    "launcherName": "Test Mod Launcher",
    "exeBaseName": "Test-Mod-Launcher",
    "userAgent": "Test-Mod-Launcher",
    "site": "https://example.invalid/test-mod/",
    "backupSites": [],
    "siteMoves": [],
    "defaultChannel": "stable",
    "channels": ["stable", "test"],
    "dataFolder": "test-mod-launcher",
    "installFolder": "Test Mod",
    "archiveBase": "test-mod",
    "requiredMods": ["test-mod"],
    "playerData": [],
    "allowedDlls": [{"path": "client/dxcompiler.dll", "sha256": common.sha256_bytes(DLL_BYTES)}],
    "protectedPaths": [],
    "links": {"homepage": "", "issues": "", "source": ""},
}
DEV_MOD = "test-mod-dev-menu"
REALM = {
    "name": "Test Realm",
    "host": "realm.example.invalid",
    "port": 6112,
    "rustGateway": True,
    "d2r": True,
    "quicOnly": True,
    "caCert": common.REALM_CA_PATH,
    "spkiPins": ["3" * 64],
    "defaultMode": "offline",
}
LOGIN_JSON = {
    "schemaVersion": 1,
    "login": {
        "serviceName": "Median XL Online",
        "backdrop": {"sprite": "assets/backdrop.sprite", "frame": 0, "fit": "cover"},
        "logo": {"sprite": "assets/logo.sprite", "frame": 0, "anchor": [0.5, 0.0], "pivot": [0.5, 0.0],
                 "offset": [0.0, 34.0], "scale": 1.08},
    },
}


def pem_text(label, der):
    body = base64.b64encode(der).decode("ascii")
    lines = [body[i:i + 64] for i in range(0, len(body), 64)]
    return "\n".join([f"-----BEGIN {label}-----", *lines, f"-----END {label}-----"]) + "\n"


CERT_PEM = (  # ephemeral self-signed EC P-256 test certificate, key discarded
    b"-----BEGIN CERTIFICATE-----\n"
    b"MIIBlzCCAT2gAwIBAgIUJ6xOpTRUrY6SXCVqQrFmRDGgbb8wCgYIKoZIzj0EAwIw\n"
    b"IDEeMBwGA1UEAwwVcmVhbG0uZXhhbXBsZS5pbnZhbGlkMCAXDTI2MTIyMTAzNDcz\n"
    b"MFoYDzIxMjYxMTI3MDM0NzMwWjAgMR4wHAYDVQQDDBVyZWFsbS5leGFtcGxlLmlu\n"
    b"dmFsaWQwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAQdpYEkG4VBz/am+HjlOA8r\n"
    b"5XtCnzGBFTaWDu1E9M/3WRkIAk7VtaQvEKNZjkqTZxOEKgv3M7uR2akMaxPilVIU\n"
    b"o1MwUTAdBgNVHQ4EFgQUYQZ2J9QjSu4o7ZTujGeAOEJ6lGEwHwYDVR0jBBgwFoAU\n"
    b"YQZ2J9QjSu4o7ZTujGeAOEJ6lGEwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQD\n"
    b"AgNIADBFAiB5CtRByelYdu7M3Jc+ciKbMzfRoWCmSFbRHLhL83dubwIhALCAzOtH\n"
    b"bK7NKwhoEZG6aahv91SVLK8WkwOujFS464Vo\n"
    b"-----END CERTIFICATE-----\n"
)
RSA_CERT_PEM = (  # ephemeral self-signed RSA-2048 test certificate, key discarded
    b"-----BEGIN CERTIFICATE-----\n"
    b"MIIDIzCCAgugAwIBAgIUGFhhu/0Z3ee00I1J6VWNARWLdr0wDQYJKoZIhvcNAQEL\n"
    b"BQAwIDEeMBwGA1UEAwwVcmVhbG0uZXhhbXBsZS5pbnZhbGlkMCAXDTI2MTIyMTAz\n"
    b"NDczMFoYDzIxMjYxMTI3MDM0NzMwWjAgMR4wHAYDVQQDDBVyZWFsbS5leGFtcGxl\n"
    b"LmludmFsaWQwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQC9R9wDgPD5\n"
    b"0gqzaBMSMZs+Zo6xiLZMqKpmbKlIC9+K1GWmySxWRjSQv42mM0h1i4BczMbnsrL4\n"
    b"zRocdpw9znbLgX8yDq0GmpX75PxSkX4oQoudd1drOA66ZwW3qrraJrsKeHWE8QsF\n"
    b"BPeRAyNCp7Hmt1s3iZWwmZaeA3PX2rFhaCvBSSW89/xRDbJq19L5sOllyHcg+2Zy\n"
    b"QvWLacowx6RZp5DMzk85LXT6ZkLRR/vnaiF1SOqiezm6J0qYAtEPSMi4S1FEdMZC\n"
    b"z9NsP69VAhWM0nAMbL9lxdK5oBuTMeuaybHjetQBb7YYHbPMa8Ajlhfpdq2bUXmT\n"
    b"MzqH/JwgbcJbAgMBAAGjUzBRMB0GA1UdDgQWBBQOlCfvE8QkVVZ/vJyvOYpB4Dkg\n"
    b"UTAfBgNVHSMEGDAWgBQOlCfvE8QkVVZ/vJyvOYpB4DkgUTAPBgNVHRMBAf8EBTAD\n"
    b"AQH/MA0GCSqGSIb3DQEBCwUAA4IBAQB2tppcZG4OQ+HgC6GQ6V2MN47FCrsLZxsd\n"
    b"FVZvtU00y8QUfOibqQavjEjaiueTn6BpKM5Q9Ktpwv/e7Ow0xG+axHb1zesFJOht\n"
    b"T2MZugMx7V+oxMus9BVfZkX9/ja81BNzWwNzJ1nzVQ6UZHwujfyrhSAYi+7EkUzU\n"
    b"qGCr8xlL40y6rZhMuuTweSDD0jZoJJTDNkILrP60ffoEbCk7TiXRDxlvsvxS58ax\n"
    b"6LI/kNy4keKMen5bjGT+EYQxUTF+KWaZyyoNb1vUny5NGU7LguZC+TOOXN8icmGe\n"
    b"hr+RQcbV3od5Sk2mAGxzyTDdtnptjJ2Nr5WxS3jrsN53LV3KUGaQ\n"
    b"-----END CERTIFICATE-----\n"
)


def private_key_pem(kind=""):
    """A synthetic private key block (`kind` such as "RSA " or "EC "); the marker is built so no source line holds it."""
    return pem_text(kind + "PRIVATE" + " KEY", b"\x30\x0c" + b"synthetic-key").encode("ascii")


def spa1_bytes(width, height, version=31, frames=1):
    """A valid SpA1 sprite: a 40-byte header, then an RGBA8 strip (BC1 for versions 57/58, BC3 for 61/62 as 4x4 blocks)."""
    if version in common.SPA1_BC1_VERSIONS or version in common.SPA1_BC3_VERSIONS:
        block = 16 if version in common.SPA1_BC3_VERSIONS else 8
        size = ((width + 3) // 4) * ((height + 3) // 4) * block
    else:
        size = width * height * 4
    header = common.SPA1_HEADER.pack(b"SpA1", version, width // frames, width, height, 0, frames, 0, 0, size, 4)
    return header + b"\x80" * size


SEVENZIP = common.find_sevenzip()
NEEDS_7Z = unittest.skipIf(SEVENZIP is None, "no 7z binary found")


def _drop_bytecode():
    shutil.rmtree(HERE / "__pycache__", ignore_errors=True)  # the interpreter writes test-module bytecode before this file loads


atexit.register(_drop_bytecode)


def make_brand(**overrides):
    brand = copy.deepcopy(BRAND)
    brand.update(overrides)
    return brand


def write_files(root, files):
    for rel, data in files.items():
        path = Path(root) / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data if isinstance(data, bytes) else data.encode())


def mod_toml(mod_id, version="1.0.0", license_text="MIT"):
    lines = [f'id = "{mod_id}"', f'version = "{version}"']
    if license_text:
        lines.append(f'license = "{license_text}"')
    return "\n".join(lines) + "\n"


def make_client(root, extra=None, dll=True):
    files = {"d2r-client.exe": b"client", "d2-server.exe": b"server", "licenses/LICENSE": b"text"}
    if dll:
        files["dxcompiler.dll"] = DLL_BYTES
    files.update(extra or {})
    write_files(root, files)
    return Path(root)


def make_mod(mods_root, mod_id, version="1.0.0", license_text="MIT", extra=None, toml=None):
    files = {"mod.toml": toml if toml is not None else mod_toml(mod_id, version, license_text)}
    files.update(extra or {})
    write_files(Path(mods_root) / mod_id, files)


class Workspace(unittest.TestCase):
    """A fresh temp folder with a client dir, a mods root and the default brand per test."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="release-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.client = make_client(self.tmp / "client")
        self.mods = self.tmp / "mods"
        make_mod(self.mods, "test-mod", extra={"data/table.txt": "rows", "data/empty/.keep": b""})
        (self.mods / "test-mod" / "data" / "empty" / ".keep").unlink()
        self.brand = make_brand()
        self.brand_file = self.tmp / "brand.json"
        self.brand_file.write_text(json.dumps(self.brand))
        self.out = self.tmp / "out"

    def package(self, **kwargs):
        options = {"client_dir": self.client, "mods_root": self.mods, "archive": False, "published_at": "2026-01-02T03:04:05Z"}
        options.update(kwargs)
        brand = options.pop("brand", self.brand)
        version = options.pop("version", "1.0.0")
        out = options.pop("out", self.out)
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return package_release.package_release(brand, version, out, **options)

    def refusal(self, **kwargs):
        """The ReleaseError text of a packaging run that must refuse."""
        with self.assertRaises(common.ReleaseError) as caught:
            self.package(**kwargs)
        return str(caught.exception)

    def cli(self, argv, module=package_release):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = module.main(argv)
        return code, out.getvalue(), err.getvalue()

    def verify(self, release, **kwargs):
        return verify_package.verify_release(release, kwargs.pop("brand", self.brand), **kwargs)

    def mutate(self, release, change):
        """Rewrite release-manifest.json through `change(manifest)` and keep channel-preview and SHA256SUMS consistent."""
        path = release / "release-manifest.json"
        manifest = json.loads(path.read_text())
        change(manifest)
        data = (json.dumps(manifest, indent=2) + "\n").encode()
        path.write_bytes(data)
        channel = json.loads((release / "channel-preview.json").read_text())
        channel["manifestSha256"] = common.sha256_bytes(data)
        (release / "channel-preview.json").write_text(json.dumps(channel, indent=2) + "\n")
        package_release._write_sha256sums(release)

    def add_release_file(self, release_dir, rel_path, data):
        """Adds or replaces the manifest file `rel_path` (a `client/...` path) with `data`, keeping objects, counts and sums consistent."""
        release = Path(release_dir)
        digest = common.sha256_bytes(data)
        target = release / "objects" / digest[:2] / digest
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)

        def change(manifest):
            old = next((f for f in manifest["files"] if f["path"] == rel_path), None)
            files = [f for f in manifest["files"] if f["path"] != rel_path]
            files.append({"path": rel_path, "size": len(data), "sha256": digest})
            manifest["files"] = sorted(files, key=lambda f: f["path"])
            manifest["fileCount"] = len(files)
            manifest["totalSize"] = sum(f["size"] for f in files)
            if old and old["sha256"] != digest and all(f["sha256"] != old["sha256"] for f in files):
                (release / "objects" / old["sha256"][:2] / old["sha256"]).unlink(missing_ok=True)

        self.mutate(release, change)
