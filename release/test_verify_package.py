import testkit  # noqa: F401  (first: it stops bytecode files being written)

import copy
import json
import os
import shutil
import subprocess
import unittest
from pathlib import Path

import common
import package_release
import verify_package
from testkit import (CERT_PEM, DEV_MOD, LOGIN_JSON, NEEDS_7Z, REALM, SEVENZIP, Workspace, make_brand, make_mod,
                     mod_toml, private_key_pem, spa1_bytes, write_files)


class Verify(Workspace):
    def setUp(self):
        super().setUp()
        self.release = self.package()

    def problems(self, **kwargs):
        return "\n".join(self.verify(self.release, **kwargs))

    def object_path(self, rel="client/d2r-client.exe"):
        manifest = json.loads((self.release / "release-manifest.json").read_text())
        digest = next(f["sha256"] for f in manifest["files"] if f["path"] == rel)
        return self.release / "objects" / digest[:2] / digest

    def manifest(self, release):
        return json.loads((release / "release-manifest.json").read_text())

    def replace_object(self, release, rel, data):
        """Swap one file's bytes for `data` with a consistent object store, manifest sizes and hashes."""
        old = next(f for f in self.manifest(release)["files"] if f["path"] == rel)
        digest = common.sha256_bytes(data)
        (release / "objects" / old["sha256"][:2] / old["sha256"]).unlink()
        target = release / "objects" / digest[:2] / digest
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)

        def edit(manifest):
            for entry in manifest["files"]:
                if entry["path"] == rel:
                    entry.update(size=len(data), sha256=digest)
            manifest["totalSize"] = sum(f["size"] for f in manifest["files"])
        self.mutate(release, edit)

    def rebuild_archive(self, release, edit_stage=None, pack_args=(), after_pack=None):
        """Replace the release's archive by one packed from its own objects, then fix the manifest's archive entry."""
        manifest = self.manifest(release)
        stage = self.tmp / f"stage-{len(list(self.tmp.glob('stage-*')))}"
        for entry in manifest["files"]:
            target = stage / entry["path"]
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes((release / "objects" / entry["sha256"][:2] / entry["sha256"]).read_bytes())
        for rel in manifest.get("emptyDirs", []):
            (stage / rel).mkdir(parents=True, exist_ok=True)
        if edit_stage:
            edit_stage(stage)
        archive = release / manifest["archive"]["name"]
        archive.unlink()
        subprocess.run([SEVENZIP, *common.SEVENZIP_ARGS, *pack_args, str(archive), "client"], cwd=stage, check=True,
                       capture_output=True)
        if after_pack:
            after_pack(archive, stage)
        self.mutate(release, lambda m: m["archive"].update(size=archive.stat().st_size,
                                                           sha256=common.sha256_file(archive)))

    def test_clean_release_passes(self):
        self.assertEqual(self.verify(self.release), [])

    def test_cli_exit_codes_and_lines(self):
        code, stdout, stderr = self.cli([str(self.release), "--brand", str(self.brand_file)], verify_package)
        self.assertEqual((code, stderr), (0, ""))
        self.assertIn("ok", stdout)
        self.object_path().write_bytes(b"tampered")
        code, _, stderr = self.cli([str(self.release), "--brand", str(self.brand_file)], verify_package)
        self.assertEqual(code, 1)
        lines = stderr.splitlines()
        self.assertTrue(lines and all(line.startswith("verify_package: ") for line in lines))

    def test_cli_reports_a_missing_release(self):
        code, _, stderr = self.cli([str(self.tmp / "nope"), "--brand", str(self.brand_file)], verify_package)
        self.assertEqual(code, 1)
        self.assertIn("release-manifest.json", stderr)

    def test_cli_reports_a_bad_brand(self):
        self.brand_file.write_text("{}")
        code, _, stderr = self.cli([str(self.release), "--brand", str(self.brand_file)], verify_package)
        self.assertEqual(code, 1)
        self.assertIn("missing brand field", stderr)

    def test_tampered_object_content(self):
        path = self.object_path()
        path.write_bytes(b"x" * path.stat().st_size)
        self.assertIn("content does not match", self.problems())

    def test_tampered_object_size(self):
        self.object_path().write_bytes(b"short")
        self.assertIn("size", self.problems())

    def test_missing_object(self):
        self.object_path().unlink()
        self.assertIn(": missing", self.problems())

    def test_unreferenced_object(self):
        stray = self.release / "objects" / "ab" / ("ab" + "0" * 62)
        stray.parent.mkdir(parents=True, exist_ok=True)
        stray.write_bytes(b"x")
        self.assertIn("object is not in the manifest", self.problems())

    def test_sums_tampered_missing_and_extra(self):
        sums = self.release / "SHA256SUMS"
        original = sums.read_text()
        sums.write_text(original.replace(original[:8], "0" * 8, 1))
        self.assertIn("SHA256SUMS", self.problems())
        sums.write_text(original + "malformed\n")
        self.assertIn("malformed line", self.problems())
        sums.write_text("".join(original.splitlines(True)[1:]))
        self.assertIn("is not listed", self.problems())
        sums.unlink()
        self.assertIn("SHA256SUMS: missing", self.problems())

    def test_unlisted_file_in_the_release(self):
        (self.release / "notes.txt").write_text("x")
        self.assertIn("'notes.txt' is not listed", self.problems())

    def test_sums_naming_a_missing_file(self):
        sums = self.release / "SHA256SUMS"
        sums.write_text(sums.read_text() + f"{'0' * 64}  gone.txt\n")
        self.assertIn("'gone.txt' does not exist", self.problems())

    def test_manifest_edit_breaks_channel_hash(self):
        manifest = self.release / "release-manifest.json"
        manifest.write_text(manifest.read_text() + "\n")
        text = self.problems()
        self.assertIn("manifestSha256 does not match", text)
        self.assertIn("SHA256SUMS: 'release-manifest.json' does not match", text)

    def test_channel_preview_rules(self):
        path = self.release / "channel-preview.json"
        channel = json.loads(path.read_text())
        cases = {"product": "other", "version": "9", "manifest": "x.json", "schemaVersion": 2, "publishedAt": "now"}
        for key, value in cases.items():
            with self.subTest(key=key):
                path.write_text(json.dumps({**channel, key: value}))
                package_release._write_sha256sums(self.release)
                self.assertIn("channel-preview.json", self.problems())
        path.write_text(json.dumps({k: v for k, v in channel.items() if k != "publishedAt"}))
        package_release._write_sha256sums(self.release)
        self.assertIn("channel-preview.json: missing field 'publishedAt'", self.problems())
        path.write_text(json.dumps({**channel, "extra": 1}))
        package_release._write_sha256sums(self.release)
        self.assertIn("channel-preview.json: unknown field 'extra'", self.problems())
        path.write_text("[]")
        package_release._write_sha256sums(self.release)
        self.assertIn("channel-preview.json: must be a JSON object", self.problems())

    def test_channel_preview_unexpected_launcher_without_manifest_launcher(self):
        path = self.release / "channel-preview.json"
        channel = json.loads(path.read_text())
        for value in ({"windows-x64": {"version": "1.0.0", "path": "launcher/1.0.0/Test-Mod-Launcher.exe",
                                      "size": 3, "sha256": "a" * 64}}, {}):
            with self.subTest(value=value):
                path.write_text(json.dumps({**channel, "launcher": value}))
                package_release._write_sha256sums(self.release)
                self.assertIn("channel-preview.json: unexpected launcher entry", self.problems())

    def test_channel_preview_launcher_must_match_manifest(self):
        win, linux = self.tmp / "l.exe", self.tmp / "l"
        win.write_bytes(b"win")
        linux.write_bytes(b"linux")
        release = self.package(version="beta-1.0.0", launcher_win=win, launcher_linux=linux,
                               launcher_version="1.0.0", out=self.tmp / "beta-launcher")
        self.assertEqual(self.verify(release), [])
        path = release / "channel-preview.json"
        original = json.loads(path.read_text())
        self.assertEqual(original["version"], "beta-1.0.0")
        self.assertEqual(original["launcher"]["windows-x64"]["version"], "1.0.0")

        dropped = {k: v for k, v in original.items() if k != "launcher"}
        path.write_text(json.dumps(dropped))
        package_release._write_sha256sums(release)
        self.assertIn("channel-preview.json: missing launcher entry", "\n".join(self.verify(release)))

        tamper_cases = {
            "version": lambda l: l["windows-x64"].update({"version": "2.0.0"}),
            "path": lambda l: l["windows-x64"].update({"path": "launcher/1.0.0/Other.exe"}),
            "size": lambda l: l["windows-x64"].update({"size": 999}),
            "size_float": lambda l: l["windows-x64"].update({"size": 3.0}),
            "sha256": lambda l: l["windows-x64"].update({"sha256": "0" * 64}),
            "missing_platform": lambda l: l.pop("linux-x64"),
            "extra_platform": lambda l: l.update({"macos-arm64": l["linux-x64"]}),
        }
        for label, mutate_launcher in tamper_cases.items():
            with self.subTest(case=label):
                tampered = copy.deepcopy(original)
                mutate_launcher(tampered["launcher"])
                path.write_text(json.dumps(tampered))
                package_release._write_sha256sums(release)
                self.assertIn("channel-preview.json: launcher does not match release-manifest.json",
                              "\n".join(self.verify(release)))

    def test_manifest_header_rules(self):
        cases = {
            "schemaVersion": (2, "schemaVersion 2"),
            "product": ("other", "product 'other'"),
            "objectsBase": ("elsewhere/", "objectsBase"),
            "fileCount": (99, "fileCount"),
            "totalSize": (1, "totalSize"),
            "launch": ({"rules": "wine"}, "launch must be"),
            "version": ("../x", "version is not a safe segment"),
        }
        for key, (value, expected) in cases.items():
            with self.subTest(key=key):
                release = self.package(out=self.tmp / f"o-{key}")
                self.mutate(release, lambda m, k=key, v=value: m.__setitem__(k, v))
                self.assertIn(expected, "\n".join(self.verify(release)))

    def test_manifest_extra_launch_key_is_refused(self):
        self.mutate(self.release, lambda m: m["launch"].update({"argv": "-x"}))
        self.assertIn("launch must be", self.problems())

    def test_unknown_and_missing_manifest_fields(self):
        self.mutate(self.release, lambda m: m.update({"surprise": 1}))
        self.assertIn("unknown field 'surprise'", self.problems())
        self.mutate(self.release, lambda m: m.pop("files"))
        self.assertIn("missing field 'files'", self.problems())

    def test_file_entry_rules(self):
        def edit(manifest):
            files = manifest["files"]
            files.append({"path": "client/Evil.dll", "size": 1, "sha256": "a" * 64})
            files.append({"path": "client/../x", "size": 1, "sha256": "a" * 64})
            files.append({"path": "client/bad.txt", "size": 1, "sha256": "XYZ"})
            files.append({"path": "client/D2R-CLIENT.EXE", "size": 1, "sha256": "b" * 64})
            files.append({"path": "client/mods/test-mod/x.exe", "size": 1, "sha256": "c" * 64})
            files.append({"path": "client/d2r-saves/A.d2s", "size": 1, "sha256": "d" * 64})
            files.append({"path": "client/mods/test-mod/Mods-State.json", "size": 1, "sha256": "e" * 64})
            files.append({"path": "client/OpenLoader/x", "size": 1, "sha256": "f" * 64})
            files.append({"path": "client/neg.txt", "size": -1, "sha256": "f" * 64})
            files.append({"path": "client/extra.txt", "size": 1})
        self.mutate(self.release, edit)
        text = self.problems()
        for expected in ("is a dll that is not in brand.allowedDlls", "unsafe segment", "bad sha256",
                         "differs only by case", "native binary under client/mods", "is player data",
                         "is mods-state.json", "loader path segment", "bad size", "must hold exactly path"):
            self.assertIn(expected, text)

    def test_allow_listed_dll_with_wrong_sha_in_manifest(self):
        def edit(manifest):
            for entry in manifest["files"]:
                if entry["path"] == "client/dxcompiler.dll":
                    entry["sha256"] = "9" * 64
        self.mutate(self.release, edit)
        self.assertIn("client/dxcompiler.dll", self.problems())

    def test_component_rules(self):
        def edit(manifest):
            manifest["components"]["client"]["exe"] = "client/nope.exe"
            manifest["components"]["server"]["revision"] = "short"
            manifest["components"]["client"]["platform"] = "plan9"
            manifest["components"]["mods"][0]["dir"] = "client/mods/elsewhere"
        self.mutate(self.release, edit)
        text = self.problems()
        self.assertIn("components.client.exe 'client/nope.exe' is not a listed file", text)
        self.assertIn("components.server.revision", text)
        self.assertIn("components.client.platform", text)
        self.assertIn("must live in client/mods/<id>", text)

    def test_mod_toml_must_match_the_component(self):
        self.mutate(self.release, lambda m: m["components"]["mods"][0].update({"version": "7.7.7"}))
        self.assertIn("version 7.7.7 != mod.toml 1.0.0", self.problems())

    def test_required_mod_missing_from_a_complete_release(self):
        brand = make_brand(requiredMods=["test-mod", "test-mod-missing"])
        self.assertIn("required mod 'test-mod-missing' is missing", "\n".join(self.verify(self.release, brand=brand)))

    def test_required_mod_missing_is_tolerated_when_incomplete(self):
        brand = make_brand(requiredMods=["test-mod", "test-mod-missing"])
        release = self.package(brand=brand, allow_incomplete=True, out=self.tmp / "inc")
        self.assertEqual(self.verify(release, brand=brand, allow_incomplete=True), [])
        self.assertIn("not complete", "\n".join(self.verify(release, brand=brand)))
        self.mutate(release, lambda m: m.__setitem__("complete", True))
        self.assertIn("test-mod-missing", "\n".join(self.verify(release, brand=brand, allow_incomplete=True)))

    def test_empty_dir_rules(self):
        self.mutate(self.release, lambda m: m["emptyDirs"].extend(
            ["client/mods/test-mod", "client/../x", "client/OpenLoader", "client/mods/test-mod/data/empty"]))
        text = self.problems()
        self.assertIn("is not empty", text)
        self.assertIn("unsafe segment", text)
        self.assertIn("loader path segment", text)
        self.assertIn("lists 'client/mods/test-mod/data/empty' twice", text)

    def test_product_of_another_brand_is_refused(self):
        other = make_brand(productId="other-mod")
        self.assertIn("product 'test-mod' != brand productId 'other-mod'", "\n".join(self.verify(self.release, brand=other)))

    def test_launcher_entries(self):
        win = self.tmp / "l.exe"
        win.write_bytes(b"win")
        release = self.package(launcher_win=win, launcher_version="0.1.0", out=self.tmp / "with-launcher")
        self.assertEqual(self.verify(release), [])
        binary = release / "launcher" / "0.1.0" / "Test-Mod-Launcher.exe"
        binary.write_bytes(b"lin")
        self.assertIn("launcher.windows-x64: sha256 does not match", "\n".join(self.verify(release)))
        binary.write_bytes(b"longer")
        self.assertIn("launcher.windows-x64: size 6 != manifest 3", "\n".join(self.verify(release)))
        binary.unlink()
        self.assertIn("launcher.windows-x64: file Test-Mod-Launcher.exe is missing", "\n".join(self.verify(release)))

    def test_launcher_entry_rules(self):
        win = self.tmp / "l.exe"
        win.write_bytes(b"win")
        release = self.package(launcher_win=win, launcher_version="0.1.0", out=self.tmp / "with-launcher")
        self.mutate(release, lambda m: m["launcher"]["windows-x64"].update({"path": "launcher/0.1.0/Other.exe"}))
        self.assertIn("launcher.windows-x64.path", "\n".join(self.verify(release)))
        self.mutate(release, lambda m: m["launcher"].update({"beos-x86": m["launcher"]["windows-x64"]}))
        self.assertIn("platform 'beos-x86' is unknown", "\n".join(self.verify(release)))

    @NEEDS_7Z
    def test_archive_clean_and_tampered(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        self.assertEqual(self.verify(release), [])
        archive = release / ("test-mod-1.0.0" + ".7z")
        original = archive.read_bytes()
        archive.write_bytes(original + b"x")
        self.assertIn("archive: size", "\n".join(self.verify(release)))
        archive.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        self.assertIn("archive: sha256 does not match", "\n".join(self.verify(release)))
        archive.unlink()
        self.assertIn("archive: file test-mod-1.0.0" + ".7z is missing", "\n".join(self.verify(release)))

    @NEEDS_7Z
    def test_archive_entry_set_must_match_the_manifest(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        stage = self.tmp / "stage"
        shutil.copytree(self.client, stage / "client")
        write_files(stage / "client", {"extra.txt": "not in the manifest", "d2r-client.exe": "different size!"})
        (stage / "client" / "stray-dir").mkdir()
        archive = release / ("test-mod-1.0.0" + ".7z")
        archive.unlink()
        package_release._run_sevenzip(SEVENZIP, stage, archive)

        def edit(manifest):
            manifest["archive"].update(size=archive.stat().st_size, sha256=common.sha256_file(archive))
        self.mutate(release, edit)
        text = "\n".join(self.verify(release))
        self.assertIn("archive: 'client/extra.txt' is not in the manifest", text)
        self.assertIn("archive: 'client/d2r-client.exe' has size 15", text)
        self.assertIn("archive: 'client/mods/test-mod/mod.toml' is missing", text)
        self.assertIn("archive: directory 'client/stray-dir' is not in the manifest", text)
        self.assertIn("archive: empty directory 'client/mods/test-mod/data/empty' is missing", text)

    def test_invalid_toml_in_mod_toml_fails_verification(self):
        self.replace_object(self.release, "client/mods/test-mod/mod.toml", b'id = "test-mod\nversion = = 1\n')
        text = self.problems()
        self.assertIn("mod.toml of 'test-mod'", text)
        self.assertIn("is not valid TOML", text)

    def test_non_utf8_mod_toml_fails_verification(self):
        self.replace_object(self.release, "client/mods/test-mod/mod.toml", b'id = "test-mod"\nversion = "\xff\xfe"\n')
        text = self.problems()
        self.assertIn("mod.toml of 'test-mod'", text)
        self.assertIn("is not valid UTF-8", text)

    def test_valid_replacement_mod_toml_still_passes(self):
        self.replace_object(self.release, "client/mods/test-mod/mod.toml", b'id = "test-mod"\nversion = "1.0.0"\n# x\n')
        self.assertEqual(self.verify(self.release), [])

    @NEEDS_7Z
    def test_rebuilt_archive_from_the_objects_passes(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        self.rebuild_archive(release)
        self.assertEqual(self.verify(release), [])

    @NEEDS_7Z
    def test_archive_member_with_divergent_same_size_content_fails(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        size = len(b"server")

        def edit(stage):
            (stage / "client" / "d2-server.exe").write_bytes(b"X" * size)
        self.rebuild_archive(release, edit)
        text = "\n".join(self.verify(release))
        self.assertIn("archive: 'client/d2-server.exe' content does not match its manifest sha256", text)
        self.assertNotIn("has size", text)
        self.assertEqual(text.count("content does not match"), 1)

    @NEEDS_7Z
    def test_archive_with_a_duplicate_member_fails(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")

        def edit(stage):
            (stage / "client" / "zz-copy.bin").write_bytes(b"x" * len(b"client"))

        def after(archive, stage):
            subprocess.run([SEVENZIP, "rn", str(archive), "client/zz-copy.bin", "client/d2r-client.exe"], check=True,
                           capture_output=True)
        self.rebuild_archive(release, edit, after_pack=after)
        text = "\n".join(self.verify(release))
        self.assertIn("archive: 'client/d2r-client.exe' is listed twice", text)

    @NEEDS_7Z
    def test_archive_with_a_symlink_or_special_member_fails(self):
        for label, make in (("symlink", lambda p: os.symlink("d2-server.exe", p)), ("FIFO", os.mkfifo)):
            with self.subTest(kind=label):
                release = self.package(archive=True, out=self.tmp / f"with-{label}")

                def edit(stage, make=make):
                    target = stage / "client" / "d2r-client.exe"
                    target.unlink()
                    make(target)
                self.rebuild_archive(release, edit, pack_args=["-snl"])
                text = "\n".join(self.verify(release))
                self.assertIn(f"archive: 'client/d2r-client.exe' is a {label}", text)
                self.assertIn("only files and directories may ship", text)

    @NEEDS_7Z
    def test_archive_of_many_mixed_files_streams_in_listing_order(self):
        extra = {f"data/f{i}.{ext}": (str(i) * (i * 7919 % 4000)) for i, ext in
                 enumerate(["txt", "bin", "json", "dat", "txt", "zz", "a"] * 8)}
        make_mod(self.mods, "test-mod", extra=extra)
        release = self.package(archive=True, out=self.tmp / "mixed")
        self.assertEqual(self.verify(release), [])
        self.replace_object(release, "client/mods/test-mod/data/f3.dat", b"y" * len(extra["data/f3.dat"]))
        self.assertIn("'client/mods/test-mod/data/f3.dat' content does not match", "\n".join(self.verify(release)))

    def test_member_type_letters_are_named(self):
        entry = common.ArchiveEntry("client/x", 0, False, "l")
        problems = []
        self.assertTrue(verify_package._check_archive_members([entry], problems))
        self.assertEqual(problems, ["archive: 'client/x' is a symlink, only files and directories may ship"])

    def test_unsafe_member_paths_stop_extraction_checks(self):
        problems = []
        listing = [common.ArchiveEntry("client", 0, True, "d"), common.ArchiveEntry("client/../evil", 3, False, "-"),
                   common.ArchiveEntry("/abs", 1, False, "-")]
        self.assertTrue(verify_package._check_archive_members(listing, problems))
        self.assertEqual(len(problems), 2)
        self.assertTrue(all("unsafe segment" in p or "absolute" in p for p in problems))

    @NEEDS_7Z
    def test_archive_manifest_entry_rules(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        self.mutate(release, lambda m: m["archive"].update({"name": "other.7z"}))
        self.assertIn("archive.name 'other.7z'", "\n".join(self.verify(release)))
        self.mutate(release, lambda m: m["archive"].update({"path": "elsewhere/x.7z"}))
        self.assertIn("archive.path 'elsewhere/x.7z' should be", "\n".join(self.verify(release)))

    @NEEDS_7Z
    def test_unreadable_archive_is_reported(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        (release / ("test-mod-1.0.0" + ".7z")).write_bytes(b"not an archive")
        self.mutate(release, lambda m: m["archive"].update(
            size=14, sha256=common.sha256_bytes(b"not an archive")))
        self.assertIn("archive: 7z l failed", "\n".join(self.verify(release)))

    @NEEDS_7Z
    def test_missing_sevenzip_binary_is_reported(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        with self.assertRaises(common.ReleaseError):
            self.verify(release, sevenzip="no-such-7z-binary")

    def test_archive_is_not_required_without_one(self):
        self.assertNotIn("archive", json.loads((self.release / "release-manifest.json").read_text()))
        self.assertEqual(self.verify(self.release), [])

    def test_manifest_must_be_json(self):
        (self.release / "release-manifest.json").write_text("{")
        self.assertIn("not valid JSON", self.problems())
        (self.release / "release-manifest.json").write_text("[]")
        self.assertIn("must be a JSON object", self.problems())

    def test_verified_release_survives_a_second_mod(self):
        make_mod(self.mods, "test-mod-extra", extra={"data/more.txt": "m"})
        release = self.package(out=self.tmp / "two-mods")
        self.assertEqual(self.verify(release), [])

    # ------------------------------------------------------------ helpers for the release gates

    def add_dev_mod(self, release, component=True, files=True, empty_dir=False):
        def edit(manifest):
            if component:
                manifest["components"]["mods"].append(
                    {"id": DEV_MOD, "version": "1.0.0", "dir": f"client/mods/{DEV_MOD}"})
            if empty_dir:
                manifest["emptyDirs"].append(f"client/mods/{DEV_MOD}/data")
        if files:
            self.add_release_file(release, f"client/mods/{DEV_MOD}/mod.toml", mod_toml(DEV_MOD).encode())
        self.mutate(release, edit)

    def add_login(self, release, mod="test-mod", login=None, backdrop=None, logo=None, skip=()):
        data = login if isinstance(login, bytes) else json.dumps(login or LOGIN_JSON).encode()
        base = f"client/mods/{mod}"
        self.add_release_file(release, f"{base}/client.json", data)
        for name, blob, default in (("backdrop", backdrop, spa1_bytes(64, 32)), ("logo", logo, spa1_bytes(32, 16))):
            if name not in skip:
                self.add_release_file(release, f"{base}/assets/{name}.sprite", blob if blob is not None else default)

    def lock_for(self, release, files, name="test-items", mod="test-mod", lock_path=None):
        """Adds `files` ({relative path: bytes}) to `mod` plus its assets.lock.json; returns the lock dict."""
        entries = []
        for rel, data in sorted(files.items()):
            self.add_release_file(release, f"client/mods/{mod}/{rel}", data)
            entries.append({"path": rel, "sha256": common.sha256_bytes(data), "size": len(data)})
        lock = {"schemaVersion": 1, "set": name, "counts": {"files": len(entries)}, "files": entries}
        self.write_lock(release, lock, lock_path or f"client/mods/{mod}/{common.ASSET_LOCK}")
        return lock

    def write_lock(self, release, lock, path=f"client/mods/test-mod/{common.ASSET_LOCK}"):
        self.add_release_file(release, path, lock if isinstance(lock, bytes) else json.dumps(lock).encode())

    def add_declared_mod(self, release, mod_id):
        self.add_release_file(release, f"client/mods/{mod_id}/mod.toml", mod_toml(mod_id).encode())
        self.mutate(release, lambda m: m["components"]["mods"].append(
            {"id": mod_id, "version": "1.0.0", "dir": f"client/mods/{mod_id}"}))

    # ------------------------------------------------------------ channel and the stable dev-menu gate

    def test_unknown_channel_fails(self):
        self.assertIn("channel 'nightly' is not one of the brand channels", self.problems(channel="nightly"))
        self.assertEqual(self.verify(self.release, channel="test"), [])

    def test_stable_refuses_a_dev_mod_component(self):
        self.add_dev_mod(self.release, files=False)
        self.assertIn(f"stable: components.mods lists the dev-only mod '{DEV_MOD}'", self.problems())
        self.assertNotIn("stable:", self.problems(channel="test"))

    def test_stable_refuses_dev_mod_files(self):
        self.add_release_file(self.release, f"client/mods/{DEV_MOD}/data/menu.txt", b"menu")
        self.assertIn(f"stable: file 'client/mods/{DEV_MOD}/data/menu.txt' belongs to the dev-only mod", self.problems())
        self.assertEqual(self.verify(self.release, channel="test"), [])

    def test_stable_refuses_dev_mod_empty_dirs(self):
        self.mutate(self.release, lambda m: m["emptyDirs"].append(f"client/mods/{DEV_MOD}/data"))
        self.assertIn(f"stable: emptyDirs 'client/mods/{DEV_MOD}/data' belongs to the dev-only mod", self.problems())
        self.assertEqual(self.verify(self.release, channel="test"), [])

    def test_stable_refuses_a_dev_mod_in_required_mods(self):
        brand = make_brand(requiredMods=["test-mod", DEV_MOD])
        self.assertIn(f"stable: brand requiredMods lists the dev-only mod '{DEV_MOD}'",
                      "\n".join(self.verify(self.release, brand=brand)))
        self.assertNotIn("stable:", "\n".join(self.verify(self.release, brand=brand, channel="test")))

    def test_a_full_dev_mod_passes_only_outside_stable(self):
        self.add_dev_mod(self.release, empty_dir=True)
        self.assertEqual(self.verify(self.release, channel="test"), [])
        self.assertEqual(self.problems().count("stable:"), 3)

    @NEEDS_7Z
    def test_stable_refuses_a_dev_mod_archive_member(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")

        def edit(stage):
            write_files(stage / "client" / "mods" / DEV_MOD, {"menu.txt": "menu"})
        self.rebuild_archive(release, edit)
        member = f"client/mods/{DEV_MOD}/menu.txt"
        self.assertIn(f"archive: '{member}' belongs to the dev-only mod '{DEV_MOD}'", "\n".join(self.verify(release)))
        self.assertNotIn("dev-only", "\n".join(self.verify(release, channel="test")))

    # ------------------------------------------------------------ private keys and certificates

    def test_private_key_inside_any_object_fails(self):
        for kind in ("", "RSA ", "EC "):
            with self.subTest(kind=kind):
                release = self.package(out=self.tmp / f"key-{len(kind)}")
                self.add_release_file(release, "client/mods/test-mod/data/blob.txt", b"x\n" + private_key_pem(kind))
                text = "\n".join(self.verify(release))
                self.assertIn("holds a private key (client/mods/test-mod/data/blob.txt)", text)

    def test_private_key_header_split_across_the_read_chunks_is_found(self):
        pem = private_key_pem()
        self.add_release_file(self.release, "client/mods/test-mod/data/big.bin", b"\0" * ((1 << 20) - 10) + pem)
        self.assertIn("holds a private key", self.problems())

    def test_key_files_are_refused_by_name(self):
        for name in ("signing.KEY", "bundle.p12", "bundle.PFX", "signing.p8"):
            with self.subTest(name=name):
                release = self.package(out=self.tmp / f"name-{name}")
                self.add_release_file(release, f"client/mods/test-mod/data/{name}", b"opaque")
                self.assertIn(f"'client/mods/test-mod/data/{name}' is a key file", "\n".join(self.verify(release)))

    def test_certificate_files_must_be_certificate_pem(self):
        for suffix in (".pem", ".crt", ".CER"):
            with self.subTest(suffix=suffix):
                release = self.package(out=self.tmp / f"cert{suffix}")
                path = f"client/mods/test-mod/data/ca{suffix}"
                self.add_release_file(release, path, CERT_PEM)
                self.assertEqual(self.verify(release), [])
                self.add_release_file(release, path, b"not a certificate")
                self.assertIn(path, "\n".join(self.verify(release)))

    def test_certificate_file_with_a_key_block_fails(self):
        self.add_release_file(self.release, "client/mods/test-mod/data/ca.pem", CERT_PEM + private_key_pem())
        self.assertIn("client/mods/test-mod/data/ca.pem holds a private key", self.problems())

    def test_oversized_certificate_file_fails_without_a_full_read(self):
        data = CERT_PEM + b"#" * common.MAX_REALM_CA_BYTES
        self.add_release_file(self.release, "client/mods/test-mod/data/ca.pem", data)
        self.assertIn(f"is {len(data)} bytes, over the {common.MAX_REALM_CA_BYTES} byte limit", self.problems())

    # ------------------------------------------------------------ realm CA

    def realm_brand(self, **changes):
        return make_brand(realm={**REALM, **changes})

    def test_realm_ca_listed_and_valid_passes(self):
        self.add_release_file(self.release, common.REALM_CA_PATH, CERT_PEM)
        self.assertEqual(self.verify(self.release, brand=self.realm_brand()), [])

    def test_realm_ca_problems_are_reported_once(self):
        self.add_release_file(self.release, common.REALM_CA_PATH, b"garbage")
        lines = self.verify(self.release, brand=self.realm_brand())
        self.assertEqual(len([line for line in lines if line.startswith(common.REALM_CA_PATH)]), 1, lines)

    def test_missing_realm_ca_fails(self):
        self.assertIn(f"realm: caCert '{common.REALM_CA_PATH}' is not a listed file",
                      "\n".join(self.verify(self.release, brand=self.realm_brand())))

    def test_private_key_at_the_realm_ca_path_fails(self):
        self.add_release_file(self.release, common.REALM_CA_PATH, CERT_PEM + private_key_pem("EC "))
        text = "\n".join(self.verify(self.release, brand=self.realm_brand()))
        self.assertIn(f"{common.REALM_CA_PATH} holds a private key", text)
        self.assertIn(f"holds a private key ({common.REALM_CA_PATH})", text)

    def test_oversized_realm_ca_fails(self):
        data = CERT_PEM + b"#" * common.MAX_REALM_CA_BYTES
        self.add_release_file(self.release, common.REALM_CA_PATH, data)
        self.assertIn("byte limit", "\n".join(self.verify(self.release, brand=self.realm_brand())))

    def test_realm_ca_outside_client_fails(self):
        brand = self.realm_brand(caCert="realm/realm-ca.pem")
        self.assertIn("realm: caCert 'realm/realm-ca.pem' must be a path under client/",
                      "\n".join(self.verify(self.release, brand=brand)))

    def test_realm_ca_without_a_certificate_suffix_is_still_validated(self):
        path = "client/realm/ca-root.txt"
        self.add_release_file(self.release, path, b"not a certificate")
        self.assertIn(path, "\n".join(self.verify(self.release, brand=self.realm_brand(caCert=path))))
        self.add_release_file(self.release, path, CERT_PEM)
        self.assertEqual(self.verify(self.release, brand=self.realm_brand(caCert=path)), [])

    def test_brand_without_a_realm_or_ca_needs_none(self):
        self.assertEqual(self.verify(self.release, brand=self.realm_brand(caCert=None)), [])
        self.assertEqual(self.verify(self.release), [])

    # ------------------------------------------------------------ login branding

    def test_login_brand_with_valid_sprites_passes(self):
        self.add_login(self.release)
        self.assertEqual(self.verify(self.release, require_login_brand=("test-mod",)), [])

    def test_required_login_brand_without_client_json_fails(self):
        self.assertIn("login brand: required mod 'test-mod' has no client.json",
                      self.problems(require_login_brand=("test-mod",)))
        self.assertIn("required mod 'other' has no client.json", self.problems(require_login_brand=("other",)))
        self.assertEqual(self.verify(self.release), [])

    def test_login_brand_sprite_missing_from_the_manifest_fails(self):
        self.add_login(self.release, skip=("logo",))
        text = self.problems()
        self.assertIn("client/mods/test-mod/assets/logo.sprite", text)
        self.assertIn("is not a listed file", text)
        self.assertNotIn("backdrop.sprite", text)

    def test_login_brand_sprite_header_rules(self):
        wide = common.MAX_LOGIN_DIM + 8
        good = spa1_bytes(8, 8)
        cases = {
            "bad magic": (b"NOPE" + good[4:], "is not SpA1"),
            "short": (b"tiny", "header needs"),
            "truncated": (spa1_bytes(64, 32)[:80], "inconsistent header"),
            "too wide": (spa1_bytes(wide, 8), f"over {common.MAX_LOGIN_DIM}"),
            "too tall": (spa1_bytes(8, wide), f"over {common.MAX_LOGIN_DIM}"),
        }
        for label, (blob, expected) in cases.items():
            with self.subTest(case=label):
                release = self.package(out=self.tmp / f"sprite-{label.replace(' ', '-')}")
                self.add_login(release, backdrop=blob)
                text = "\n".join(self.verify(release))
                self.assertIn("backdrop of test-mod/client.json", text)
                self.assertIn(expected, text)

    def test_login_brand_frame_out_of_range_fails(self):
        login = copy.deepcopy(LOGIN_JSON)
        login["login"]["logo"]["frame"] = 3
        self.add_login(self.release, login=login, logo=spa1_bytes(64, 16, frames=2))
        self.assertIn("uses frame 3 but has 2", self.problems())
        login["login"]["logo"]["frame"] = 1
        self.add_login(self.release, login=login, logo=spa1_bytes(64, 16, frames=2))
        self.assertEqual(self.verify(self.release, require_login_brand=("test-mod",)), [])

    def test_login_brand_sprite_over_the_size_limit_fails(self):
        blob = spa1_bytes(common.MAX_LOGIN_DIM, 1100)
        self.assertGreater(len(blob), common.MAX_SPRITE_BYTES)
        self.add_login(self.release, backdrop=blob)
        self.assertIn(f"over the {common.MAX_SPRITE_BYTES} byte limit", self.problems())

    def test_login_brand_missing_pieces_fail_when_required(self):
        cases = {
            "logo": lambda login: login["login"].pop("logo"),
            "backdrop": lambda login: login["login"].pop("backdrop"),
            "serviceName": lambda login: login["login"].pop("serviceName"),
            "blank serviceName": lambda login: login["login"].update(serviceName="  "),
            "no login": lambda login: login.pop("login"),
        }
        for label, edit in cases.items():
            with self.subTest(case=label):
                release = self.package(out=self.tmp / f"login-{label.replace(' ', '-')}")
                login = copy.deepcopy(LOGIN_JSON)
                edit(login)
                self.add_login(release, login=login)
                problems = self.verify(release, require_login_brand=("test-mod",))
                self.assertTrue(any("must hold a valid login backdrop, logo and serviceName" in p for p in problems),
                                problems)

    def test_partial_login_brand_is_fine_when_not_required(self):
        login = copy.deepcopy(LOGIN_JSON)
        login["login"].pop("logo")
        self.add_login(self.release, login=login, skip=("logo",))
        self.assertEqual(self.verify(self.release), [])

    def test_malformed_client_json_fails_even_when_not_required(self):
        for label, blob in (("syntax", b"{"), ("bytes", b"\xff\xfe"), ("key", b'{"surprise": 1}'),
                            ("big", b" " * (common.MAX_CLIENT_JSON_BYTES + 1))):
            with self.subTest(case=label):
                release = self.package(out=self.tmp / f"cj-{label}")
                self.add_release_file(release, "client/mods/test-mod/client.json", blob)
                self.assertIn("client/mods/test-mod/client.json: ", "\n".join(self.verify(release)))

    def test_client_json_in_another_declared_mod_is_checked_by_its_own_path(self):
        self.add_declared_mod(self.release, "other-mod")
        self.add_login(self.release, mod="other-mod")
        self.assertEqual(self.verify(self.release, require_login_brand=("other-mod",)), [])
        self.assertIn("required mod 'test-mod' has no client.json", self.problems(require_login_brand=("test-mod",)))

    # ------------------------------------------------------------ asset locks

    def test_matching_asset_lock_passes(self):
        self.lock_for(self.release, {"assets/a.bin": b"alpha", "assets/b/c.bin": b"gamma-gamma"})
        self.assertEqual(self.verify(self.release, require_asset_locks=("test-items",)), [])

    def test_required_asset_lock_missing_fails(self):
        self.assertIn("asset lock: required set 'test-items' has no valid assets.lock.json",
                      self.problems(require_asset_locks=("test-items",)))
        self.assertEqual(self.verify(self.release), [])

    def test_required_asset_set_must_match_the_lock_set(self):
        self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        text = self.problems(require_asset_locks=("test-items", "hd-other-v001"))
        self.assertIn("required set 'hd-other-v001'", text)
        self.assertNotIn("required set 'test-items'", text)

    def test_asset_lock_sha256_mismatch_fails(self):
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        lock["files"][0]["sha256"] = "7" * 64
        self.write_lock(self.release, lock)
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("'client/mods/test-mod/assets/a.bin' does not match the lock", text)
        self.assertIn("required set 'test-items'", text)

    def test_asset_lock_size_mismatch_fails(self):
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        lock["files"][0]["size"] += 1
        self.write_lock(self.release, lock)
        self.assertIn("does not match the lock", self.problems(require_asset_locks=("test-items",)))

    def test_asset_lock_naming_an_unlisted_file_fails(self):
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        lock["files"].append({"path": "assets/z.bin", "sha256": "8" * 64, "size": 3})
        self.write_lock(self.release, lock)
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("'client/mods/test-mod/assets/z.bin' is not a listed file", text)
        self.assertIn("required set", text)

    def test_malformed_asset_lock_fails_even_when_not_required(self):
        bad_set = {"schemaVersion": 1, "set": "Bad Set", "counts": {}, "files": []}
        cases = {"syntax": (b"{", "not valid JSON"), "bytes": (b"\xff", "not valid JSON"),
                 "shape": (b"{}", "must hold exactly"), "list": (b"[]", "must be a JSON object"),
                 "content": (json.dumps(bad_set).encode(), "set must match")}
        for label, (blob, expected) in cases.items():
            with self.subTest(case=label):
                release = self.package(out=self.tmp / f"lock-{label}")
                self.add_release_file(release, "client/mods/test-mod/assets.lock.json", blob)
                self.assertIn(expected, "\n".join(self.verify(release)))

    # ------------------------------------------------------------ review R2 regressions

    def test_mixed_case_sidecar_names_are_flagged_and_still_validated(self):
        login = json.dumps(LOGIN_JSON).encode()
        self.add_release_file(self.release, "client/mods/test-mod/CLIENT.JSON", login)
        text = self.problems(require_login_brand=("test-mod",))
        self.assertIn("client/mods/test-mod/CLIENT.JSON: must be spelled exactly client/mods/test-mod/client.json", text)
        self.assertIn("required mod 'test-mod' has no client.json", text)
        self.add_release_file(self.release, "client/mods/test-mod/CLIENT.JSON", b"{")
        self.assertIn("client/mods/test-mod/CLIENT.JSON: client.json is not valid JSON", self.problems())

    def test_mixed_case_asset_lock_is_flagged_validated_and_never_satisfies_the_requirement(self):
        path = "client/mods/test-mod/ASSETS.LOCK.JSON"
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"}, lock_path=path)
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn(f"{path}: must be spelled exactly client/mods/test-mod/assets.lock.json", text)
        self.assertIn("required set 'test-items'", text)
        lock["files"][0]["size"] += 1
        self.write_lock(self.release, lock, path)
        self.assertIn(f"{path}: 'client/mods/test-mod/assets/a.bin' does not match the lock", self.problems())

    def test_mixed_case_directories_are_flagged(self):
        self.add_release_file(self.release, "client/Mods/test-mod/client.json", json.dumps(LOGIN_JSON).encode())
        self.assertIn("client/Mods/test-mod/client.json: must be spelled exactly", self.problems())
        self.add_release_file(self.release, "client/mods/Test-Mod/assets.lock.json", b"{")
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("mod 'Test-Mod' is not in components.mods (declared as 'test-mod')", text)
        self.assertIn("client/mods/Test-Mod/assets.lock.json: not valid JSON", text)

    def test_undeclared_mod_sidecars_never_satisfy_the_requirements(self):
        self.add_login(self.release, mod="ghost-mod")
        self.lock_for(self.release, {"assets/a.bin": b"alpha"}, mod="ghost-mod")
        text = self.problems(require_login_brand=("ghost-mod",), require_asset_locks=("test-items",))
        self.assertIn("client/mods/ghost-mod/client.json: mod 'ghost-mod' is not in components.mods", text)
        self.assertIn("client/mods/ghost-mod/assets.lock.json: mod 'ghost-mod' is not in components.mods", text)
        self.assertIn("required mod 'ghost-mod' has no client.json among its declared mods", text)
        self.assertIn("required set 'test-items'", text)
        self.assertIn("not in components.mods", self.problems())

    def test_undeclared_mod_sidecar_contents_are_still_validated(self):
        self.add_release_file(self.release, "client/mods/ghost-mod/client.json", b"{")
        self.assertIn("client/mods/ghost-mod/client.json: client.json is not valid JSON", self.problems())

    def test_duplicate_json_keys_in_an_asset_lock_fail(self):
        entry = {"path": "assets/a.bin", "sha256": common.sha256_bytes(b"alpha"), "size": 5}
        good = json.dumps({"schemaVersion": 1, "set": "test-items", "counts": {"files": 1}, "files": [entry]})
        cases = {"top level": good.replace('"set": "test-items"', '"set": "test-items", "set": "hd-other-v001"'),
                 "nested": good.replace('"files": 1', '"files": 1, "files": 2'),
                 "in a file entry": good.replace('"size": 5', '"size": 5, "size": 6')}
        self.add_release_file(self.release, "client/mods/test-mod/assets/a.bin", b"alpha")
        for label, text in cases.items():
            with self.subTest(case=label):
                self.write_lock(self.release, text.encode())
                found = self.problems(require_asset_locks=("test-items", "hd-other-v001"))
                self.assertIn("not valid JSON (duplicate JSON key", found)
                self.assertIn("required set 'test-items'", found)

    def test_non_finite_numbers_in_an_asset_lock_fail(self):
        self.write_lock(self.release, b'{"schemaVersion": NaN}')
        self.assertIn("not valid JSON (non-finite number NaN)", self.problems())

    def test_deeply_nested_json_is_a_problem_not_a_crash(self):
        deep = b"[" * 200000 + b"]" * 200000
        self.write_lock(self.release, deep)
        self.assertIn("assets.lock.json: not valid JSON (nested too deeply)", self.problems())
        self.add_release_file(self.release, "client/mods/test-mod/client.json", b'{"login": ' + deep + b"}")
        self.assertIn("client/mods/test-mod/client.json: client.json is not valid JSON: nested too deeply", self.problems())

    def test_asset_lock_counts_must_match_the_listed_files(self):
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        lock["counts"] = {"files": 2}
        self.write_lock(self.release, lock)
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("counts.files 2 != 1 listed files", text)
        self.assertIn("required set 'test-items'", text)
        lock["counts"]["files"] = 1
        self.write_lock(self.release, lock)
        self.assertEqual(self.verify(self.release, require_asset_locks=("test-items",)), [])

    def test_the_same_asset_set_in_two_locks_is_ambiguous(self):
        self.add_declared_mod(self.release, "other-mod")
        self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        self.lock_for(self.release, {"assets/b.bin": b"beta"}, mod="other-mod")
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("asset lock: set 'test-items' is declared by 2 locks", text)
        self.assertIn("required set 'test-items'", text)
        self.assertIn("is declared by 2 locks", self.problems())

    def test_distinct_asset_sets_in_two_mods_both_verify(self):
        self.add_declared_mod(self.release, "other-mod")
        self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        self.lock_for(self.release, {"assets/b.bin": b"beta"}, name="hd-other-v001", mod="other-mod")
        self.assertEqual(self.verify(self.release, require_asset_locks=("test-items", "hd-other-v001")), [])

    def with_launcher(self, name="launcher"):
        win = self.tmp / f"{name}.exe"
        win.write_bytes(b"win")
        release = self.package(launcher_win=win, launcher_version="0.1.0", out=self.tmp / name)
        return release, release / "launcher" / "0.1.0" / "Test-Mod-Launcher.exe"

    def test_launcher_binary_with_a_private_key_fails(self):
        release, binary = self.with_launcher()
        data = b"MZ" + private_key_pem("RSA ")
        binary.write_bytes(data)
        self.mutate(release, lambda m: m["launcher"]["windows-x64"].update(
            size=len(data), sha256=common.sha256_bytes(data)))
        self.assertIn("launcher.windows-x64: file Test-Mod-Launcher.exe holds a private key",
                      "\n".join(self.verify(release)))

    def test_symlinked_launcher_binary_fails(self):
        release, binary = self.with_launcher()
        outside = self.tmp / "outside.exe"
        outside.write_bytes(b"win")
        binary.unlink()
        os.symlink(outside, binary)
        self.assertIn("launcher.windows-x64: file Test-Mod-Launcher.exe is a symlink",
                      "\n".join(self.verify(release)))

    @NEEDS_7Z
    def test_symlinked_archive_fails(self):
        release = self.package(archive=True, out=self.tmp / "with-archive")
        archive = release / ("test-mod-1.0.0" + ".7z")
        outside = self.tmp / "outside.7z"
        outside.write_bytes(archive.read_bytes())
        archive.unlink()
        os.symlink(outside, archive)
        self.assertIn(f"archive: file {archive.name} is a symlink", "\n".join(self.verify(release)))

    def test_symlinked_object_fails(self):
        path = self.object_path()
        outside = self.tmp / "outside.bin"
        outside.write_bytes(path.read_bytes())
        path.unlink()
        os.symlink(outside, path)
        text = self.problems()
        self.assertIn(f"objects/{path.parent.name}/{path.name}: is a symlink, only regular files may ship", text)
        self.assertNotIn("content does not match", text)

    def test_symlinked_object_is_never_read_by_the_content_gates(self):
        rel = "client/mods/test-mod/client.json"
        self.add_login(self.release)
        manifest = self.manifest(self.release)
        digest = next(f["sha256"] for f in manifest["files"] if f["path"] == rel)
        path = self.release / "objects" / digest[:2] / digest
        outside = self.tmp / "outside.json"
        outside.write_bytes(path.read_bytes())
        path.unlink()
        os.symlink(outside, path)
        text = self.problems(require_login_brand=("test-mod",))
        self.assertIn("is a symlink", text)
        self.assertIn("must hold a valid login backdrop, logo and serviceName", text)

    def test_login_brand_sprite_with_a_zero_dimension_fails(self):
        for label, blob in (("height", spa1_bytes(64, 0)), ("width", spa1_bytes(0, 8))):
            with self.subTest(case=label):
                release = self.package(out=self.tmp / f"zero-{label}")
                self.add_login(release, backdrop=blob)
                text = "\n".join(self.verify(release))
                self.assertIn("backdrop of test-mod/client.json", text)
                self.assertTrue("zero dimension" in text or "inconsistent header" in text, text)
        release = self.package(out=self.tmp / "zero-height-only")
        self.add_login(release, backdrop=spa1_bytes(64, 0))
        self.assertIn("has a zero dimension (64x0, 1 frames)", "\n".join(self.verify(release)))

    # ------------------------------------------------------------ review R2 re-check regressions

    def add_release_files(self, release, files):
        """Adds many `client/...` files ({path: bytes}) with one manifest rewrite."""
        entries = []
        for rel, data in files.items():
            digest = common.sha256_bytes(data)
            target = release / "objects" / digest[:2] / digest
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            entries.append({"path": rel, "size": len(data), "sha256": digest})

        def edit(manifest):
            files_list = sorted([*manifest["files"], *entries], key=lambda f: f["path"])
            manifest["files"] = files_list
            manifest["fileCount"] = len(files_list)
            manifest["totalSize"] = sum(f["size"] for f in files_list)
        self.mutate(release, edit)

    def hd_set(self, pairs=110, **lock_changes):
        """A hd-items-v005 lock and its files: `pairs` .sprite files, each with its .lowend.sprite twin."""
        prefix = "data/hd/global/ui/items/"
        files = {}
        for i in range(pairs):
            files[f"{prefix}item{i:03}.sprite"] = f"full-{i}".encode()
            files[f"{prefix}item{i:03}.lowend.sprite"] = f"low-{i}".encode()
        lock = {"schemaVersion": 1, "set": "hd-items-v005",
                "counts": {"visuals": 494, "selected": 96, "native": 398, "shrines": 20, "wired": 110, "unwired": 6,
                           "files": len(files)},
                "files": [{"path": p, "sha256": common.sha256_bytes(d), "size": len(d)} for p, d in sorted(files.items())]}
        lock.update(lock_changes)
        return lock, {f"client/mods/test-mod/{p}": d for p, d in files.items()}

    def install_hd_set(self, release, lock, files):
        self.add_release_files(release, files)
        self.write_lock(release, lock)

    def test_asset_lock_without_counts_files_fails(self):
        lock = self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        lock["counts"] = {"items": 1}
        self.write_lock(self.release, lock)
        text = self.problems(require_asset_locks=("test-items",))
        self.assertIn("counts.files None != 1 listed files", text)
        self.assertIn("required set 'test-items'", text)
        lock["counts"] = {}
        self.write_lock(self.release, lock)
        self.assertIn("counts.files None != 1 listed files", self.problems())

    def test_full_hd_items_lock_passes(self):
        lock, files = self.hd_set()
        self.assertEqual(len(lock["files"]), 220)
        self.install_hd_set(self.release, lock, files)
        self.assertEqual(self.verify(self.release, require_asset_locks=("hd-items-v005",)), [])

    def test_partial_hd_items_lock_fails(self):
        self.lock_for(self.release, {"data/hd/global/ui/items/a.sprite": b"alpha"}, name="hd-items-v005")
        text = self.problems(require_asset_locks=("hd-items-v005",))
        self.assertIn("set 'hd-items-v005' counts must be exactly", text)
        self.assertIn("must hold exactly 110 .sprite files", text)
        self.assertIn("required set 'hd-items-v005'", text)

    def test_hd_items_lock_with_wrong_counts_fails(self):
        lock, files = self.hd_set()
        lock["counts"]["wired"] = 111
        self.install_hd_set(self.release, lock, files)
        text = self.problems(require_asset_locks=("hd-items-v005",))
        self.assertIn("counts must be exactly", text)
        self.assertIn("required set 'hd-items-v005'", text)

    def test_hd_items_lock_must_pair_every_sprite_with_its_lowend_twin(self):
        lock, files = self.hd_set()
        dropped = "data/hd/global/ui/items/item007.lowend.sprite"
        lock["files"] = [f for f in lock["files"] if f["path"] != dropped]
        lock["counts"]["files"] = len(lock["files"])
        files.pop(f"client/mods/test-mod/{dropped}")
        self.install_hd_set(self.release, lock, files)
        self.assertIn("must hold exactly 110 .sprite files, each with its .lowend.sprite twin; found 110 and 109",
                      self.problems(require_asset_locks=("hd-items-v005",)))

    def test_hd_items_lock_files_must_sit_under_the_items_folder(self):
        lock, files = self.hd_set()
        stray = "data/hd/global/ui/other/item000.sprite"
        for old in ("item000.sprite",):
            files[f"client/mods/test-mod/{stray}"] = files.pop(f"client/mods/test-mod/data/hd/global/ui/items/{old}")
        for entry in lock["files"]:
            if entry["path"].endswith("items/item000.sprite"):
                entry["path"] = stray
        lock["files"].sort(key=lambda f: f["path"])
        self.install_hd_set(self.release, lock, files)
        self.assertIn("files outside data/hd/global/ui/items/*.sprite", self.problems(require_asset_locks=("hd-items-v005",)))

    def test_symlinked_objects_directory_is_refused(self):
        self.add_login(self.release)
        outside = self.tmp / "objects-elsewhere"
        shutil.move(str(self.release / "objects"), outside)
        os.symlink(outside, self.release / "objects")
        text = self.problems(require_login_brand=("test-mod",))
        self.assertIn("objects: must be a real directory, not a symlink or a file", text)
        self.assertIn("must hold a valid login backdrop, logo and serviceName", text)
        self.assertNotIn("is not valid", text)

    def test_symlinked_object_bucket_is_refused(self):
        bucket = self.object_path("client/mods/test-mod/mod.toml").parent
        outside = self.tmp / "bucket-elsewhere"
        shutil.move(str(bucket), outside)
        os.symlink(outside, bucket)
        text = self.problems()
        self.assertIn(f"objects/{bucket.name}: is a symlink, only real directories may hold objects", text)
        self.assertNotIn("object is not in the manifest", text)

    def test_symlinked_bucket_is_never_read_by_the_content_gates(self):
        self.add_login(self.release)
        manifest = self.manifest(self.release)
        digest = next(f["sha256"] for f in manifest["files"] if f["path"] == "client/mods/test-mod/client.json")
        bucket = self.release / "objects" / digest[:2]
        outside = self.tmp / "bucket-elsewhere"
        shutil.move(str(bucket), outside)
        os.symlink(outside, bucket)
        text = self.problems(require_login_brand=("test-mod",))
        self.assertIn("is a symlink", text)
        self.assertIn("must hold a valid login backdrop, logo and serviceName", text)

    def test_symlinked_mod_toml_object_is_refused_before_it_is_read(self):
        rel = "client/mods/test-mod/mod.toml"
        self.replace_object(self.release, rel, b'id = "other"\nversion = "9"\n')
        path = self.object_path(rel)
        outside = self.tmp / "mod-elsewhere.toml"
        outside.write_bytes(path.read_bytes())
        path.unlink()
        os.symlink(outside, path)
        text = self.problems()
        self.assertIn("is a symlink, only regular files may ship", text)
        self.assertNotIn("mod.toml of", text)
        self.assertNotIn("has id 'other'", text)

    def test_sums_never_opens_symlinked_object_target(self):
        from unittest import mock
        rel = "client/mods/test-mod/mod.toml"
        path = self.object_path(rel)
        outside = self.tmp / "outside-target.bin"
        outside.write_bytes(path.read_bytes())
        path.unlink()
        os.symlink(outside, path)

        real_sha256 = verify_package.common.sha256_file
        real_scan = verify_package.common.sha256_and_private_key
        opened = []

        def guarded_sha256(p):
            opened.append(Path(p))
            if Path(p).resolve() == outside.resolve():
                raise AssertionError(f"symlink target opened via sha256_file({p})")
            return real_sha256(p)

        def guarded_scan(p):
            opened.append(Path(p))
            if Path(p).resolve() == outside.resolve():
                raise AssertionError(f"symlink target opened via sha256_and_private_key({p})")
            return real_scan(p)

        with (mock.patch.object(verify_package.common, "sha256_file", side_effect=guarded_sha256),
              mock.patch.object(verify_package.common, "sha256_and_private_key", side_effect=guarded_scan)):
            text = self.problems()
        self.assertIn("SHA256SUMS:", text)
        self.assertIn("is a symlink, only regular files may ship", text)
        self.assertFalse(any(p.resolve() == outside.resolve() for p in opened))

    def test_symlinked_manifest_and_channel_preview_are_refused(self):
        outside_m = self.tmp / "outside-manifest.json"
        mpath = self.release / "release-manifest.json"
        outside_m.write_bytes(mpath.read_bytes())
        mpath.unlink()
        os.symlink(outside_m, mpath)
        text = self.problems()
        self.assertIn("release-manifest.json: cannot read (is a symlink", text)

        mpath.unlink()
        mpath.write_bytes(outside_m.read_bytes())
        outside_c = self.tmp / "outside-channel.json"
        cpath = self.release / "channel-preview.json"
        outside_c.write_bytes(cpath.read_bytes())
        cpath.unlink()
        os.symlink(outside_c, cpath)
        text = self.problems()
        self.assertIn("channel-preview.json: cannot read (is a symlink", text)

    def test_symlinked_launcher_directory_is_refused(self):
        rel_dir, _binary = self.with_launcher()
        launcher_dir = rel_dir / "launcher"
        outside = self.tmp / "outside-launcher"
        shutil.move(str(launcher_dir), outside)
        os.symlink(outside, launcher_dir)
        text = "\n".join(self.verify(rel_dir))
        self.assertIn("is a symlink, only regular files may ship", text)

    # ------------------------------------------------------------ command line

    def test_cli_channel_flag(self):
        self.add_dev_mod(self.release, empty_dir=True)
        argv = [str(self.release), "--brand", str(self.brand_file)]
        code, _, stderr = self.cli(argv, verify_package)
        self.assertEqual(code, 1)
        self.assertIn("stable: components.mods lists", stderr)
        self.assertEqual(self.cli(argv + ["--channel", "stable"], verify_package)[0], 1)
        self.assertEqual(self.cli(argv + ["--channel", "test"], verify_package)[0], 0)
        code, _, stderr = self.cli(argv + ["--channel", "nightly"], verify_package)
        self.assertEqual(code, 1)
        self.assertIn("channel 'nightly' is not one of the brand channels", stderr)

    def test_cli_require_login_brand_flag_is_repeatable(self):
        argv = [str(self.release), "--brand", str(self.brand_file)]
        self.add_login(self.release)
        self.assertEqual(self.cli(argv + ["--require-login-brand", "test-mod"], verify_package)[0], 0)
        code, _, stderr = self.cli(argv + ["--require-login-brand", "test-mod", "--require-login-brand", "other"],
                                   verify_package)
        self.assertEqual(code, 1)
        self.assertIn("required mod 'other' has no client.json", stderr)
        self.assertNotIn("required mod 'test-mod'", stderr)

    def test_cli_require_asset_lock_flag_is_repeatable(self):
        argv = [str(self.release), "--brand", str(self.brand_file)]
        self.lock_for(self.release, {"assets/a.bin": b"alpha"})
        self.assertEqual(self.cli(argv + ["--require-asset-lock", "test-items"], verify_package)[0], 0)
        code, _, stderr = self.cli(argv + ["--require-asset-lock", "test-items", "--require-asset-lock", "hd-x"],
                                   verify_package)
        self.assertEqual(code, 1)
        self.assertIn("required set 'hd-x'", stderr)
        self.assertNotIn("required set 'test-items'", stderr)


class VerifyGate(unittest.TestCase):
    """The spec's dry run: synthetic client plus exported-style mods, packaged and verified through the CLIs."""

    def test_roundtrip_with_cli_entry_points(self):
        import contextlib
        import io
        import tempfile
        with tempfile.TemporaryDirectory(prefix="release-gate-") as tmp:
            root = Path(tmp)
            testkit.make_client(root / "client")
            make_mod(root / "mods", "test-mod")
            brand_file = root / "brand.json"
            brand_file.write_text(json.dumps(make_brand()))
            sink = io.StringIO()
            with contextlib.redirect_stdout(sink), contextlib.redirect_stderr(sink):
                packed = package_release.main(["--brand", str(brand_file), "--version", "0.0.1", "--client-dir",
                                               str(root / "client"), "--mods-root", str(root / "mods"), "--out",
                                               str(root / "site-out"), "--no-archive"])
                verified = verify_package.main([str(root / "site-out" / "0.0.1"), "--brand", str(brand_file)])
            self.assertEqual((packed, verified), (0, 0), sink.getvalue())


if __name__ == "__main__":
    unittest.main()
