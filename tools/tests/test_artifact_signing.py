"""tools/artifact_signing.py: the Azure Artifact Signing set-up for the launcher (docs/launcher.md "Release and signing").
No Azure calls: the account, metadata.json, credential choice, signtool lookup, the pinned dlib package and the command
that tools/sign_launcher.py runs."""
import hashlib
import io
import json
import shlex
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import artifact_signing as az  # noqa: E402

ENV = {"MXL_SIGNING_ENDPOINT": "https://weu.codesigning.azure.net/", "MXL_SIGNING_ACCOUNT": "example-account",
       "MXL_SIGNING_PROFILE": "example-profile"}


class AccountTest(unittest.TestCase):
    def test_from_environment_defaults_to_cli(self):
        acc = az.load_account(environ=ENV)
        self.assertEqual(acc, {"endpoint": ENV["MXL_SIGNING_ENDPOINT"], "account": "example-account",
                               "profile": "example-profile", "auth": "cli", "tenant": ""})

    def test_config_file_wins(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = Path(d) / "account.json"
            cfg.write_text(json.dumps({"endpoint": "https://eus.codesigning.azure.net", "account": "a", "profile": "p",
                                       "auth": "env"}), encoding="utf-8")
            acc = az.load_account(cfg, environ=ENV)
        self.assertEqual((acc["endpoint"], acc["account"], acc["auth"]), ("https://eus.codesigning.azure.net", "a", "env"))

    def test_refusals(self):
        with self.assertRaisesRegex(az.SigningError, "missing account, profile"):
            az.load_account(environ={"MXL_SIGNING_ENDPOINT": ENV["MXL_SIGNING_ENDPOINT"]})
        for bad in ("http://weu.codesigning.azure.net/", "https://weu.codesigning.azure.net.evil.example/",
                    "https://example.org/"):
            with self.assertRaisesRegex(az.SigningError, "endpoint"):
                az.load_account(environ={**ENV, "MXL_SIGNING_ENDPOINT": bad})
        with self.assertRaisesRegex(az.SigningError, "auth"):
            az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "browser"})

    def test_metadata_keeps_only_the_chosen_credential(self):
        for auth, keep in (("cli", "AzureCliCredential"), ("env", "EnvironmentCredential")):
            m = az.metadata(az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": auth}))
            self.assertEqual(m["Endpoint"], ENV["MXL_SIGNING_ENDPOINT"])
            self.assertEqual(m["CodeSigningAccountName"], "example-account")
            self.assertEqual(m["CertificateProfileName"], "example-profile")
            self.assertEqual(set(m["ExcludeCredentials"]) | {keep}, set(az.CREDENTIALS))
            self.assertNotIn(keep, m["ExcludeCredentials"])
            self.assertIn("VisualStudioCredential", m["ExcludeCredentials"])  # never another sign-in on the PC
            self.assertIn("InteractiveBrowserCredential", m["ExcludeCredentials"])

    def test_auth_problems(self):
        env_acc = az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "env"})
        self.assertIn("AZURE_CLIENT_SECRET", az.auth_problems(env_acc, environ={"AZURE_TENANT_ID": "t", "AZURE_CLIENT_ID": "c"})[0])
        self.assertEqual(az.auth_problems(env_acc, environ={"AZURE_TENANT_ID": "t", "AZURE_CLIENT_ID": "c",
                                                           "AZURE_CLIENT_SECRET": "s"}), [])
        cli_acc = az.load_account(environ=ENV)
        with tempfile.TemporaryDirectory() as d:
            self.assertIn("az", az.auth_problems(cli_acc, environ={}, which=lambda n: None, work=d)[0])
            self.assertEqual(az.auth_problems(cli_acc, environ={}, which=lambda n: "C:/az.cmd", work=d), [])
        tok_acc = az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "token"})
        self.assertIn("MXL_SIGNING_ACCESS_TOKEN", az.auth_problems(tok_acc, environ={})[0])

    def test_placeholders_are_refused(self):
        for k, v in (("MXL_SIGNING_ACCOUNT", "<ACCOUNT>"), ("MXL_SIGNING_PROFILE", "<PROFILE>")):
            with self.assertRaisesRegex(az.SigningError, "placeholder"):
                az.load_account(environ={**ENV, k: v})
        with self.assertRaisesRegex(az.SigningError, "endpoint"):
            az.load_account(environ={**ENV, "MXL_SIGNING_ENDPOINT": "https://<REGION_ENDPOINT>"})

    def test_token_auth_is_jsign_only(self):
        with self.assertRaisesRegex(az.SigningError, "Jsign only"):
            az.metadata(az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "token"}))


