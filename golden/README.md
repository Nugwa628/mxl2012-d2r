# golden: C++ oracle -> TSV golden emitters

`run_golden.py` compiles small C++20 emitters (`<rule>_emit.cpp`) against the oracle repo's `*_logic.h`
headers, runs them, and writes `<rule>.tsv` golden tables that Rust tests compare against.

## Adding a rule

1. Create `<rule>_emit.cpp` in the emitters dir (default: this directory; `[A-Za-z0-9_]+` rule names only).
2. Include the oracle header and `emit_common.h`, then print a table to stdout:

```cpp
#include "emit_common.h"
#include "whirlwind_logic.h"   // found via -I <oracle-root>/{plugin,invtabs,statbook}/src

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/whirlwind_logic.h");
    golden::write_header("level", "damage");
    for (int lvl = 1; lvl <= 20; ++lvl) golden::write_row(lvl, whirlwind_damage(lvl));
}
```

`emit_common.h` API (namespace `golden`, stdout, LF only, TAB-separated):

- `oracle_sha`: the 8-char oracle commit, injected as `-DGOLDEN_ORACLE_SHA` by the runner.
- `write_oracle_header(sha, relpath)`: `# oracle <sha> <relpath>`; `relpath` is relative to the oracle root.
- `write_header(cols...)`: column names (strings).
- `write_row(vals...)`: any integer type (printed as int64/uint64) or string; a TAB/CR/LF inside a string throws.

## Running

```
python3 -I run_golden.py --oracle-root <dir> --scratch-dir <dir> --out-dir <dir> [--emitters-dir <dir>] [--cxx g++] <rule>...
python3 -I run_golden.py ... --all      # every *_emit.cpp in --emitters-dir, sorted
python3 -I run_golden.py ... --check    # regenerate, byte-compare against --out-dir; exit 1 with a diff on drift
```

Each path flag falls back to `GOLDEN_ORACLE_ROOT`, `GOLDEN_SCRATCH_DIR`, `GOLDEN_OUT_DIR`; there are no built-in
defaults. Binaries go to `<scratch-dir>/bin`, never into the oracle repo. Exit codes: 0 ok, 1 drift, 2 usage,
compiler or emitter error.

## Tests

```
python3 -I -m unittest discover -s golden -p 'test_*.py' -v
```

`tests/sample_emit.cpp` is a synthetic emitter with no oracle dependency.
