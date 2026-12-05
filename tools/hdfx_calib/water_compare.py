"""Compare a water draw with a viewer layer over the capture's own scene colour."""

import numpy as np


def unpack_hdr(words):
    """Decode packed R11G11B10_FLOAT to float RGB (the channels share float16's exponent)."""
    rgb = [(words & 0x7ff) << 4, ((words >> 11) & 0x7ff) << 4, (words >> 22) << 5]
    return np.stack(rgb, axis=-1).astype(np.uint16).view(np.float16).astype(np.float32)


def compare(before, after, scene, water, exposure):
    """Game draw, viewer composite and common coverage, all before the display transform.

    The packed before/after targets identify pixels the game draw changed. The packed scene is the shader's
    t43 input. Water is the viewer's premultiplied scene-linear RGBA with the basin drawn depth-only.
    """
    mask = (before != after) & (water[..., 3] > 0.01)
    viewer = water[..., :3] * exposure + unpack_hdr(scene) * (1.0 - water[..., 3:])
    return unpack_hdr(after), viewer, mask
