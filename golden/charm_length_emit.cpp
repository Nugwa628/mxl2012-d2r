// Golden table for the 1.13c conversion length: the base length in frames from Param3 and the skill record presence.
#include <cstdint>

#include "charm_length_logic.h"
#include "emit_common.h"

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/charm_length_logic.h");
    golden::write_header("have_record", "param3", "length");
    // The oracle test vectors (Batstrike 250, Greater Charm 15000, Param3 0, no record) plus sign and range edges.
    const int32_t param3s[] = {0, 1, 60, 250, 15000, -1, INT32_MAX, INT32_MIN};
    for (int have = 0; have <= 1; ++have) {
        for (const int32_t p3 : param3s) {
            golden::write_row(have, p3, charm_length::ClassicLength(have != 0, p3));
        }
    }
    return 0;
}
