import testkit  # noqa: F401  (first: it stops bytecode files being written)

import contextlib
import io
import json
import os
import unittest
import warnings
import zipfile
from pathlib import Path

import common
import package_release
from testkit import DLL_BYTES, NEEDS_7Z, Workspace, make_brand, make_client, make_mod, mod_toml, write_files

BRAND_FILE = Path(__file__).resolve().parents[1] / "brand" / "launcher.json"


def manifest_of(release):
    return json.loads((Path(release) / "release-manifest.json").read_text())


class HappyPath(Workspace):
    def test_manifest_matches_schema_v3(self):
        release = self.package(version="0.3.0", launcher_min="0.1.0")
        manifest = manifest_of(release)
        self.assertEqual(
            list(manifest),
            ["schemaVersion", "product", "name", "version", "complete", "launcherMin", "objectsBase", "components",
             "launch", "d2r", "emptyDirs", "fileCount", "totalSize", "files"])
        self.assertEqual((manifest["schemaVersion"], manifest["product"], manifest["name"], manifest["version"]),
                         (3, "test-mod", "Test Mod", "0.3.0"))
        self.assertTrue(manifest["complete"])
        self.assertEqual(manifest["objectsBase"], "objects/")
        self.assertEqual(manifest["launch"], {"rules": "d2r", "sharedStash": True})
        self.assertEqual(manifest["d2r"], {"build": 95032, "version": "3.4"})
        self.assertEqual(manifest["components"]["client"]["exe"], "client/d2r-client.exe")
        self.assertEqual(manifest["components"]["client"]["platform"], "windows-x64")
        self.assertEqual(manifest["components"]["server"]["exe"], "client/d2-server.exe")
        self.assertEqual(manifest["components"]["mods"],
                         [{"id": "test-mod", "version": "1.0.0", "dir": "client/mods/test-mod"}])
        self.assertEqual(manifest["emptyDirs"], ["client/mods/test-mod/data/empty"])
        self.assertEqual(manifest["fileCount"], len(manifest["files"]))
        self.assertEqual(manifest["totalSize"], sum(f["size"] for f in manifest["files"]))
        paths = [f["path"] for f in manifest["files"]]
        self.assertEqual(paths, sorted(paths))
        self.assertIn("client/mods/test-mod/mod.toml", paths)
        self.assertNotIn("archive", manifest)
        self.assertNotIn("launcher", manifest)

    def test_channel_preview_and_sums(self):
        release = self.package(version="0.3.0")
        channel = json.loads((release / "channel-preview.json").read_text())
        self.assertEqual(channel, {
            "schemaVersion": 3, "product": "test-mod", "version": "0.3.0",
            "manifest": "releases/0.3.0/release-manifest.json",
            "manifestSha256": common.sha256_file(release / "release-manifest.json"),
            "publishedAt": "2026-01-02T03:04:05Z"})
        sums = (release / "SHA256SUMS").read_text().splitlines()
        self.assertIn(f"{common.sha256_file(release / 'release-manifest.json')}  release-manifest.json", sums)
        self.assertFalse(any(line.endswith("SHA256SUMS") for line in sums))
        self.assertEqual(self.verify(release), [])

    def test_objects_are_deduplicated_and_complete(self):
        write_files(self.client, {"a.txt": "same", "b.txt": "same"})
        release = self.package()
        manifest = manifest_of(release)
        digests = {f["sha256"] for f in manifest["files"]}
        stored = [p for p in (release / "objects").rglob("*") if p.is_file()]
        self.assertEqual(len(stored), len(digests))
        self.assertLess(len(digests), len(manifest["files"]))
        for digest in digests:
            self.assertEqual(common.sha256_file(release / "objects" / digest[:2] / digest), digest)

    def test_empty_file_is_an_object(self):
        write_files(self.client, {"empty.txt": b""})
        self.assertEqual(self.verify(self.package()), [])

    def test_player_data_is_skipped_from_the_client(self):
        write_files(self.client, {"d2r-saves/A.d2s": "x", "1.14d-saves/B.d2s": "y", "D2R-Saves/C.d2s": "z"})
        paths = [f["path"] for f in manifest_of(self.package())["files"]]
        self.assertFalse([p for p in paths if "saves" in p.lower()])

    def test_brand_player_data_is_skipped_from_the_client(self):
        brand = make_brand(playerData=["client/profiles"])
        write_files(self.client, {"profiles/me.dat": "x"})
        paths = [f["path"] for f in manifest_of(self.package(brand=brand))["files"]]
        self.assertFalse([p for p in paths if "profiles" in p])

    def test_mtimes_are_fixed(self):
        os.utime(self.client / "d2r-client.exe", (1000, 1000))
        seen = []
        real = package_release._run_sevenzip

        def fake(binary, stage, target):
            seen.append(sorted({round(p.stat().st_mtime) for p in [stage / "client", *(stage / "client").rglob("*")]}))
            Path(target).write_bytes(b"7z")

        package_release._run_sevenzip = fake
        self.addCleanup(setattr, package_release, "_run_sevenzip", real)
        self.package(archive=True, sevenzip="/bin/true")
        self.assertEqual(seen, [[common.FIXED_MTIME]])

    def test_output_folder_holds_only_the_release(self):
        self.package()
        self.assertEqual([p.name for p in self.out.iterdir()], ["1.0.0"])

    def test_shared_stash_and_d2r_options(self):
        manifest = manifest_of(self.package(shared_stash=False, d2r_build=95033, d2r_version="3.5"))
        self.assertEqual(manifest["launch"], {"rules": "d2r", "sharedStash": False})
        self.assertEqual(manifest["d2r"], {"build": 95033, "version": "3.5"})

    def test_extra_mods_are_added_to_the_required_ones(self):
        make_mod(self.mods, "test-mod-extra", version="2.0.0")
        mods = manifest_of(self.package())["components"]["mods"]
        self.assertEqual([m["id"] for m in mods], ["test-mod", "test-mod-extra"])

    def test_explicit_mod_list_only_packs_those(self):
        make_mod(self.mods, "test-mod-extra")
        mods = manifest_of(self.package(mods=["test-mod"]))["components"]["mods"]
        self.assertEqual([m["id"] for m in mods], ["test-mod"])

    def test_wasm_files_are_allowed(self):
        make_mod(self.mods, "test-mod-wasm", extra={"plugin.wasm": b"\0asm"})
        paths = [f["path"] for f in manifest_of(self.package())["files"]]
        self.assertIn("client/mods/test-mod-wasm/plugin.wasm", paths)

    def test_client_metadata_comes_from_build_record(self):
        revision, server = "a" * 40, "b" * 40
        write_files(self.client, {"BUILD.json": json.dumps(
            {"client_tree": revision, "zip_number": "57a", "d2_server": {"revision": server}})})
        components = manifest_of(self.package())["components"]
        self.assertEqual((components["client"]["version"], components["client"]["revision"]), ("57a", revision))
        self.assertEqual((components["server"]["version"], components["server"]["revision"]), ("57a", server))

    def test_client_metadata_options_win_and_bad_values_are_refused(self):
        components = manifest_of(self.package(client_version="9", client_revision="c" * 40))["components"]
        self.assertEqual((components["client"]["version"], components["client"]["revision"]), ("9", "c" * 40))
        self.assertEqual(components["server"]["revision"], "0" * 40)
        self.assertIn("40 lower-case hex", self.refusal(client_revision="nothex", out=self.tmp / "o2"))

    def test_launcher_binaries_are_copied(self):
        win, linux = self.tmp / "l.exe", self.tmp / "l"
        win.write_bytes(b"win")
        linux.write_bytes(b"linux")
        release = self.package(launcher_win=win, launcher_linux=linux, launcher_version="0.1.0")
        launcher = manifest_of(release)["launcher"]
        self.assertEqual(launcher["windows-x64"], {
            "version": "0.1.0", "path": "launcher/0.1.0/Test-Mod-Launcher.exe", "size": 3,
            "sha256": common.sha256_bytes(b"win")})
        self.assertEqual(launcher["linux-x64"]["path"], "launcher/0.1.0/Test-Mod-Launcher")
        self.assertTrue(os.access(release / "launcher/0.1.0/Test-Mod-Launcher", os.X_OK))
        self.assertEqual(self.verify(release), [])

    def test_launcher_needs_a_version(self):
        win = self.tmp / "l.exe"
        win.write_bytes(b"win")
        self.assertIn("--launcher-version", self.refusal(launcher_win=win))

    def test_existing_release_is_not_overwritten(self):
        self.package()
        self.assertIn("already exists", self.refusal())

    def test_bad_version_is_refused(self):
        for version in ("", "a b", "../x", "1.0."):
            with self.subTest(version=version):
                self.assertIn("version", self.refusal(version=version))

    @NEEDS_7Z
    def test_archive_is_written_and_verified(self):
        release = self.package(version="0.3.0", archive=True)
        archive = manifest_of(release)["archive"]
        self.assertEqual(archive["name"], "test-mod-0.3.0.7z")
        self.assertEqual(archive["path"], "releases/0.3.0/test-mod-0.3.0.7z")
        self.assertEqual(archive["size"], (release / "test-mod-0.3.0.7z").stat().st_size)
        self.assertEqual(archive["sha256"], common.sha256_file(release / "test-mod-0.3.0.7z"))
        self.assertEqual(self.verify(release), [])

    @NEEDS_7Z
    def test_archive_listing_has_every_file_and_empty_dir(self):
        release = self.package(archive=True)
        listing = common.list_archive(common.find_sevenzip(), release / ("test-mod-1.0.0" + ".7z"))
        files = {e.path for e in listing if not e.is_dir}
        dirs = {e.path for e in listing if e.is_dir}
        self.assertEqual(files, {f["path"] for f in manifest_of(release)["files"]})
        self.assertIn("client/mods/test-mod/data/empty", dirs)

    @NEEDS_7Z
    def test_archive_entries_repeat_between_runs(self):
        first = self.package(archive=True, out=self.tmp / "one")
        second = self.package(archive=True, out=self.tmp / "two")
        sevenzip = common.find_sevenzip()
        self.assertEqual(common.list_archive(sevenzip, first / ("test-mod-1.0.0" + ".7z")),
                         common.list_archive(sevenzip, second / ("test-mod-1.0.0" + ".7z")))

    def test_missing_sevenzip_is_refused(self):
        self.assertIn("not found", self.refusal(archive=True, sevenzip="no-such-7z-binary"))


