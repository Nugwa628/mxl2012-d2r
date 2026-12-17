"""Shared fixtures for the release package tests (synthetic brand, client directories and mod packages)."""
import atexit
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