class ToolsTest(unittest.TestCase):
    def test_find_signtool_takes_the_newest_new_enough_sdk(self):
        with tempfile.TemporaryDirectory() as d:
            kits = Path(d)
            for v in ("10.0.19041.0", "10.0.22621.0", "10.0.26100.0", "10.0.28000.0", "tools"):
                (kits / v / "x64").mkdir(parents=True)
            for v in ("10.0.19041.0", "10.0.22621.0", "10.0.26100.0"):
                (kits / v / "x64" / "signtool.exe").write_bytes(b"MZ")
            self.assertEqual(az.find_signtool(kits, environ={}), kits / "10.0.26100.0" / "x64" / "signtool.exe")
            (kits / "10.0.22621.0" / "x64" / "signtool.exe").unlink()
            (kits / "10.0.26100.0" / "x64" / "signtool.exe").unlink()
            with self.assertRaisesRegex(az.SigningError, "no x64 signtool"):
                az.find_signtool(kits, environ={})
            own = kits / "own-signtool.exe"
            own.write_bytes(b"MZ")
            self.assertEqual(az.find_signtool(kits, environ={"MXL_SIGNTOOL": str(own)}), own)

    def test_dotnet_runtimes(self):
        class R:
            stdout = ("Microsoft.AspNetCore.App 8.0.8 [x]\nMicrosoft.NETCore.App 6.0.36 [C:\\dotnet]\n"
                      "Microsoft.NETCore.App 8.0.8 [C:\\dotnet]\n")
        self.assertEqual(az.dotnet_runtimes(run=lambda *a, **k: R()), ["6.0.36", "8.0.8"])

        def missing(*a, **k):
            raise FileNotFoundError
        self.assertEqual(az.dotnet_runtimes(run=missing), [])

    def test_install_dlib_checks_the_hash_and_takes_only_bin_x64(self):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            z.writestr("bin/x64/Azure.CodeSigning.Dlib.dll", b"MZ dlib")
            z.writestr("bin/x64/Azure.Core.dll", b"MZ core")
            z.writestr("bin/x86/Azure.CodeSigning.Dlib.dll", b"MZ x86")
            z.writestr("bin/x64/../../evil.dll", b"no")
            z.writestr("lib/net8.0/other.dll", b"no")
        data = buf.getvalue()
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaisesRegex(az.SigningError, "sha256"):
                az.install_dlib(data, d, sha="0" * 64)
            out = az.install_dlib(data, d, sha=hashlib.sha256(data).hexdigest())
            self.assertEqual(sorted(p.name for p in out.iterdir()), ["Azure.CodeSigning.Dlib.dll", "Azure.Core.dll"])
            self.assertFalse((Path(d) / "evil.dll").exists())
            self.assertEqual(out, az.dlib_dir(d))

    def test_pinned_package_is_a_net8_build(self):
        self.assertEqual(az.DLIB_PACKAGE, "Microsoft.ArtifactSigning.Client")
        self.assertRegex(az.DLIB_SHA256, r"^[0-9a-f]{64}$")
        self.assertEqual(az.DLIB_RUNTIME, "8.")


class CommandTest(unittest.TestCase):
    def test_sign_launcher_splits_the_command_into_the_signtool_call(self):
        signtool = Path(r"C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe")
        dlib = Path(r"C:\work dir\bin\x64\Azure.CodeSigning.Dlib.dll")
        meta = Path(r"C:\work dir\metadata.json")
        cmd = az.command(signtool, dlib, meta)
        # what tools/sign_launcher.py does with --command
        parts = [p[1:-1] if len(p) > 1 and p[0] == p[-1] == '"' else p for p in shlex.split(cmd, posix=False)]
        parts = [p.replace("{file}", r"C:\out\D2R-XL-2012-Downloader.exe") for p in parts]
        self.assertEqual(parts, [str(signtool), "sign", "/v", "/fd", "SHA256", "/tr", "http://timestamp.acs.microsoft.com",
                                 "/td", "SHA256", "/dlib", str(dlib), "/dmdf", str(meta),
                                 r"C:\out\D2R-XL-2012-Downloader.exe"])

    def test_metadata_file_is_written_outside_git(self):
        with tempfile.TemporaryDirectory() as d:
            p = az.write_metadata(az.load_account(environ=ENV), d)
            self.assertEqual(json.loads(p.read_text(encoding="utf-8"))["CodeSigningAccountName"], "example-account")
        self.assertEqual(az.WORK.relative_to(az.ROOT).parts[0], "work")  # git-ignored


