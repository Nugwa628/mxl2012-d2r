#!/usr/bin/env python
"""Sign the launcher with Azure Artifact Signing (formerly Trusted Signing), timestamped (docs/launcher.md "Release and
signing").

Two signers, the same account and the same checks (tools/sign_launcher.py runs the command and checks the result: same
program as the build, valid SHA-256 Authenticode signature with an RFC 3161 timestamp, publisher Wyrd):

  Linux (default there): Jsign 7.6, a pinned jar (SHA-256) in work/signing-tools run with the system java,
      --storetype TRUSTEDSIGNING --keystore <region>.codesigning.azure.net --alias <account>/<profile> --alg SHA-256
      --tsaurl http://timestamp.acs.microsoft.com --tsmode RFC3161, the access token from the signing process only.
      Verification: osslsigncode (pinned source, built in work/signing-tools) with Microsoft's roots.
  Windows (default there): signtool.exe (Windows SDK) + Microsoft's Artifact Signing dlib, /fd SHA256
      /tr http://timestamp.acs.microsoft.com /td SHA256; verification: signtool verify /pa /v.

  python -I tools/artifact_signing.py setup [--azure-cli]  fetch the pinned tools into work/signing-tools (SHA-256 checked;
                                               nothing installed on the PC); --azure-cli: the Azure CLI in a venv there
  python -I tools/artifact_signing.py check     the same checks, no download (and the account, when given)
  python -I tools/artifact_signing.py sign --exe build/launcher/Release/D2R-XL-2012-Launcher.exe --out dist-launcher
  python -I tools/artifact_signing.py sign ... --dry-run   everything up to the signing call, no token, no Azure call
  python -I tools/artifact_signing.py command   print the --command for tools/sign_launcher.py
  python -I tools/artifact_signing.py verify --exe FILE   signer subject, digest, timestamp (no Azure call)

The account is never written into git. It comes from environment variables or from --config FILE (a JSON file outside git,
for example work/signing-tools/account.json):

  MXL_SIGNING_ENDPOINT   https://<region>.codesigning.azure.net/  (the region of the Artifact Signing account; a wrong
                         region usually shows as HTTP 403)
  MXL_SIGNING_ACCOUNT    the Artifact Signing account name
  MXL_SIGNING_PROFILE    the certificate profile name
  MXL_SIGNING_AUTH       cli | env | token (default cli)
  MXL_SIGNING_TENANT     cli only, optional: the tenant for `az account get-access-token --tenant` (a guest user's
                         sign-in into the account's tenant); config key "tenant"
      cli    the Azure CLI's sign-in: `az login` (by the owner, as a user with the role "Artifact Signing Certificate
             Profile Signer" on the certificate profile) before signing. Linux: the token comes from
             `az account get-access-token --resource https://codesigning.azure.net`; Windows: AzureCliCredential.
      env    a service principal with that role: AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET set in this process
             only at run time (never saved)
      token  Linux only: an access token for https://codesigning.azure.net already in MXL_SIGNING_ACCESS_TOKEN
The token is handed to Jsign in the signing process's environment only (--storepass env:MXL_SIGNING_TOKEN); it is never
written to a file, printed or logged. On Windows every other credential of the Azure SDK chain is excluded in
metadata.json, so the dlib never picks up some other sign-in on the PC.
"""
import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
sys.path.insert(0, str(TOOLS))
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)

