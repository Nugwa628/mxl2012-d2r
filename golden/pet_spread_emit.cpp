// Golden table for the pet-warp spread's pure part: the ring, the spot mask, and the on-owner and taken tests.
// kind 0 ring (a index -> r0 dx, r1 dy), kind 1 constant (a 0 SpotMask, 1 RingSize -> r0),
// kind 2 on-owner (a pet x, b pet y, c owner x, d owner y -> r0), kind 3 taken (a x, b y, c spot set -> r0).
// Spot set 0 is empty, 1 holds (50,50), 2 adds (60,52).
#include <cstdint>

#include "emit_common.h"
#include "pet_spread_logic.h"

namespace {
constexpr pet_spread::Spot kSpots[] = {{50, 50}, {60, 52}};
constexpr int kSetCount[] = {0, 1, 2};
}  // namespace

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/pet_spread_logic.h");
    golden::write_header("kind", "a", "b", "c", "d", "e", "r0", "r1");
    for (int i = 0; i < pet_spread::RingSize; ++i)
        golden::write_row(0, i, 0, 0, 0, 0, pet_spread::Ring[i].dx, pet_spread::Ring[i].dy);
    golden::write_row(1, 0, 0, 0, 0, 0, pet_spread::SpotMask, 0);
    golden::write_row(1, 1, 0, 0, 0, 0, pet_spread::RingSize, 0);

    for (int32_t dx = -4; dx <= 4; ++dx)
        for (int32_t dy = -4; dy <= 4; ++dy)
            golden::write_row(2, 100 + dx, 200 + dy, 100, 200, 0, pet_spread::OnOwner(100 + dx, 200 + dy, 100, 200) ? 1 : 0, 0);

    for (int32_t x = 45; x <= 65; ++x)
        for (int32_t y = 46; y <= 56; ++y)
            for (const int set : {0, 1, 2})
                golden::write_row(3, x, y, set, 0, 0, pet_spread::Taken(x, y, kSpots, kSetCount[set]) ? 1 : 0, 0);
    return 0;
}