class Refusals(Workspace):
    def fresh_client(self, name, extra):
        return make_client(self.tmp / name, extra)

    def test_forbidden_dll_in_client(self):
        write_files(self.client, {"evil.dll": "x", "sub/Other.DLL": "y"})
        text = self.refusal()
        self.assertIn("client/evil.dll", text)
        self.assertIn("client/sub/Other.DLL", text)

    def test_allowed_dll_passes_and_wrong_sha_is_refused(self):
        self.assertIn("client/dxcompiler.dll", [f["path"] for f in manifest_of(self.package())["files"]])
        (self.client / "dxcompiler.dll").write_bytes(b"swapped")
        self.assertIn("not in brand.allowedDlls", self.refusal(out=self.tmp / "other"))

    def test_allowed_dll_at_another_path_is_refused(self):
        write_files(self.client, {"sub/dxcompiler.dll": DLL_BYTES})
        self.assertIn("client/sub/dxcompiler.dll", self.refusal())

    def test_native_binaries_under_mods(self):
        for index, name in enumerate(("a.dll", "b.EXE", "c.so", "d.dylib", "E.Dll")):
            with self.subTest(name=name):
                make_mod(self.mods, f"test-mod-bin{index}", extra={name: "x"})
                self.assertIn(f"client/mods/test-mod-bin{index}/{name}", self.refusal(out=self.tmp / f"o{index}"))

    def test_exe_and_so_outside_mods_are_fine(self):
        write_files(self.client, {"tools/helper.exe": "x", "lib/native.so": "y"})
        self.assertEqual(self.verify(self.package()), [])

    def test_loader_path_segments(self):
        cases = ["OpenLoader/x.txt", "d2rloader/x.txt", "OpenLoader-core/x.txt", "openloader.txt", "a/D2RLOADER"]
        for index, rel in enumerate(cases):
            with self.subTest(rel=rel):
                client = self.fresh_client(f"c{index}", {rel: "x"})
                self.assertIn("loader path segment", self.refusal(client_dir=client, out=self.tmp / f"o{index}"))

    def test_empty_loader_directory_is_refused(self):
        (self.client / "OpenLoader").mkdir()
        self.assertIn("loader path segment", self.refusal())

    def test_loader_in_a_mod(self):
        make_mod(self.mods, "test-mod-l", extra={"D2RLoader/plugin.txt": "x"})
        self.assertIn("client/mods/test-mod-l/D2RLoader/plugin.txt", self.refusal())

    def test_loader_look_alikes_pass(self):
        write_files(self.client, {"loaderish/x.txt": "x", "d2rloader2/y.txt": "x"})
        self.assertEqual(self.verify(self.package()), [])

    def test_mods_state_anywhere(self):
        make_mod(self.mods, "test-mod-s", extra={"deep/Mods-State.json": "{}"})
        self.assertIn("mods-state.json", self.refusal())

    def test_mods_state_in_client_mods(self):
        write_files(self.client, {"mods/mods-state.json": "{}"})
        self.assertIn("client/mods/mods-state.json", self.refusal())

    def test_player_data_inside_a_mod(self):
        brand = make_brand(playerData=["client/mods/test-mod/profile"])
        make_mod(self.mods, "test-mod", extra={"profile/me.dat": "x"})
        self.assertIn("is player data", self.refusal(brand=brand))

    def test_unsafe_client_paths(self):
        names = ["con.txt", "aux", "NUL.dat", "trailing.", "trailing ", "a<b", "a>b", 'a"b', "a|b", "a?b", "a*b",
                 "back\\slash", "ctl\x01char"]
        for index, name in enumerate(names):
            with self.subTest(name=name):
                client = self.fresh_client(f"c{index}", {name: "x"})
                self.assertIn("client input:", self.refusal(client_dir=client, out=self.tmp / f"o{index}"))

    def test_case_clash_is_refused(self):
        write_files(self.client, {"Readme.txt": "a", "README.TXT": "b"})
        self.assertIn("differ only by case", self.refusal())

    def test_links_are_refused(self):
        os.symlink("d2r-client.exe", self.client / "link.exe")
        self.assertIn("is a link", self.refusal())

    def test_missing_client_executables(self):
        (self.client / "d2-server.exe").unlink()
        self.assertIn("no client/d2-server.exe", self.refusal())

    def test_unsafe_zip_member(self):
        archive = self.tmp / "c.zip"
        with zipfile.ZipFile(archive, "w") as zf:
            zf.writestr("d2r-client.exe", "x")
            zf.writestr("d2-server.exe", "x")
            zf.writestr("../evil.txt", "x")
        self.assertIn("unsafe segment", self.refusal(client_dir=None, client_zip=archive))

    def test_duplicate_zip_member(self):
        archive = self.tmp / "c.zip"
        with zipfile.ZipFile(archive, "w") as zf, warnings.catch_warnings():
            warnings.simplefilter("ignore")
            zf.writestr("d2r-client.exe", "x")
            zf.writestr("d2r-client.exe", "y")
        self.assertIn("appears twice", self.refusal(client_dir=None, client_zip=archive))

    def test_exactly_one_client_source(self):
        self.assertIn("exactly one", self.refusal(client_dir=None))
        self.assertIn("exactly one", self.refusal(client_zip=self.tmp / "c.zip"))

    def test_mod_toml_problems(self):
        cases = {"id": mod_toml("other-id"), "version": 'id = "test-mod-t"\n', "syntax": "id = = 1"}
        for index, (label, toml) in enumerate(cases.items()):
            with self.subTest(label=label):
                make_mod(self.mods, "test-mod-t", toml=toml)
                self.assertIn("mod test-mod-t", self.refusal(out=self.tmp / f"o{index}"))

    def test_missing_requested_mod_is_always_refused(self):
        self.assertIn("mod nope: no mod.toml", self.refusal(mods=["nope"]))
        self.assertIn("mod nope: no mod.toml", self.refusal(mods=["nope"], allow_incomplete=True, out=self.tmp / "o"))

    def test_refusal_leaves_nothing_behind(self):
        write_files(self.client, {"evil.dll": "x"})
        self.refusal()
        self.assertEqual(list(self.out.iterdir()), [])


