#!/usr/bin/env python
"""The launcher's release step (formerly the Downloader) between the build and tools/publish_release.py (docs/launcher.md "Release and signing").

The build (launcher/CMakeLists.txt) leaves an UNSIGNED D2R-XL-2012-Launcher.exe and D2R-XL-2012-Launcher.exe.sha256. This
step takes that pair and writes the exe to publish into --out, unsigned or signed by whichever service we end up with:

  py -3 tools/sign_launcher.py --exe build/launcher/Release/D2R-XL-2012-Launcher.exe --out dist-launcher
        [--command "signtool sign /fd SHA256 /tr <timestamp url> /td SHA256 ... {file}"]   sign here (a local tool)
        [--signed FILE]                                                                   signed elsewhere (a CI job)
        [--allow-untrusted]                                                               test certificates

  then: py -3 tools/publish_release.py publish ... --launcher dist-launcher/D2R-XL-2012-Launcher.exe

Checks:
  - the exe still matches the build's .sha256 (the file that is signed is the file that was built and tested);
  - a signed exe is the same program: its bytes equal the unsigned build except the PE checksum, the security
    directory entry, the zero padding and the signature appended at the end (the parts Authenticode leaves out);
  - the signature must be valid, SHA-256, timestamped (RFC 3161) and by the publisher (--publisher, default Wyrd: the
    signer's O= or CN=, never a pinned thumbprint, because Artifact Signing certificates last 72 hours): on Windows
    Get-AuthenticodeSignature, on Linux osslsigncode verify (tools/artifact_signing.py setup builds it);
    --allow-untrusted: any signature, still timestamped on Linux unless no verifier is set up;
  - the version resource names the project (ProductName "D2R-XL 2012") and FileVersion equals ProductVersion: SignPath's
    artifact configuration enforces both (docs/code-signing-policy.md), so a build that would be refused there stops here.

Azure Artifact Signing: tools/artifact_signing.py sign runs this with --command (signtool + the Artifact Signing dlib);
the optional CI template docs/ci/artifact-signing.github.yml runs it with --signed.

Writes --out/D2R-XL-2012-Launcher.exe, .sha256 (of the final file: publish_release puts that in the release manifest,
and the launcher's self-update checks it, signed or not) and signing.json (what was done).
"""
import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))  # artifact_signing (Linux verification), also under python -I

NAME = "D2R-XL-2012-Launcher.exe"  # the build output and OriginalFilename (published as publish_release.LAUNCHER_NAME)
PRODUCT = "D2R-XL 2012"  # the project name in the version resource (launcher/res/launcher.rc, SignPath's metadata restriction)
VERSION_KEYS = ("CompanyName", "FileDescription", "FileVersion", "LegalCopyright", "OriginalFilename", "ProductName",
                "ProductVersion")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def pe_layout(data: bytes):
    """(checksum offset, security directory entry offset, certificate table offset, size) of a PE file."""
    if data[:2] != b"MZ":
        raise ValueError("not an exe (no MZ)")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    if magic not in (0x10B, 0x20B):
        raise ValueError(f"unknown optional header magic {magic:#x}")
    dirs = opt + (96 if magic == 0x10B else 112)
    sec = dirs + 4 * 8  # IMAGE_DIRECTORY_ENTRY_SECURITY
    cert_off, cert_size = struct.unpack_from("<II", data, sec)
    return opt + 64, sec, cert_off, cert_size


def program_bytes(data: bytes) -> bytes:
    """The bytes Authenticode signs: without checksum, security entry and the certificate table (plus its padding)."""
    chk, sec, cert_off, cert_size = pe_layout(data)
    body = bytearray(data[:cert_off] if cert_size else data)
    body[chk:chk + 4] = b"\0" * 4
    body[sec:sec + 8] = b"\0" * 8
    if cert_size:
        if cert_off + cert_size != len(data):
            raise ValueError("the signature is not at the end of the file")
        pad = 0
        while pad < 7 and len(body) > pad and body[-1 - pad] == 0:
            pad += 1
        body = body[:len(body) - pad] if pad else body
    return bytes(body)


def version_strings(data: bytes) -> dict:
    """The StringFileInfo values of the exe's version resource (UTF-16 key, padding, value), {} when it has none."""
    # after VS_VERSION_INFO's fixed part (signature 0xFEEF04BD): the code may hold the same words for VerQueryValue
    fixed = data.find("VS_VERSION_INFO".encode("utf-16-le"))
    start = data.find("StringFileInfo".encode("utf-16-le"), fixed) if fixed >= 0 else -1
    if start < 0:
        return {}
    blob = data[start:start + 8192].decode("utf-16-le", "ignore")
    out = {}
    for k in VERSION_KEYS:
        m = re.search(k + r"\0+([^\0]+)", blob)
        if m:
            out[k] = m.group(1)
    return out


def metadata_problems(data: bytes) -> list:
    """What SignPath's metadata restrictions would refuse: product name and the two version strings."""
    v = version_strings(data)
    problems = []
    if v.get("ProductName") != PRODUCT:
        problems.append(f"ProductName is {v.get('ProductName')!r}, not {PRODUCT!r}")
    if not v.get("FileVersion") or v.get("FileVersion") != v.get("ProductVersion"):
        problems.append(f"FileVersion {v.get('FileVersion')!r} and ProductVersion {v.get('ProductVersion')!r} differ")
    if v.get("OriginalFilename") != NAME:
        problems.append(f"OriginalFilename is {v.get('OriginalFilename')!r}, not {NAME!r}")
    return problems


def same_program(unsigned: bytes, signed: bytes) -> bool:
    a, b = program_bytes(unsigned), program_bytes(signed)
    # the unsigned build may itself end in zero bytes that look like padding
    return a.rstrip(b"\0") == b.rstrip(b"\0") and abs(len(a) - len(b)) < 8


