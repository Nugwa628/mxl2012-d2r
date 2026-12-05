"""Records of the hdfx bench (gamecheck.py) that other tools read back: parsers of harness answers, no game access."""
import re


FACING_RE = r"facing id=\d+ class=\d+ mode=(-?\d+) dir=(-?\d+) key=(-?\d+) x=(-?\d+) y=(-?\d+)(?: px=(-?\d+) py=(-?\d+))?"


def unit_facing(lines):
    """The client's view of a monster from the harness's `facing <id>` answer: {mode, dir (0-63, the path direction its
    model turns by), key, at (client sub-tile x, y), player (the client player's spot, when given)}; None when the answer
    has no such line."""
    for ln in lines or []:
        m = re.search(FACING_RE, ln)
        if m:
            mode, d, key, x, y = (int(v) for v in m.groups()[:5])
            out = {"mode": mode, "dir": d, "key": key, "at": [x, y]}
            if m.group(6) is not None:
                out["player"] = [int(m.group(6)), int(m.group(7))]
            return out
    return None