class Licences(Workspace):
    def setUp(self):
        super().setUp()
        make_mod(self.mods, "test-mod-nolicense", license_text=None)

    def test_missing_license_warns_but_packages(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            package_release.package_release(self.brand, "1.0.0", self.out, client_dir=self.client,
                                            mods_root=self.mods, archive=False)
        self.assertIn("mod test-mod-nolicense: mod.toml has no license", err.getvalue())

    def test_missing_license_fails_with_require_license(self):
        self.assertIn("mod test-mod-nolicense: mod.toml has no license", self.refusal(require_license=True))

    def test_present_license_passes_with_require_license(self):
        (self.mods / "test-mod-nolicense" / "mod.toml").write_text(mod_toml("test-mod-nolicense"))
        self.assertEqual(self.verify(self.package(require_license=True)), [])

    def test_cli_reports_license_and_rc(self):
        argv = ["--brand", str(self.brand_file), "--version", "1.0.0", "--client-dir", str(self.client),
                "--mods-root", str(self.mods), "--no-archive", "--out", str(self.out)]
        code, stdout, stderr = self.cli(argv)
        self.assertEqual(code, 0)
        self.assertIn("mod test-mod 1.0.0 license=MIT", stdout)
        self.assertIn("mod test-mod-nolicense 1.0.0 license=none", stdout)
        self.assertIn("warning: mod test-mod-nolicense", stderr)
        code, _, stderr = self.cli(argv[:-1] + [str(self.tmp / "two"), "--require-license"])
        self.assertEqual(code, 1)
        self.assertIn("package_release: mod test-mod-nolicense: mod.toml has no license", stderr)


class Incomplete(Workspace):
    def setUp(self):
        super().setUp()
        self.brand = make_brand(requiredMods=["test-mod", "test-mod-missing"])

    def test_missing_required_mod_is_refused(self):
        self.assertIn("required mod test-mod-missing is not part of this release", self.refusal())

    def test_explicit_list_without_a_required_mod_is_refused(self):
        make_mod(self.mods, "test-mod-missing")
        self.assertIn("required mod test-mod-missing is not part of this release", self.refusal(mods=["test-mod"]))

    def test_allow_incomplete_writes_complete_false(self):
        release = self.package(allow_incomplete=True)
        self.assertFalse(manifest_of(release)["complete"])
        self.assertEqual(self.verify(release, allow_incomplete=True), [])
        self.assertIn("not complete", " ".join(self.verify(release)))

    def test_allow_incomplete_flag_alone_marks_incomplete(self):
        make_mod(self.mods, "test-mod-missing")
        self.assertFalse(manifest_of(self.package(allow_incomplete=True))["complete"])
        self.assertTrue(manifest_of(self.package(out=self.tmp / "o2"))["complete"])


class Cli(Workspace):
    def argv(self, *extra):
        return ["--brand", str(self.brand_file), "--version", "1.0.0", "--mods-root", str(self.mods), "--no-archive",
                "--out", str(self.out), *extra]

    def test_client_sources_are_mutually_exclusive(self):
        with self.assertRaises(SystemExit) as caught, contextlib.redirect_stderr(io.StringIO()):
            self.cli(self.argv("--client-dir", str(self.client), "--client-zip", str(self.tmp / "c.zip")))
        self.assertEqual(caught.exception.code, 2)

    def test_one_client_source_is_required(self):
        with self.assertRaises(SystemExit) as caught, contextlib.redirect_stderr(io.StringIO()):
            self.cli(self.argv())
        self.assertEqual(caught.exception.code, 2)

    def test_zip_input_end_to_end(self):
        archive = self.tmp / "c.zip"
        with zipfile.ZipFile(archive, "w") as zf:
            for rel in ("d2r-client.exe", "d2-server.exe", "licenses/LICENSE"):
                zf.writestr(rel, rel)
            zf.writestr("d2r-saves/A.d2s", "save")
            zf.writestr("1.14d-saves/B.d2s", "save")
            zf.writestr("empty-dir/", "")
        code, _, stderr = self.cli(self.argv("--client-zip", str(archive), "--no-shared-stash"))
        self.assertEqual(code, 0, stderr)
        manifest = manifest_of(self.out / "1.0.0")
        self.assertFalse(manifest["launch"]["sharedStash"])
        self.assertIn("client/empty-dir", manifest["emptyDirs"])
        self.assertFalse([f for f in manifest["files"] if "saves" in f["path"]])

    def test_shared_stash_defaults_on(self):
        code, _, _ = self.cli(self.argv("--client-dir", str(self.client)))
        self.assertEqual(code, 0)
        self.assertTrue(manifest_of(self.out / "1.0.0")["launch"]["sharedStash"])

    def test_invalid_brand_is_refused(self):
        self.brand_file.write_text(json.dumps({**self.brand, "schemaVersion": 2}))
        code, _, stderr = self.cli(self.argv("--client-dir", str(self.client)))
        self.assertEqual(code, 1)
        self.assertIn("schemaVersion must be 1", stderr)

    def test_default_mods_root_uses_environment(self):
        os.environ["D2MOD_OUT_ROOT"] = str(self.mods)
        self.addCleanup(os.environ.pop, "D2MOD_OUT_ROOT")
        argv = ["--brand", str(self.brand_file), "--version", "1.0.0", "--no-archive", "--out", str(self.out),
                "--client-dir", str(self.client)]
        self.assertEqual(self.cli(argv)[0], 0)
        self.assertEqual([m["id"] for m in manifest_of(self.out / "1.0.0")["components"]["mods"]], ["test-mod"])


class BrandFile(unittest.TestCase):
    """brand/launcher.json must satisfy the launcher's brand validation (spec 13)."""

    @classmethod
    def setUpClass(cls):
        cls.brand = json.loads(BRAND_FILE.read_text(encoding="utf-8"))

    def test_validates_like_the_launcher(self):
        self.assertEqual(common.brand_problems(self.brand), [])
        self.assertEqual(common.load_brand(BRAND_FILE), self.brand)

    def test_identity_and_site(self):
        brand = self.brand
        self.assertEqual((brand["schemaVersion"], brand["productId"], brand["archiveBase"]),
                         (1, "median-xl-2012", "median-xl-2012"))
        self.assertEqual((brand["displayName"], brand["launcherName"]), ("Median XL 2012", "Median XL 2012 Launcher"))
        self.assertEqual((brand["exeBaseName"], brand["userAgent"]),
                         ("Median-XL-2012-Launcher", "Median-XL-2012-Launcher"))
        self.assertEqual(brand["site"], "https://files.wyrd.games/median-xl-2012/")
        self.assertEqual(brand["backupSites"], [])
        self.assertEqual((brand["defaultChannel"], brand["channels"]), ("stable", ["stable", "test"]))
        self.assertEqual((brand["dataFolder"], brand["installFolder"]), ("median-xl-2012-launcher", "Median XL 2012"))
        self.assertEqual(brand["playerData"], [])
        self.assertEqual(brand["links"], {"homepage": "", "issues": "", "source": ""})
        self.assertEqual(
            brand["footerCredit"],
            "Median XL 2012 by Brother Laz. Diablo II by Blizzard Entertainment. Not affiliated with Blizzard.",
        )
        self.assertEqual(brand["assets"], {
            "backgroundPng": "res/background.png",
            "panelPng": "res/popup-window.png",
            "titleFont": "res/CinzelDecorative-Bold.ttf",
            "bodyFont": "res/RobotoCondensed.ttf",
            "iconIco": "res/icon.ico",
        })
        for rel in brand["assets"].values():
            self.assertTrue((BRAND_FILE.parent / rel).is_file(), rel)

    def test_required_mods_are_the_base_and_feature_packages(self):
        mods = self.brand["requiredMods"]
        self.assertEqual(mods[0], "median-xl-2012")
        self.assertEqual(len(mods), len(set(mods)))
        self.assertTrue(all(m.startswith("median-xl-2012-") for m in mods[1:]))
        self.assertGreaterEqual(len(mods), 8)

    def test_pinned_dll_and_site_moves_are_hashes(self):
        dlls = self.brand["allowedDlls"]
        self.assertEqual([d["path"] for d in dlls], ["client/dxcompiler.dll"])
        self.assertTrue(all(common.is_sha256_hex(d["sha256"]) for d in dlls))
        self.assertTrue(self.brand["siteMoves"])
        for move in self.brand["siteMoves"]:
            self.assertTrue(common.is_sha256_hex(move["hostSha256"]))
            self.assertNotIn("/", move["to"])

    def test_contains_no_forbidden_text(self):
        text = BRAND_FILE.read_text(encoding="utf-8").lower()
        self.assertNotIn("m" + "xl", text)
        self.assertNotIn("/ho" + "me/", text)

    def test_the_validator_rejects_bad_values(self):
        bad = {
            "schemaVersion": 2, "productId": "Ab", "displayName": " ", "exeBaseName": "a/b",
            "dataFolder": "Median XL 2012", "site": "ftp://x", "siteMoves": [{"hostSha256": "00", "to": "a/b"}],
            "defaultChannel": "beta", "requiredMods": ["a/b"], "playerData": ["x/y"],
            "allowedDlls": [{"path": "client/a.dll", "sha256": "A" * 64}], "protectedPaths": [""],
            "links": {"extra": ""}, "footerCredit": "line1\nline2",
        }
        for key, value in bad.items():
            with self.subTest(key=key):
                self.assertTrue(common.brand_problems({**self.brand, key: value}), key)

    def test_the_validator_rejects_shape_errors(self):
        self.assertTrue(common.brand_problems({**self.brand, "extra": 1}))
        self.assertTrue(common.brand_problems({k: v for k, v in self.brand.items() if k != "site"}))
        self.assertTrue(common.brand_problems([]))

    def test_footer_credit_validation(self):
        without_footer = {k: v for k, v in self.brand.items() if k != "footerCredit"}
        self.assertEqual(common.brand_problems(without_footer), [])
        self.assertEqual(common.brand_problems({**without_footer, "footerCredit": ""}), [])
        self.assertEqual(common.brand_problems({**without_footer, "footerCredit": "Original mod by Test Author."}), [])
        for bad_value in (None, 123, [], {}, "bad\nline", "bad\x07bell"):
            with self.subTest(bad_value=bad_value):
                self.assertTrue(common.brand_problems({**without_footer, "footerCredit": bad_value}))

    def test_assets_validation(self):
        without_assets = {k: v for k, v in self.brand.items() if k != "assets"}
        self.assertEqual(common.brand_problems(without_assets), [])
        self.assertEqual(common.brand_problems({**without_assets, "assets": {}}), [])
        self.assertEqual(common.brand_problems({**without_assets, "assets": {"iconIco": "icon.ico"}}), [])
        self.assertEqual(common.brand_problems({**without_assets, "assets": {"iconIco": None}}), [])
        self.assertEqual(common.brand_problems({**without_assets, "assets": {
            "backgroundPng": None,
            "panelPng": None,
            "titleFont": None,
            "bodyFont": None,
            "iconIco": None,
        }}), [])
        self.assertEqual(common.brand_problems({**without_assets, "assets": {
            "backgroundPng": "res/background.png",
            "panelPng": "res/popup-window.png",
            "titleFont": "res/CinzelDecorative-Bold.ttf",
            "bodyFont": "res/RobotoCondensed.ttf",
            "iconIco": "res/icon.ico",
        }}), [])
        for bad_assets in (None, [], "res/background.png", {"unknownKey": "res/a.png"}):
            with self.subTest(bad_assets=bad_assets):
                self.assertTrue(common.brand_problems({**without_assets, "assets": bad_assets}))
        unsafe_paths = (
            "../x.png", "./x.png", "res/../x.png", "res/./x.png",
            "/abs.png", "a\\b.png", "", "res//a.png", "res/", 123, True, [], {},
        )
        for bad_path in unsafe_paths:
            with self.subTest(bad_path=bad_path):
                self.assertTrue(common.brand_problems({**without_assets, "assets": {"backgroundPng": bad_path}}))


class SafePaths(unittest.TestCase):
    def test_accepts_and_rejects(self):
        good = ["client/a.txt", "client/mods/x/y.toml", "client/a b/c.d"]
        bad = ["", "a.txt", "client", "client/", "client//a", "client/./a", "client/../a", "/client/a", "client\\a",
               "client/a/", "client/con", "client/COM1.txt", "client/x.", "client/x ", "client/a:b", "client/a\x07b",
               "other/a.txt"]
        for path in good:
            self.assertIsNone(common.safe_relative_path(path), path)
        for path in bad:
            self.assertIsNotNone(common.safe_relative_path(path), path)

    def test_release_sources_stay_free_of_banned_text(self):
        banned = ("m" + "xl", "/ho" + "me/")
        for path in Path(__file__).resolve().parent.iterdir():
            if path.is_file() and path.suffix == ".py":
                text = path.read_text(encoding="utf-8").lower()
                for term in banned:
                    self.assertNotIn(term, text, f"{path.name} contains {term}")
                self.assertNotIn(banned[0], path.name.lower())


if __name__ == "__main__":
    unittest.main()