WORK = ROOT / "work" / "signing-tools"
# The last dlib built for .NET 8 (1.0.147 and later need the .NET 10 runtime; this PC has .NET 8).
DLIB_PACKAGE = "Microsoft.ArtifactSigning.Client"
DLIB_VERSION = "1.0.146"
DLIB_SHA256 = "7761e5d8f31e54b764da21d33cd8b0a2940e1b05526c7dfcb5e94b0431426f70"
DLIB_URL = ("https://api.nuget.org/v3-flatcontainer/{id}/{v}/{id}.{v}.nupkg")
DLIB_RUNTIME = "8."  # Microsoft.NETCore.App major version the pinned dlib needs (x64)
# Jsign 7.6 (the CLI jar, Maven Central net.jsign:jsign; the same bytes as the GitHub release asset, checked 2026-12-04).
JSIGN_VERSION = "7.6"
JSIGN_SHA256 = "6cf58aa080e7ff82656f320cff8d4a3bff30408df8766806dcba3740dd839fa5"
JSIGN_URL = "https://repo1.maven.org/maven2/net/jsign/jsign/{v}/jsign-{v}.jar"
# osslsigncode 2.16 source (GitHub release asset digest), built with the system OpenSSL; only `verify` is used.
OSSL_VERSION = "2.16"
OSSL_SHA256 = "ed22d02c600db04d3559c4c5dd2834c31e6acbbdebcadd34dca40806f8abf62c"
OSSL_URL = "https://github.com/mtrojnar/osslsigncode/releases/download/{v}/osslsigncode-{v}.tar.gz"
# Microsoft's public roots that are not in the Linux CA bundle (DER, from Microsoft's PKI repository): Artifact Signing
# certificates chain to the 2020 Identity Verification root; Microsoft's older timestamp and Windows signatures to 2010.
MS_ROOTS = (
    ("Microsoft Identity Verification Root Certificate Authority 2020",
     "https://www.microsoft.com/pkiops/certs/Microsoft%20Identity%20Verification%20Root%20Certificate%20Authority%202020.crt",
     "5367f20c7ade0e2bca790915056d086b720c33c1fa2a2661acf787e3292e1270"),
    ("Microsoft Root Certificate Authority 2010", "https://www.microsoft.com/pki/certs/MicRooCerAut_2010-06-23.crt",
     "df545bf919a2439c36983b54cdfc903dfa4f37d3996d8d84b4c31eec6f3c163e"),
)
SYSTEM_CA = Path("/etc/ssl/certs/ca-certificates.crt")
TIMESTAMP_URL = "http://timestamp.acs.microsoft.com"  # Microsoft's TSA for Artifact Signing: RFC 3161 only
RESOURCE = "https://codesigning.azure.net"  # the access token's audience
TOKEN_ENV = "MXL_SIGNING_TOKEN"  # set only in the environment of the signing process
PUBLISHER = "Wyrd"  # the organisation Microsoft validated for the account (2026-12-03): the signer's O= / CN=
MIN_SIGNTOOL_SDK = (10, 0, 22621)  # Microsoft: Windows SDK signtool 10.0.22621.755 or later
ENDPOINT_RE = re.compile(r"^https://[a-z0-9]+\.codesigning\.azure\.net/?$")
NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9-]{0,63}$")  # account and profile names (letters, digits, hyphens)

CREDENTIALS = ("EnvironmentCredential", "WorkloadIdentityCredential", "ManagedIdentityCredential",
               "SharedTokenCacheCredential", "VisualStudioCredential", "VisualStudioCodeCredential", "AzureCliCredential",
               "AzurePowerShellCredential", "AzureDeveloperCliCredential", "InteractiveBrowserCredential")
AUTH = {"cli": "AzureCliCredential", "env": "EnvironmentCredential", "token": None}
SIGNERS = ("signtool", "jsign")


class SigningError(Exception):
    pass


# ---------------------------------------------------------------- the account

def load_account(config=None, environ=None) -> dict:
    environ = os.environ if environ is None else environ
    data = json.loads(Path(config).read_text(encoding="utf-8")) if config else {}
    acc = {
        "endpoint": data.get("endpoint") or environ.get("MXL_SIGNING_ENDPOINT", ""),
        "account": data.get("account") or environ.get("MXL_SIGNING_ACCOUNT", ""),
        "profile": data.get("profile") or environ.get("MXL_SIGNING_PROFILE", ""),
        "auth": data.get("auth") or environ.get("MXL_SIGNING_AUTH", "cli"),
        # cli only: the Entra tenant to take the token from (a guest account signs into the account's tenant)
        "tenant": data.get("tenant") or environ.get("MXL_SIGNING_TENANT", ""),
    }
    missing = [k for k in ("endpoint", "account", "profile") if not acc[k]]
    if missing:
        raise SigningError("missing " + ", ".join(missing) + " (MXL_SIGNING_ENDPOINT / _ACCOUNT / _PROFILE or --config)")
    if not ENDPOINT_RE.match(acc["endpoint"]):
        raise SigningError(f"endpoint {acc['endpoint']!r} is not https://<region>.codesigning.azure.net/")
    for k in ("account", "profile"):
        if not NAME_RE.match(acc[k]):
            raise SigningError(f"{k} {acc[k]!r} is not a name (letters, digits and hyphens; a placeholder left in?)")
    if acc["auth"] not in AUTH:
        raise SigningError(f"auth {acc['auth']!r}: use " + " or ".join(AUTH))
    return acc


