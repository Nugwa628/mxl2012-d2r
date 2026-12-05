"""Unit tests of tools/sign_launcher.py's PE check (runs anywhere: synthetic PE files, no signtool).

  cd tools && python -m unittest test_sign_launcher
"""
import projtemp  # noqa: E402,F401  (temp files stay inside the project, tools/projtemp.py)
import struct
import unittest

import sign_launcher as sl


def pe(body: bytes = b"code" * 100, pe32plus: bool = True) -> bytearray:
    """A minimal PE: DOS header, PE signature, COFF header, optional header with 16 data directories, a body."""
    opt_size = 240 if pe32plus else 224
    d = bytearray(0x40)
    d[0:2] = b"MZ"
    struct.pack_into("<I", d, 0x3C, 0x40)
    d += b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, opt_size, 0x22)
    opt = bytearray(opt_size)
    struct.pack_into("<H", opt, 0, 0x20B if pe32plus else 0x10B)
    return d + opt + body


def sign(unsigned: bytes, blob: bytes = b"PKCS7-signature-blob") -> bytearray:
    """What signtool does: checksum set, zero padding to 8, the certificate table appended, the security entry set."""
    d = bytearray(unsigned)
    chk, sec, _, _ = sl.pe_layout(d)
    d += b"\0" * (-len(d) % 8)
    off = len(d)
    d += blob
    struct.pack_into("<II", d, sec, off, len(blob))
    struct.pack_into("<I", d, chk, 0x12345)
    return d


class SignLauncherTest(unittest.TestCase):
    def test_layout(self):
        for plus in (True, False):
            d = pe(pe32plus=plus)
            chk, sec, off, size = sl.pe_layout(d)
            self.assertEqual(chk, 0x40 + 24 + 64)
            self.assertEqual(sec, 0x40 + 24 + (112 if plus else 96) + 32)
            self.assertEqual((off, size), (0, 0))

    def test_signed_is_same_program(self):
        for n in (400, 401, 403, 407):  # every padding length
            u = pe(b"x" * n)
            s = sign(u)
            self.assertTrue(sl.pe_layout(s)[3])
            self.assertTrue(sl.same_program(u, s), n)
            self.assertEqual(sl.program_bytes(u), sl.program_bytes(s))

    def test_changed_code_is_refused(self):
        u = pe(b"x" * 401)
        s = sign(u)
        s[0x40 + 24 + 240 + 10] ^= 1
        self.assertFalse(sl.same_program(u, s))

    def test_extra_bytes_are_refused(self):
        u = pe(b"x" * 400)
        s = sign(bytes(u) + b"EVIL" * 4)
        self.assertFalse(sl.same_program(u, s))

    def test_signature_must_be_last(self):
        s = sign(pe())
        with self.assertRaises(ValueError):
            sl.program_bytes(bytes(s) + b"trailing")

    def test_version_resource(self):
        def res(**kv):
            # the code's VerQueryValue path comes first in a real exe; the resource is after VS_VERSION_INFO
            s = "\\StringFileInfo\\%s\0FileVersion\0\0VS_VERSION_INFO\0\0StringFileInfo\0\0"
            for k, v in kv.items():
                s += k + "\0" * (2 if len(k) % 2 else 1) + v + "\0"
            return bytes(pe()) + b"\0" + s.encode("utf-16-le")  # at an odd offset: found where it is
        good = dict(ProductName="D2R-XL 2012", FileVersion="0.1.5", ProductVersion="0.1.5",
                    OriginalFilename="D2R-XL-2012-Launcher.exe")
        self.assertEqual(sl.version_strings(res(**good))["ProductName"], "D2R-XL 2012")
        self.assertEqual(sl.metadata_problems(res(**good)), [])
        self.assertEqual(len(sl.metadata_problems(res(**dict(good, ProductName="mxl2012")))), 1)
        self.assertEqual(len(sl.metadata_problems(res(**dict(good, ProductVersion="0.1.6")))), 1)
        self.assertEqual(len(sl.metadata_problems(res(**dict(good, OriginalFilename="x.exe")))), 1)
        self.assertEqual(sl.version_strings(bytes(pe())), {})
        self.assertEqual(len(sl.metadata_problems(bytes(pe()))), 3)

    def test_not_a_pe(self):
        with self.assertRaises(ValueError):
            sl.pe_layout(b"ZM" + b"\0" * 300)


class SignatureCheckTest(unittest.TestCase):
    """The Linux check (osslsigncode through artifact_signing.verify), injected: publisher and timestamp, no thumbprint."""
    GOOD = {"signer": "CN=Wyrd,O=Wyrd,C=JP", "digest": "SHA256", "digestMatches": True, "timestamp": "Dec  4 10:00:00 2026 GMT",
            "timestampValid": True, "chainValid": True, "tool": "osslsigncode 2.16 verify"}

    def check(self, facts, publisher="Wyrd", allow_untrusted=False):
        return sl.signature_problems("x.exe", publisher, allow_untrusted, verify=lambda path, signer: facts, windows=False)

    def test_good(self):
        rec, problems = self.check(self.GOOD)
        self.assertEqual((rec["signer"], problems), ("CN=Wyrd,O=Wyrd,C=JP", []))

    def test_refusals(self):
        self.assertTrue(self.check(self.GOOD, publisher="Other")[1])
        self.assertTrue(self.check({**self.GOOD, "timestamp": None})[1])
        self.assertTrue(self.check({**self.GOOD, "timestamp": None}, allow_untrusted=True)[1])  # 72-hour certificates
        self.assertTrue(self.check({**self.GOOD, "chainValid": False})[1])
        self.assertEqual(self.check({**self.GOOD, "chainValid": False}, allow_untrusted=True)[1], [])
        self.assertEqual(sl.NAME, "D2R-XL-2012-Launcher.exe")


if __name__ == "__main__":
    unittest.main()
