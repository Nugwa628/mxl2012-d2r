// Synthetic emitter used by the harness tests; depends on no external oracle header.
#include <cstdint>

#include "emit_common.h"

int main() {
    golden::write_oracle_header(golden::oracle_sha, "synthetic/sample_logic.h");
    golden::write_header("id", "name", "value");
    golden::write_row(1, "alpha", INT64_C(100));
    golden::write_row(2, "beta", INT64_C(-5));
    golden::write_row(3, "gamma", INT64_MAX);
    return 0;
}