def metadata(acc: dict) -> dict:
    """metadata.json for the dlib: the account, and every credential but the chosen one excluded."""
    keep = AUTH[acc["auth"]]
    if keep is None:
        raise SigningError(f"auth {acc['auth']} is for Jsign only; signtool's dlib takes cli or env")
    return {"Endpoint": acc["endpoint"], "CodeSigningAccountName": acc["account"],
            "CertificateProfileName": acc["profile"], "ExcludeCredentials": [c for c in CREDENTIALS if c != keep]}


def find_az(environ=None, which=shutil.which, work=WORK):
    """The Azure CLI: MXL_AZ, the venv `setup --azure-cli` makes in work/signing-tools/azcli, or `az` on PATH."""
    environ = os.environ if environ is None else environ
    if environ.get("MXL_AZ"):
        return environ["MXL_AZ"]
    own = Path(work) / "azcli" / ("Scripts/az.bat" if sys.platform == "win32" else "bin/az")
    return str(own) if own.is_file() else which("az")


def auth_problems(acc: dict, environ=None, which=shutil.which, work=WORK) -> list[str]:
    environ = os.environ if environ is None else environ
    if acc["auth"] == "env":
        miss = [v for v in ("AZURE_TENANT_ID", "AZURE_CLIENT_ID", "AZURE_CLIENT_SECRET") if not environ.get(v)]
        return [f"auth env: {', '.join(miss)} not set in this process"] if miss else []
    if acc["auth"] == "token":
        return [] if environ.get("MXL_SIGNING_ACCESS_TOKEN") else ["auth token needs MXL_SIGNING_ACCESS_TOKEN set in this process"]
    if not find_az(environ, which, work):
        return ["auth cli: the Azure CLI (az) is not found (`setup --azure-cli`, or MXL_AZ); then `az login` (owner)"]
    return []


def access_token(acc: dict, environ=None, run=subprocess.run, which=shutil.which, post=None, work=WORK) -> str:
    """An access token for RESOURCE, for Jsign. Never printed: errors name the step, not the value."""
    environ = os.environ if environ is None else environ
    if acc["auth"] == "token":
        tok = environ.get("MXL_SIGNING_ACCESS_TOKEN", "")
    elif acc["auth"] == "cli":
        az = find_az(environ, which, work)
        if not az:
            raise SigningError(auth_problems(acc, environ, which, work)[0])
        cmd = [az, "account", "get-access-token", "--resource", RESOURCE, "--query", "accessToken", "-o", "tsv"]
        if acc.get("tenant"):
            cmd[3:3] = ["--tenant", acc["tenant"]]
        r = run(cmd,
                capture_output=True, text=True, env={**environ, "AZURE_CORE_COLLECT_TELEMETRY": "false"})
        if r.returncode != 0:
            first = (r.stderr or "").strip().splitlines()[:1]
            raise SigningError("az account get-access-token failed (is `az login` done, with the signer role?): "
                               + (first[0][:200] if first else f"exit {r.returncode}"))
        tok = r.stdout.strip()
    else:  # env: OAuth client credentials of the service principal
        miss = auth_problems(acc, environ, which, work)
        if miss:
            raise SigningError(miss[0])
        import urllib.parse
        body = urllib.parse.urlencode({"grant_type": "client_credentials", "client_id": environ["AZURE_CLIENT_ID"],
                                       "client_secret": environ["AZURE_CLIENT_SECRET"],
                                       "scope": RESOURCE + "/.default"}).encode()
        url = f"https://login.microsoftonline.com/{urllib.parse.quote(environ['AZURE_TENANT_ID'])}/oauth2/v2.0/token"
        tok = (post or _post_json)(url, body).get("access_token", "")
    if tok.count(".") != 2 or len(tok) < 100:
        raise SigningError(f"auth {acc['auth']}: no access token (empty or not a JWT)")
    return tok


