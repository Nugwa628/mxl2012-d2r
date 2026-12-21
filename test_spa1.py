import hashlib
import io
import os
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # python -I leaves the script folder off sys.path

import spa1  # noqa: E402

BACKDROP_SHA256 = "afff0b0b3969a20849931844580d7a633da9763105cf963ae6ae40e4782820a1"
LOGO_SHA256 = "0633e4ca00d5440e56eeeb58d28b1431e87ad6130590d41ff4e58ccc55f2801a"


def _png(mode: str) -> bytes:
    Image = spa1.require_pillow()
    buf = io.BytesIO()
    Image.new(mode, (4, 2)).save(buf, "PNG")
    return buf.getvalue()


class EncodeHeader(unittest.TestCase):
    def test_header_is_40_bytes(self):
        self.assertEqual(spa1.HEADER_STRUCT.size, 40)

    def test_single_frame_round_trip(self):
        rgba = bytes(range(256)) * 3
        data = spa1.encode(16, 12, rgba)
        self.assertEqual(data[:4], b"SpA1")
        self.assertEqual(data[40:], rgba)
        self.assertEqual(spa1.header(data), spa1.Header(31, 16, 16, 12, 1, len(rgba), 4))

    def test_multi_frame_round_trip(self):
        rgba = bytes(8 * 2 * 4)
        data = spa1.encode(8, 2, rgba, frames=2, frame_width=3)
        self.assertEqual(spa1.header(data), spa1.Header(31, 3, 8, 2, 2, len(rgba), 4))

    def test_encode_rejects_bad_input(self):
        with self.assertRaises(ValueError):
            spa1.encode(0, 1, b"")
        with self.assertRaises(ValueError):
            spa1.encode(1, 0, b"")
        with self.assertRaises(ValueError):
            spa1.encode(2, 2, bytes(15))
        with self.assertRaises(ValueError):
            spa1.encode(8, 1, bytes(32), frames=2)
        with self.assertRaises(ValueError):
            spa1.encode(8, 1, bytes(32), frames=2, frame_width=5)
        with self.assertRaises(ValueError):
            spa1.encode(0x10000, 1, bytes(0x10000 * 4))

    def test_header_errors(self):
        good = spa1.encode(4, 2, bytes(32))
        self.assertEqual(spa1.header(good).width, 4)

        def patched(offset: int, fmt: str, value: int) -> bytes:
            raw = bytearray(good)
            struct.pack_into(fmt, raw, offset, value)
            return bytes(raw)

        bad = {
            "short": good[:39],
            "magic": b"XXXX" + good[4:],
            "version": patched(4, "<H", 57),
            "zero width": patched(8, "<I", 0),
            "zero height": patched(12, "<I", 0),
            "zero frame width": patched(6, "<H", 0),
            "frame width over width": patched(6, "<H", 5),
            "zero frames": patched(20, "<I", 0),
            "truncated payload": good[:-1],
            "extra payload": good + b"\0",
            "data bytes mismatch": patched(32, "<I", 31),
        }
        for name, data in bad.items():
            with self.subTest(name), self.assertRaises(ValueError):
                spa1.header(data)


class Png(unittest.TestCase):
    def test_rgba_png(self):
        w, h, rgba = spa1.png_rgba(_png("RGBA"))
        self.assertEqual((w, h, len(rgba)), (4, 2, 32))

    def test_rgba_png_from_path(self):
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.png"
            path.write_bytes(_png("RGBA"))
            self.assertEqual(spa1.png_rgba(path)[:2], (4, 2))
            self.assertEqual(spa1.png_rgba(str(path))[:2], (4, 2))

    def test_non_rgba_refused(self):
        for mode in ("RGB", "P", "L"):
            with self.subTest(mode), self.assertRaises(ValueError):
                spa1.png_rgba(_png(mode))


class Lowend(unittest.TestCase):
    def test_halves_dimensions(self):
        w, h, rgba = 8, 6, bytes([10, 20, 30, 255]) * 48
        lw, lh, out = spa1.lowend(w, h, rgba)
        self.assertEqual((lw, lh, len(out)), (4, 3, 4 * 3 * 4))
        self.assertEqual(out[:4], bytes([10, 20, 30, 255]))

    def test_never_below_one(self):
        self.assertEqual(spa1.lowend(1, 1, bytes(4))[:2], (1, 1))


@unittest.skipUnless(os.environ.get("D2MOD_LOGIN_PNGS"), "D2MOD_LOGIN_PNGS not set")
class RealLoginArt(unittest.TestCase):
    @staticmethod
    def find(directory: Path, names: tuple[str, ...], pattern: str) -> Path:
        for name in names:
            if (directory / name).is_file():
                return directory / name
        return sorted(directory.glob(pattern))[0]

    def sprite_sha(self, path: Path) -> str:
        return hashlib.sha256(spa1.encode(*spa1.png_rgba(path))).hexdigest()

    def test_backdrop_and_logo_parity(self):
        root = Path(os.environ["D2MOD_LOGIN_PNGS"])
        backdrop = self.find(root, ("backdrop.png", "login_backdrop_textless.png"), "login_backdrop_*.png")
        logo = self.find(root, ("logo.png",), "login_logo_*.png")
        self.assertEqual(self.sprite_sha(backdrop), BACKDROP_SHA256)
        self.assertEqual(self.sprite_sha(logo), LOGO_SHA256)


if __name__ == "__main__":
    unittest.main()
