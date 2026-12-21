"""SpA1 sprite codec: RGBA8 (version 31) encode, header parse and lowend halving."""
from __future__ import annotations

import io
import struct
from pathlib import Path
from typing import NamedTuple

MAGIC = b"SpA1"
VERSION_RGBA8 = 31
HEADER_STRUCT = struct.Struct("<4sHHIIIIIIII")
TAIL_MARKER = 4


class Header(NamedTuple):
    version: int
    frame_width: int
    width: int
    height: int
    frames: int
    data_bytes: int
    tail: int


def encode(width: int, height: int, rgba: bytes, *, frames: int = 1, frame_width: int | None = None) -> bytes:
    if width <= 0 or height <= 0:
        raise ValueError(f"bad sprite size {width}x{height}")
    if frames <= 0:
        raise ValueError(f"bad frame count {frames}")
    if frame_width is None:
        if frames != 1:
            raise ValueError("frame_width is required when frames > 1")
        frame_width = width
    if frame_width <= 0 or frame_width > 0xFFFF:
        raise ValueError(f"bad frame width {frame_width}")
    if frame_width > width // frames:
        raise ValueError(f"frame width {frame_width} exceeds stride {width // frames}")
    if len(rgba) != width * height * 4:
        raise ValueError(f"expected {width * height * 4} RGBA bytes, got {len(rgba)}")
    head = HEADER_STRUCT.pack(MAGIC, VERSION_RGBA8, frame_width, width, height, 0, frames, 0, 0, len(rgba), TAIL_MARKER)
    return head + rgba


def header(data: bytes) -> Header:
    if len(data) < HEADER_STRUCT.size:
        raise ValueError(f"sprite: {len(data)} bytes, header needs {HEADER_STRUCT.size}")
    magic, version, frame_width, width, height, _z0, frames, _z1, _z2, data_bytes, tail = HEADER_STRUCT.unpack_from(data)
    if magic != MAGIC:
        raise ValueError(f"sprite: magic {magic!r} is not {MAGIC!r}")
    if version != VERSION_RGBA8:
        raise ValueError(f"sprite: unsupported version {version} (only {VERSION_RGBA8} RGBA8)")
    if width == 0 or height == 0:
        raise ValueError(f"sprite: bad size {width}x{height}")
    if frames == 0 or frame_width == 0 or frame_width > width // frames:
        raise ValueError(f"sprite: inconsistent frame layout (frames {frames}, frame width {frame_width}, width {width})")
    payload = len(data) - HEADER_STRUCT.size
    if data_bytes != width * height * 4 or payload != data_bytes:
        raise ValueError(f"sprite: payload {payload} bytes, header says {data_bytes}, size needs {width * height * 4}")
    return Header(version, frame_width, width, height, frames, data_bytes, tail)


def require_pillow():
    try:
        from PIL import Image
    except ImportError as exc:
        raise RuntimeError("Pillow (python3-pil) is required for PNG/sprite encoding") from exc
    return Image


def png_rgba(src: Path | str | bytes) -> tuple[int, int, bytes]:
    Image = require_pillow()
    with Image.open(io.BytesIO(src) if isinstance(src, bytes) else src) as img:
        if img.mode != "RGBA":
            raise ValueError(f"expected RGBA PNG, got {img.mode}")
        return img.width, img.height, img.tobytes()


def lowend(width: int, height: int, rgba: bytes) -> tuple[int, int, bytes]:
    Image = require_pillow()
    lanczos = getattr(getattr(Image, "Resampling", Image), "LANCZOS")
    lw, lh = max(1, width // 2), max(1, height // 2)
    resized = Image.frombytes("RGBA", (width, height), rgba).resize((lw, lh), lanczos)
    return lw, lh, resized.tobytes()