def _post_json(url: str, body: bytes) -> dict:
    import urllib.error
    import urllib.request
    req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/x-www-form-urlencoded"})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return json.loads(r.read())
    except urllib.error.HTTPError as e:
        raise SigningError(f"token request refused: HTTP {e.code}") from None


# ---------------------------------------------------------------- tools on the PC

def default_signer() -> str:
    return "signtool" if sys.platform == "win32" else "jsign"


def sdk_version(name: str):
    try:
        return tuple(int(x) for x in name.split("."))
    except ValueError:
        return None


def find_signtool(kits=None, environ=None) -> Path:
    environ = os.environ if environ is None else environ
    if environ.get("MXL_SIGNTOOL"):
        p = Path(environ["MXL_SIGNTOOL"])
        if not p.is_file():
            raise SigningError(f"MXL_SIGNTOOL {p} does not exist")
        return p
    kits = Path(kits or Path(environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits" / "10" / "bin")
    found = []
    if kits.is_dir():
        for d in kits.iterdir():
            v = sdk_version(d.name)
            if v and v[:3] >= MIN_SIGNTOOL_SDK and (d / "x64" / "signtool.exe").is_file():
                found.append((v, d / "x64" / "signtool.exe"))
    if not found:
        raise SigningError(f"no x64 signtool.exe of Windows SDK {'.'.join(map(str, MIN_SIGNTOOL_SDK))} or newer in {kits}")
    return max(found)[1]


def dotnet_runtimes(run=subprocess.run) -> list[str]:
    try:
        r = run(["dotnet", "--list-runtimes"], capture_output=True, text=True)
    except OSError:
        return []
    return [ln.split()[1] for ln in r.stdout.splitlines() if ln.startswith("Microsoft.NETCore.App ")]


def check_sha(data: bytes, sha: str, what: str) -> None:
    got = hashlib.sha256(data).hexdigest()
    if got != sha:
        raise SigningError(f"{what}: sha256 {got}, expected {sha}")


def dlib_dir(work=WORK) -> Path:
    return Path(work) / f"{DLIB_PACKAGE}.{DLIB_VERSION}" / "bin" / "x64"


def install_dlib(data: bytes, work=WORK, sha=DLIB_SHA256) -> Path:
    """Unpack the pinned NuGet package (bin/x64 only) after checking its SHA-256."""
    check_sha(data, sha, f"{DLIB_PACKAGE} {DLIB_VERSION}")
    out = dlib_dir(work)
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for info in z.infolist():
            if info.filename.startswith("bin/x64/") and not info.is_dir():
                name = info.filename[len("bin/x64/"):]
                if "/" in name or "\\" in name or name.startswith("."):
                    continue
                (out / name).write_bytes(z.read(info))
    if not (out / "Azure.CodeSigning.Dlib.dll").is_file():
        raise SigningError("the package has no bin/x64/Azure.CodeSigning.Dlib.dll")
    return out


def download(url: str) -> bytes:
    import urllib.request
    req = urllib.request.Request(url, headers={"User-Agent": "mxl2012-d2r-signing-setup"})
    with urllib.request.urlopen(req, timeout=180) as r:
        return r.read()


def fetch_dlib(work=WORK) -> Path:
    pid = DLIB_PACKAGE.lower()
    return install_dlib(download(DLIB_URL.format(id=pid, v=DLIB_VERSION)), work)


def jsign_jar(work=WORK) -> Path:
    return Path(work) / f"jsign-{JSIGN_VERSION}.jar"


def install_jsign(data: bytes, work=WORK, sha=JSIGN_SHA256) -> Path:
    check_sha(data, sha, f"jsign {JSIGN_VERSION}")
    out = jsign_jar(work)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(data)
    return out


def jsign_ok(work=WORK) -> bool:
    p = jsign_jar(work)
    return p.is_file() and hashlib.sha256(p.read_bytes()).hexdigest() == JSIGN_SHA256


def osslsigncode_bin(work=WORK) -> Path:
    return Path(work) / f"osslsigncode-{OSSL_VERSION}" / "build" / "osslsigncode"


def build_osslsigncode(data: bytes, work=WORK, sha=OSSL_SHA256, run=subprocess.run) -> Path:
    """Unpack the pinned source (no links, nothing outside its folder) and build it with cmake (system OpenSSL)."""
    check_sha(data, sha, f"osslsigncode {OSSL_VERSION}")
    base = Path(work) / f"osslsigncode-{OSSL_VERSION}"
    if base.exists():
        shutil.rmtree(base)
    src = base / "src"
    src.mkdir(parents=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as t:
        t.extractall(src, filter="data")
    tops = [p for p in src.iterdir() if p.is_dir()]
    if len(tops) != 1 or not (tops[0] / "CMakeLists.txt").is_file():
        raise SigningError("the osslsigncode source has no single top folder with CMakeLists.txt")
    gen = ["-G", "Ninja"] if shutil.which("ninja") else []
    for cmd in (["cmake", "-S", str(tops[0]), "-B", str(base / "build"), *gen, "-DCMAKE_BUILD_TYPE=Release"],
                ["cmake", "--build", str(base / "build"), "--target", "osslsigncode", "-j", "8"]):
        r = run(cmd, capture_output=True, text=True)
        if r.returncode != 0:
            raise SigningError(f"osslsigncode build: {' '.join(cmd[:2])} failed: {(r.stderr or r.stdout)[-600:]}")
    if not osslsigncode_bin(work).is_file():
        raise SigningError("osslsigncode build left no binary")
    return osslsigncode_bin(work)


def ca_bundle(work=WORK) -> Path:
    # .crt, like the system bundle: public CA certificates only (verification), never a key
    return Path(work) / "ca-bundle-with-microsoft-roots.crt"


def install_roots(ders: list, work=WORK, system=SYSTEM_CA) -> Path:
    """The system CA bundle plus Microsoft's pinned roots (DER, checked) as PEM, for osslsigncode -CAfile/-TSA-CAfile."""
    import base64
    parts = [Path(system).read_text(encoding="ascii", errors="ignore").rstrip() + "\n"] if Path(system).is_file() else []
    for (name, _url, sha), der in zip(MS_ROOTS, ders):
        check_sha(der, sha, name)
        b64 = base64.b64encode(der).decode()
        parts.append(f"# {name}\n-----BEGIN CERTIFICATE-----\n"
                     + "\n".join(b64[i:i + 64] for i in range(0, len(b64), 64)) + "\n-----END CERTIFICATE-----\n")
    out = ca_bundle(work)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("".join(parts), encoding="ascii")
    return out


def java_problems(run=subprocess.run) -> list[str]:
    try:
        r = run(["java", "-version"], capture_output=True, text=True)
    except OSError:
        return ["no java on PATH (Jsign needs Java 8 or newer)"]
    return [] if r.returncode == 0 else ["`java -version` failed"]


def install_azure_cli(work=WORK, run=subprocess.run) -> Path:
    """The Azure CLI in a venv under work/signing-tools (pip into that venv only; no pip cache written)."""
    venv = Path(work) / "azcli"
    spec = os.environ.get("MXL_AZURE_CLI_SPEC", "azure-cli")
    for cmd in ([sys.executable, "-m", "venv", str(venv)],
                [str(venv / "bin" / "python"), "-m", "pip", "install", "--no-cache-dir", "--disable-pip-version-check",
                 "-q", spec]):
        if run(cmd).returncode != 0:
            raise SigningError(f"Azure CLI venv: {' '.join(cmd[:3])} failed")
    return venv / "bin" / "az"


def check(acc=None, work=WORK, signer=None) -> list[str]:
    """Problems that stop a signing run (empty: ready). Prints what it found."""
    signer = signer or default_signer()
    problems = []
    if signer == "signtool":
        try:
            print(f"signtool: {find_signtool()}")
        except SigningError as e:
            problems.append(str(e))
        d = dlib_dir(work) / "Azure.CodeSigning.Dlib.dll"
        if d.is_file():
            print(f"dlib: {d} ({DLIB_PACKAGE} {DLIB_VERSION})")
        else:
            problems.append(f"no dlib at {d}: run `tools/artifact_signing.py setup`")
        rts = dotnet_runtimes()
        if any(v.startswith(DLIB_RUNTIME) for v in rts):
            print(f".NET runtime: {', '.join(v for v in rts if v.startswith(DLIB_RUNTIME))}")
        else:
            problems.append(f"no .NET {DLIB_RUNTIME}x runtime (x64) for the dlib (dotnet --list-runtimes: {rts or 'none'})")
    else:
        problems += java_problems()
        if jsign_ok(work):
            print(f"jsign: {jsign_jar(work)} ({JSIGN_VERSION}, sha256 ok)")
        else:
            problems.append(f"no jsign {JSIGN_VERSION} at {jsign_jar(work)} (or another sha256): run `setup`")
        if osslsigncode_bin(work).is_file() and ca_bundle(work).is_file():
            print(f"osslsigncode: {osslsigncode_bin(work)} ({OSSL_VERSION}); CA bundle {ca_bundle(work)}")
        else:
            problems.append(f"no osslsigncode {OSSL_VERSION} / CA bundle in {work}: run `setup` (verification)")
    if acc:
        problems += auth_problems(acc, work=work)
        if signer == "signtool" and AUTH[acc["auth"]] is None:
            problems.append(f"auth {acc['auth']} is for Jsign only")
    return problems


# ---------------------------------------------------------------- signing

def command(signtool: Path, dlib: Path, meta: Path) -> str:
    """The signtool --command for tools/sign_launcher.py; {file} is the exe it signs."""
    return (f'"{signtool}" sign /v /fd SHA256 /tr {TIMESTAMP_URL} /td SHA256 '
            f'/dlib "{dlib}" /dmdf "{meta}" {{file}}')


def keystore_host(endpoint: str) -> str:
    """Jsign's TRUSTEDSIGNING keystore: the endpoint's host name (<region>.codesigning.azure.net)."""
    return endpoint.split("://", 1)[-1].rstrip("/")


def jsign_command(jar: Path, acc: dict, java: str = "java") -> str:
    """The Jsign --command for tools/sign_launcher.py. The token is read from TOKEN_ENV of that process (env: prefix);
    --tsmode RFC3161 because Jsign's default (Authenticode) is refused by Microsoft's TSA."""
    return (f'"{java}" -jar "{jar}" sign --storetype TRUSTEDSIGNING --keystore {keystore_host(acc["endpoint"])} '
            f'--storepass env:{TOKEN_ENV} --alias {acc["account"]}/{acc["profile"]} --alg SHA-256 '
            f'--tsaurl {TIMESTAMP_URL} --tsmode RFC3161 {{file}}')


def write_metadata(acc: dict, work=WORK) -> Path:
    p = Path(work) / "metadata.json"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(metadata(acc), indent=1) + "\n", encoding="utf-8")
    return p


def sign_command(acc: dict, signer: str, work=WORK) -> str:
    if signer == "signtool":
        return command(find_signtool(), dlib_dir(work) / "Azure.CodeSigning.Dlib.dll", write_metadata(acc, work))
    return jsign_command(jsign_jar(work), acc)


# ---------------------------------------------------------------- verification

def parse_osslsigncode(text: str) -> dict:
    """The facts of `osslsigncode verify` output for the primary signature."""
    def section(head):
        i = text.find(head)
        return text[i:] if i >= 0 else ""
    signer = re.search(r"Signer's certificate:.*?Subject:[ \t]*([^\n]+)", text, re.S)
    issuer = re.search(r"Signer's certificate:.*?Issuer\s*:[ \t]*([^\n]+)", text, re.S)
    digest = re.search(r"^Message digest algorithm\s*:\s*(\S+)", text, re.M)
    cs = section("Countersignatures:")
    ts_time = re.search(r"Timestamp time:[ \t]*([^\n]+)", cs)
    ts_issuer = re.search(r"Issuer:[ \t]*([^\n]+)", cs)
    ts_hash = re.search(r"Hash Algorithm:\s*(\S+)", cs)
    current = re.search(r"Current message digest\s*:\s*([0-9A-F]+)", text)
    calc = re.search(r"Calculated message digest\s*:\s*([0-9A-F]+)", text)
    return {
        "signer": signer.group(1).strip() if signer else None,
        "issuer": issuer.group(1).strip() if issuer else None,
        "digest": digest.group(1).upper() if digest else None,
        "digestMatches": bool(current and calc and current.group(1) == calc.group(1)),
        "timestamp": ts_time.group(1).strip() if ts_time else None,
        "timestampIssuer": ts_issuer.group(1).strip() if ts_issuer else None,
        "timestampHash": ts_hash.group(1).upper() if ts_hash else None,
        "timestampValid": "Timestamp Server Signature verification: ok" in text,
        "chainValid": "Signature verification: ok" in text,
    }


def parse_signtool(text: str) -> dict:
    """The facts of `signtool verify /pa /v` output."""
    chain = re.search(r"Signing Certificate Chain:(.*?)(?:The signature is timestamped|File is not timestamped|"
                      r"Timestamp Verified by|Successfully verified|SignTool Error|$)", text, re.S)
    issued = re.findall(r"Issued to:\s*(.+)", chain.group(1)) if chain else []
    ts = re.search(r"The signature is timestamped:\s*(.+)", text)
    ts_chain = re.search(r"Timestamp Verified by:(.*?)(?:Successfully verified|Number of|SignTool Error|$)", text, re.S)
    ts_issued = re.findall(r"Issued to:\s*(.+)", ts_chain.group(1)) if ts_chain else []
    digest = re.search(r"Hash of file \((\w+)\)", text)
    ok = "Successfully verified" in text
    return {"signer": issued[-1].strip() if issued else None, "issuer": issued[-2].strip() if len(issued) > 1 else None,
            "digest": digest.group(1).upper() if digest else None, "digestMatches": ok,
            "timestamp": ts.group(1).strip() if ts else None,
            "timestampIssuer": ts_issued[-1].strip() if ts_issued else None, "timestampHash": None,
            "timestampValid": ok and bool(ts), "chainValid": ok}


def publisher_ok(subject, publisher=PUBLISHER) -> bool:
    """The signer is the validated organisation: O=<publisher> or CN=<publisher> in the subject (never a thumbprint:
    Artifact Signing certificates last 72 hours and are renewed daily)."""
    if not subject:
        return False
    # openssl one-line (CN=a,O=b) or signtool's CN only
    fields = [f.strip() for f in re.split(r",(?=\s*[A-Za-z.]+\s*=)", subject)]
    values = {f.split("=", 1)[1].strip().strip('"') for f in fields if "=" in f and f.split("=", 1)[0].strip() in ("O", "CN")}
    return publisher in values or subject.strip() == publisher


def problems_of(facts: dict, publisher=PUBLISHER, allow_untrusted=False) -> list[str]:
    p = []
    if not facts.get("signer"):
        return ["not signed"]
    if not facts.get("digestMatches"):
        p.append("the file's digest does not match its signature")
    if facts.get("digest") not in ("SHA256", "SHA-256"):
        p.append(f"digest {facts.get('digest')}, not SHA-256")
    if not facts.get("timestamp"):
        p.append("no timestamp (Artifact Signing certificates last 72 hours: a timestamp is required)")
    if not allow_untrusted:
        if not facts.get("chainValid"):
            p.append("the signing certificate chain does not verify")
        if facts.get("timestamp") and not facts.get("timestampValid"):
            p.append("the timestamp does not verify")
        if publisher and not publisher_ok(facts["signer"], publisher):
            p.append(f"signer {facts['signer']!r} is not the publisher {publisher!r}")
    return p


def verify(path: Path, work=WORK, run=subprocess.run, signer=None) -> dict:
    """Verify an Authenticode signature without Azure: osslsigncode (Linux) or signtool verify /pa /v (Windows)."""
    signer = signer or default_signer()
    if signer == "signtool":
        r = run([str(find_signtool()), "verify", "/pa", "/v", str(path)], capture_output=True, text=True)
        facts = parse_signtool(r.stdout + r.stderr)
        facts["tool"] = "signtool verify /pa /v"
    else:
        exe = osslsigncode_bin(work)
        if not exe.is_file():
            raise SigningError(f"no osslsigncode at {exe}: run `setup`")
        ca = ca_bundle(work)
        cmd = [str(exe), "verify", "-in", str(path)] + (["-CAfile", str(ca), "-TSA-CAfile", str(ca)] if ca.is_file() else [])
        r = run(cmd, capture_output=True, text=True)
        facts = parse_osslsigncode(r.stdout + r.stderr)
        facts["tool"] = f"osslsigncode {OSSL_VERSION} verify"
    facts["exit"] = r.returncode
    return facts


# ---------------------------------------------------------------- the command line

def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("setup")
    s.add_argument("--signer", choices=SIGNERS, default=default_signer())
    s.add_argument("--azure-cli", action="store_true", help="also put the Azure CLI into a venv in work/signing-tools")
    for name in ("check", "command", "sign"):
        s = sub.add_parser(name)
        s.add_argument("--config", type=Path, help="JSON with endpoint, account, profile, auth (outside git)")
        s.add_argument("--signer", choices=SIGNERS, default=default_signer())
        if name == "sign":
            s.add_argument("--exe", type=Path, required=True)
            s.add_argument("--out", type=Path, required=True)
            s.add_argument("--dry-run", action="store_true", help="check and print the command; no token, no Azure call")
    s = sub.add_parser("verify")
    s.add_argument("--exe", type=Path, required=True)
    s.add_argument("--signer", choices=SIGNERS, default=default_signer())
    s.add_argument("--publisher", default=PUBLISHER, help=f"expected O= / CN= of the signer (default {PUBLISHER}; '' for any)")
    s.add_argument("--allow-untrusted", action="store_true")
    a = ap.parse_args(argv)
    try:
        if a.cmd == "setup":
            if a.signer == "signtool":
                print(f"dlib: {fetch_dlib()}")
            else:
                print(f"jsign: {install_jsign(download(JSIGN_URL.format(v=JSIGN_VERSION)))}")
                print(f"osslsigncode: {build_osslsigncode(download(OSSL_URL.format(v=OSSL_VERSION)))}")
                print(f"CA bundle: {install_roots([download(url) for _n, url, _s in MS_ROOTS])}")
            if a.azure_cli:
                print(f"az: {install_azure_cli()}  (sign in yourself: az login)")
            problems = check(signer=a.signer)
        elif a.cmd == "check":
            acc = load_account(a.config) if (a.config or os.environ.get("MXL_SIGNING_ACCOUNT")) else None
            problems = check(acc, signer=a.signer)
        elif a.cmd == "verify":
            facts = verify(a.exe, signer=a.signer)
            print(json.dumps(facts, indent=1))
            problems = problems_of(facts, a.publisher, a.allow_untrusted)
        else:
            acc = load_account(a.config)
            if a.cmd == "command":
                print(sign_command(acc, a.signer))
                return 0
            problems = check(acc, signer=a.signer)
            if not problems:
                cmd = sign_command(acc, a.signer)
                if a.dry_run:
                    print(f"dry run: would run tools/sign_launcher.py --exe {a.exe} --out {a.out} --command '{cmd}'")
                    return 0
                env = dict(os.environ)
                if a.signer == "jsign":
                    env[TOKEN_ENV] = access_token(acc)  # this process's children only; never printed or saved
                return subprocess.run([sys.executable, "-I", str(TOOLS / "sign_launcher.py"), "--exe", str(a.exe),
                                       "--out", str(a.out), "--command", cmd], env=env).returncode
    except SigningError as e:
        problems = [str(e)]
    for p in problems:
        print(f"artifact_signing: {p}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