JWT = "eyJhbGciOiJSUzI1NiJ9." + "x" * 120 + ".sig"


class Run:
    """A fake subprocess.run: records the call, answers with the given result."""
    def __init__(self, returncode=0, stdout="", stderr=""):
        self.calls, self.returncode, self.stdout, self.stderr = [], returncode, stdout, stderr

    def __call__(self, cmd, **kw):
        self.calls.append(cmd)
        return self


class TokenTest(unittest.TestCase):
    def test_cli_token_from_az(self):
        run = Run(stdout=JWT + "\n")
        acc = az.load_account(environ=ENV)
        self.assertEqual(az.access_token(acc, environ={"MXL_AZ": "/x/az"}, run=run), JWT)
        self.assertEqual(run.calls[0], ["/x/az", "account", "get-access-token", "--resource", "https://codesigning.azure.net",
                                        "--query", "accessToken", "-o", "tsv"])

    def test_cli_token_with_tenant(self):
        run = Run(stdout=JWT + "\n")
        acc = az.load_account(environ={**ENV, "MXL_SIGNING_TENANT": "contoso.onmicrosoft.com"})
        self.assertEqual(az.access_token(acc, environ={"MXL_AZ": "/x/az"}, run=run), JWT)
        self.assertEqual(run.calls[0], ["/x/az", "account", "get-access-token", "--tenant", "contoso.onmicrosoft.com",
                                        "--resource", "https://codesigning.azure.net", "--query", "accessToken", "-o", "tsv"])

    def test_cli_failure_names_the_step_not_the_output(self):
        acc = az.load_account(environ=ENV)
        with self.assertRaises(az.SigningError) as e:
            az.access_token(acc, environ={"MXL_AZ": "/x/az"}, run=Run(1, stdout="secret-ish", stderr="Please run 'az login'"))
        self.assertIn("az login", str(e.exception))
        self.assertNotIn("secret-ish", str(e.exception))

    def test_env_service_principal_and_token_auth(self):
        acc = az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "env"})
        sent = {}

        def post(url, body):
            sent["url"], sent["body"] = url, body
            return {"access_token": JWT}
        env = {"AZURE_TENANT_ID": "tenant", "AZURE_CLIENT_ID": "client", "AZURE_CLIENT_SECRET": "s3"}
        self.assertEqual(az.access_token(acc, environ=env, post=post), JWT)
        self.assertEqual(sent["url"], "https://login.microsoftonline.com/tenant/oauth2/v2.0/token")
        self.assertIn(b"scope=https%3A%2F%2Fcodesigning.azure.net%2F.default", sent["body"])
        tok = az.load_account(environ={**ENV, "MXL_SIGNING_AUTH": "token"})
        self.assertEqual(az.access_token(tok, environ={"MXL_SIGNING_ACCESS_TOKEN": JWT}), JWT)
        with self.assertRaisesRegex(az.SigningError, "not a JWT"):
            az.access_token(tok, environ={"MXL_SIGNING_ACCESS_TOKEN": "short"})


