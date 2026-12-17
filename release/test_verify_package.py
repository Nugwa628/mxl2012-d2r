import testkit  # noqa: F401  (first: it stops bytecode files being written)

import json
import os
import shutil
import subprocess
import unittest
from pathlib import Path

import common
import package_release
import verify_package
from testkit import NEEDS_7Z, SEVENZIP, Workspace, make_brand, make_mod, write_files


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
        self.assertIn("must hold exactly", self.problems())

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
