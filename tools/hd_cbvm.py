"""Disassemble, edit and reassemble the compiled code of D2R's HD particle files (PopcornFX CBVM bytecode).

The code moved to `hdkit.fx.cbvm` (docs/hdfx.md); this module is that module under its old name, so `import hd_cbvm`
and `py -3 tools/hd_cbvm.py dis|dump|build|tint|streams|check ...` keep working unchanged.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from hdkit.fx import cbvm as _cbvm  # noqa: E402

if __name__ == "__main__":
    sys.exit(_cbvm.main())
sys.modules[__name__] = _cbvm
