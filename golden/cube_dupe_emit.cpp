// Golden table for the cube's second `useitem` output and the item level clamp.
// table 0 (copies):  a, b, c = special bytes of output a, b, c   -> expect = extra copies of input 1
// table 1 (written): a = item level, b = clamp                    -> expect = level the serializer writes
// table 2 (read):    a = 7-bit field                              -> expect = level the reader returns
#include <cstdint>
#include <cstring>

#include "emit_common.h"
#include "cube_dupe_logic.h"
#include "item_level_logic.h"

namespace {

constexpr uint8_t special_values[] = {0, 1, cube_dupe::UseItem, 0xff};

int extra_copies(uint8_t a, uint8_t b, uint8_t c) {
    uint8_t record[cube_dupe::RecordSize];
    std::memset(record, 0, sizeof(record));
    const uint8_t specials[] = {a, b, c};
    for (int slot = 0; slot < cube_dupe::Slots; ++slot) {
        record[cube_dupe::SlotBase + cube_dupe::SlotSize * slot + cube_dupe::SlotSpecial] = specials[slot];
    }
    return cube_dupe::ExtraCopies(record);
}

}  // namespace

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/cube_dupe_logic.h");
    golden::write_header("table", "a", "b", "c", "expect");
    for (uint8_t a : special_values) {
        for (uint8_t b : special_values) {
            for (uint8_t c : special_values) {
                golden::write_row(0, a, b, c, extra_copies(a, b, c));
            }
        }
    }
    constexpr int32_t levels[] = {-5, 0, 1, 50, 98, 99, 100, 119, 120, 126, 127, 128, 200};
    for (int32_t cap : {item_level::D2RClamp, item_level::FieldMax}) {
        for (int32_t level : levels) {
            golden::write_row(1, level, cap, 0, item_level::Written(level, cap));
        }
    }
    constexpr uint32_t fields[] = {0, 1, 99, 100, 127, 128, 255};
    for (uint32_t bits : fields) {
        golden::write_row(2, bits, 0, 0, item_level::Read(bits));
    }
    return 0;
}