class JsignTest(unittest.TestCase):
    def test_command_as_sign_launcher_runs_it(self):
        acc = az.load_account(environ={**ENV, "MXL_SIGNING_ENDPOINT": "https://jpe.codesigning.azure.net/"})
        cmd = az.jsign_command(Path("/w/jsign-7.6.jar"), acc, java="/usr/bin/java")
        parts = [p[1:-1] if len(p) > 1 and p[0] == p[-1] == '"' else p for p in shlex.split(cmd, posix=False)]
        parts = [p.replace("{file}", "/out/D2R-XL-2012-Launcher.exe") for p in parts]
        self.assertEqual(parts, ["/usr/bin/java", "-jar", "/w/jsign-7.6.jar", "sign", "--storetype", "TRUSTEDSIGNING",
                                 "--keystore", "jpe.codesigning.azure.net", "--storepass", "env:MXL_SIGNING_TOKEN",
                                 "--alias", "example-account/example-profile", "--alg", "SHA-256",
                                 "--tsaurl", "http://timestamp.acs.microsoft.com", "--tsmode", "RFC3161",
                                 "/out/D2R-XL-2012-Launcher.exe"])

    def test_pins(self):
        self.assertEqual(az.JSIGN_VERSION, "7.6")
        for sha in (az.JSIGN_SHA256, az.OSSL_SHA256, *(r[2] for r in az.MS_ROOTS)):
            self.assertRegex(sha, r"^[0-9a-f]{64}$")
        self.assertEqual(az.TIMESTAMP_URL, "http://timestamp.acs.microsoft.com")

    def test_install_jsign_checks_the_hash(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaisesRegex(az.SigningError, "sha256"):
                az.install_jsign(b"PK jar", d, sha="0" * 64)
            p = az.install_jsign(b"PK jar", d, sha=hashlib.sha256(b"PK jar").hexdigest())
            self.assertEqual(p, az.jsign_jar(d))
            self.assertFalse(az.jsign_ok(d))  # not the pinned bytes

    def test_osslsigncode_source_is_checked_and_built_in_work(self):
        def tgz(entries):
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w:gz") as t:
                for name, data in entries:
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    t.addfile(info, io.BytesIO(data))
            return buf.getvalue()
        good = tgz([("osslsigncode-9/CMakeLists.txt", b"project(x)")])
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaisesRegex(az.SigningError, "sha256"):
                az.build_osslsigncode(good, d, sha="0" * 64)
            run = Run()

            def fake(cmd, **kw):
                run(cmd)
                if "--build" in cmd:
                    az.osslsigncode_bin(d).parent.mkdir(parents=True, exist_ok=True)
                    az.osslsigncode_bin(d).write_bytes(b"ELF")
                return run
            self.assertEqual(az.build_osslsigncode(good, d, sha=hashlib.sha256(good).hexdigest(), run=fake), az.osslsigncode_bin(d))
            self.assertEqual(run.calls[0][:2], ["cmake", "-S"])
            evil = tgz([("../evil.txt", b"no")])
            with self.assertRaises(Exception):
                az.build_osslsigncode(evil, d, sha=hashlib.sha256(evil).hexdigest(), run=fake)
            self.assertFalse((Path(d) / "evil.txt").exists())

    def test_roots_are_pinned(self):
        ders = [b"0\x82 root one", b"0\x82 root two"]
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaisesRegex(az.SigningError, "sha256"):
                az.install_roots(ders, d, system=Path(d) / "none")
            saved = az.MS_ROOTS
            try:
                az.MS_ROOTS = tuple((n, u, hashlib.sha256(x).hexdigest()) for (n, u, _), x in zip(saved, ders))
                out = az.install_roots(ders, d, system=Path(d) / "none")
            finally:
                az.MS_ROOTS = saved
            text = out.read_text(encoding="ascii")
            self.assertEqual(text.count("-----BEGIN CERTIFICATE-----"), 2)
            self.assertTrue(out.name.endswith(".crt"))


# Trimmed from real `osslsigncode 2.16 verify` output (a Microsoft-signed exe), with the subject changed to the publisher.
OSSL_OK = """Signature Index: 0  (Primary Signature)

Message digest algorithm  : SHA256
Current message digest    : BF8DA382AE07B101F4C97E2EA834752E3389667791E3395D1C466A2EC8C7B324
Calculated message digest : BF8DA382AE07B101F4C97E2EA834752E3389667791E3395D1C466A2EC8C7B324

Signer's certificate:
\t------------------
\tSigner #0:
\t\tSubject: CN=Wyrd,O=Wyrd,L=Tokyo,C=JP
\t\tIssuer : CN=Microsoft ID Verified CS EOC CA 01,O=Microsoft Corporation,C=US
\t\tSerial : 3300

Countersignatures:
\tTimestamp time: Dec  4 10:00:00 2026 GMT
\tSigning time: N/A
\tHash Algorithm: sha256
\tIssuer: CN=Microsoft Public RSA Time Stamping CA 2020,O=Microsoft Corporation,C=US

Timestamp Server Signature verification: ok
Signature verification: ok

Number of verified signatures: 1
Succeeded
"""

SIGNTOOL_OK = """Verifying: D2R-XL-2012-Launcher.exe

Signature Index: 0 (Primary Signature)
Hash of file (sha256): 0123

Signing Certificate Chain:
    Issued to: Microsoft Identity Verification Root Certificate Authority 2020
    Issued by: Microsoft Identity Verification Root Certificate Authority 2020
    Issued to: Microsoft ID Verified CS EOC CA 01
    Issued by: Microsoft ID Verified Code Signing PCA 2021
    Issued to: Wyrd
    Issued by: Microsoft ID Verified CS EOC CA 01

The signature is timestamped: Fri Dec 04 19:00:00 2026
Timestamp Verified by:
    Issued to: Microsoft Identity Verification Root Certificate Authority 2020
    Issued to: Microsoft Public RSA Time Stamping Authority

Successfully verified: D2R-XL-2012-Launcher.exe
"""


class VerifyTest(unittest.TestCase):
    def test_osslsigncode_output(self):
        f = az.parse_osslsigncode(OSSL_OK)
        self.assertEqual(f["signer"], "CN=Wyrd,O=Wyrd,L=Tokyo,C=JP")
        self.assertEqual((f["digest"], f["digestMatches"], f["timestampHash"]), ("SHA256", True, "SHA256"))
        self.assertEqual(f["timestamp"], "Dec  4 10:00:00 2026 GMT")
        self.assertTrue(f["chainValid"] and f["timestampValid"])
        self.assertEqual(az.problems_of(f), [])
        self.assertIn("publisher", az.problems_of(f, publisher="Someone Else")[0])

    def test_refusals(self):
        no_ts = az.parse_osslsigncode(OSSL_OK.split("Countersignatures:")[0] + "Signature verification: ok\n")
        self.assertTrue(any("timestamp" in p for p in az.problems_of(no_ts)))
        self.assertTrue(any("timestamp" in p for p in az.problems_of(no_ts, allow_untrusted=True)))  # always required
        bad = az.parse_osslsigncode(OSSL_OK.replace("Signature verification: ok", "Signature verification: failed"))
        self.assertTrue(any("chain" in p for p in az.problems_of(bad)))
        self.assertEqual(az.problems_of(bad, allow_untrusted=True), [])
        sha1 = az.parse_osslsigncode(OSSL_OK.replace("algorithm  : SHA256", "algorithm  : SHA1"))
        self.assertTrue(any("SHA-256" in p for p in az.problems_of(sha1)))
        self.assertEqual(az.problems_of(az.parse_osslsigncode("Unable to extract existing signature\nFailed\n")), ["not signed"])

    def test_signtool_output(self):
        f = az.parse_signtool(SIGNTOOL_OK)
        self.assertEqual((f["signer"], f["issuer"]), ("Wyrd", "Microsoft ID Verified CS EOC CA 01"))
        self.assertEqual(f["timestampIssuer"], "Microsoft Public RSA Time Stamping Authority")
        self.assertEqual(az.problems_of(f), [])

    def test_publisher_is_a_name_not_a_thumbprint(self):
        for subject, ok in (("CN=Wyrd,O=Wyrd,L=Tokyo,C=JP", True), ("O=Wyrd", True), ("Wyrd", True),
                            ("CN=Wyrdness,O=Wyrdness", False), ("CN=x,O=Not Wyrd", False), ("CN=x,OU=Wyrd", False),
                            (None, False)):
            self.assertEqual(az.publisher_ok(subject), ok, subject)


class CiTemplateTest(unittest.TestCase):
    TEMPLATE = az.ROOT / "docs" / "ci" / "artifact-signing.github.yml"

    def test_template_is_inactive_and_has_no_ids(self):
        wf = self.TEMPLATE.read_text(encoding="utf-8")
        self.assertTrue(wf.startswith("# NOT ACTIVE."))
        self.assertFalse(list((az.ROOT / ".github" / "workflows").glob("*sign*")))  # nothing signs from .github
        self.assertIn("azure/artifact-signing-action@v", wf)
        self.assertIn("timestamp-rfc3161: http://timestamp.acs.microsoft.com", wf)
        self.assertIn("tools/sign_launcher.py --exe $env:EXE --signed", wf)
        self.assertIn("id-token: write", wf)
        for line in wf.splitlines():
            key = line.split(":", 1)[0].strip()
            if key in ("client-id", "tenant-id", "subscription-id", "endpoint", "signing-account-name",
                       "certificate-profile-name"):
                self.assertRegex(line.split(":", 1)[1].strip(), r"^\$\{\{ (secrets|vars)\.[A-Z_]+ \}\}$", line)


if __name__ == "__main__":
    unittest.main()