def authenticode(path: Path):
    """Windows only: Get-AuthenticodeSignature's status, signer and timestamp signer; None elsewhere."""
    if sys.platform != "win32":
        return None
    ps = ("$s = Get-AuthenticodeSignature -LiteralPath $env:MXL_SIGNED_FILE; "
          "[pscustomobject]@{status = [string]$s.Status; signer = $s.SignerCertificate.Subject; "
          "thumbprint = $s.SignerCertificate.Thumbprint; timestamp = $s.TimeStamperCertificate.Subject} | ConvertTo-Json -Compress")
    env = dict(os.environ, MXL_SIGNED_FILE=str(path))
    r = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", ps], capture_output=True, text=True, env=env)
    if r.returncode != 0:
        raise RuntimeError("Get-AuthenticodeSignature failed: " + r.stderr.strip())
    return json.loads(r.stdout)


def signature_problems(path: Path, publisher: str, allow_untrusted: bool, verify=None, windows=None):
    """(record, problems) of the signed exe's signature. Windows: Get-AuthenticodeSignature; elsewhere osslsigncode
    through tools/artifact_signing.py (valid chain, SHA-256, RFC 3161 timestamp, publisher)."""
    import artifact_signing
    windows = sys.platform == "win32" if windows is None else windows
    if windows:
        sig = authenticode(path)
        problems = []
        if sig["status"] != "Valid" and not allow_untrusted:
            problems.append(f"signature status {sig['status']} (signer {sig.get('signer')})")
        if not sig.get("timestamp") and not allow_untrusted:  # short-lived certificates (Azure: 72 hours) need one
            problems.append("the signature has no timestamp (signtool /tr <timestamp url> /td SHA256)")
        if publisher and not allow_untrusted and not artifact_signing.publisher_ok(sig.get("signer"), publisher):
            problems.append(f"signer {sig.get('signer')!r} is not the publisher {publisher!r}")
        return sig, problems
    if verify is None and not artifact_signing.osslsigncode_bin().is_file():
        if allow_untrusted:
            return None, []
        return None, ["no verifier on this PC: run `tools/artifact_signing.py setup` (osslsigncode), or --allow-untrusted"]
    facts = (verify or artifact_signing.verify)(path, signer="jsign")
    return facts, artifact_signing.problems_of(facts, publisher, allow_untrusted)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--exe", type=Path, required=True, help="the unsigned build output (its .sha256 next to it)")
    ap.add_argument("--out", type=Path, required=True)
    how = ap.add_mutually_exclusive_group()
    how.add_argument("--command", help="signing command; {file} is replaced by the exe to sign in place")
    how.add_argument("--signed", type=Path, help="the same exe, signed by an outside service")
    ap.add_argument("--allow-untrusted", action="store_true", help="accept a signature Windows does not trust (tests)")
    ap.add_argument("--publisher", default="Wyrd", help="the signer's O= or CN= (default Wyrd; '' for any)")
    a = ap.parse_args()

    unsigned = a.exe.read_bytes()
    sums = a.exe.with_name(a.exe.name + ".sha256")
    if not sums.is_file():
        print(f"{sums}: missing (the build writes it)")
        return 1
    want = sums.read_text("utf-8").split()[0].lower()
    if sha256(unsigned) != want:
        print(f"{a.exe}: sha256 {sha256(unsigned)} is not the build's {want}")
        return 1
    if pe_layout(unsigned)[3]:
        print(f"{a.exe}: already signed; give the unsigned build")
        return 1
    problems = metadata_problems(unsigned)
    if problems:
        print(f"{a.exe}: version resource: " + "; ".join(problems))
        return 1

    a.out.mkdir(parents=True, exist_ok=True)
    out = a.out / NAME
    shutil.copyfile(a.exe, out)
    if a.command:
        # Windows paths keep their backslashes (posix=False); quotes around a part are removed
        parts = [p[1:-1] if len(p) > 1 and p[0] == p[-1] == '"' else p for p in shlex.split(a.command, posix=False)]
        cmd = [p.replace("{file}", str(out)) for p in parts]
        r = subprocess.run(cmd)
        if r.returncode != 0:
            print(f"signing command failed ({r.returncode})")
            return 1
    elif a.signed:
        shutil.copyfile(a.signed, out)

    final = out.read_bytes()
    signed = bool(pe_layout(final)[3])
    record = {"unsignedSha256": want, "sha256": sha256(final), "size": len(final), "signed": signed,
              "programSha256": sha256(program_bytes(final)), "version": version_strings(final)}
    if (a.command or a.signed) and not signed:
        print(f"{out}: no signature after signing")
        return 1
    if signed:
        if not same_program(unsigned, final):
            print(f"{out}: differs from the unsigned build beyond the signature; refusing it")
            return 1
        sig, problems = signature_problems(out, a.publisher, a.allow_untrusted)
        if sig is not None:
            record["authenticode"] = sig
        if problems:
            print(f"{out}: " + "; ".join(problems))
            return 1
    (a.out / (NAME + ".sha256")).write_text(f"{record['sha256']}  {NAME}\n", encoding="utf-8")
    (a.out / "signing.json").write_text(json.dumps(record, indent=1) + "\n", encoding="utf-8")
    print(f"{out}: {'signed' if signed else 'unsigned'}, {len(final)} bytes, sha256 {record['sha256']}")
    if signed and record.get("authenticode"):
        s = record["authenticode"]
        print(f"  {s.get('status') or s.get('tool')}: {s.get('signer')}; timestamp {s.get('timestamp') or 'none'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
