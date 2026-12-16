// Golden table for the owner-leash pure part: thresholds, distance, fight test, the stay / held / warp verdict, the frame
// check and the hold table.
// kind 0 constant (a 0 WarpBeyond, 1 HardBeyond, 2 HoldMaxMs, 3 FightNear, 4 CheckEveryFrames, 5 SlotCount),
// kind 1 distance squared (a ax, b ay, c bx, d by -> r0), kind 2 alive (a mode -> r0),
// kind 3 fighting (a live target, b in reach, c target-owner squared -> r0),
// kind 4 verdict (a distance squared, b fighting, c held ms -> r0: 0 stay, 1 held, 2 warp),
// kind 5 frame due (a frame -> r0), kind 6 hold script (a scenario, b step, c unit id, d would hold, e now ms -> r0 held ms).
#include <cstdint>

#include "emit_common.h"
#include "spirit_warp_logic.h"

int main() {
    using namespace spirit_warp;
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/spirit_warp_logic.h");
    golden::write_header("kind", "a", "b", "c", "d", "e", "r0");
    golden::write_row(0, 0, 0, 0, 0, 0, WarpBeyond);
    golden::write_row(0, 1, 0, 0, 0, 0, HardBeyond);
    golden::write_row(0, 2, 0, 0, 0, 0, HoldMaxMs);
    golden::write_row(0, 3, 0, 0, 0, 0, FightNear);
    golden::write_row(0, 4, 0, 0, 0, 0, CheckEveryFrames);
    golden::write_row(0, 5, 0, 0, 0, 0, SlotCount);

    constexpr int32_t coords[] = {-2000000000, -300, -1, 0, 7, 300, 2000000000};
    for (const int32_t ax : coords)
        for (const int32_t ay : coords)
            golden::write_row(1, ax, ay, 0, 5, -9, DistanceSq(ax, ay, 0, 5));
    for (int32_t mode = -1; mode <= 16; ++mode) golden::write_row(2, mode, 0, 0, 0, 0, Alive(mode) ? 1 : 0);

    constexpr int64_t owner_sq[] = {0, 624, 625, 626, 1600};
    for (const int live : {0, 1})
        for (const int reach : {0, 1})
            for (const int64_t sq : owner_sq)
                golden::write_row(3, live, reach, sq, 0, 0, Fighting(live != 0, reach != 0, sq) ? 1 : 0);

    constexpr int64_t dist_sq[] = {0, 399, 400, 401, 1599, 1600, 1601, 100000};
    constexpr uint64_t held[] = {0, 3999, 4000, 4001};
    for (const int64_t d : dist_sq)
        for (const int fight : {0, 1})
            for (const uint64_t h : held)
                golden::write_row(4, d, fight, h, 0, 0, static_cast<int>(Decide(d, fight != 0, h)));

    for (uint32_t frame = 0; frame <= 76; ++frame) golden::write_row(5, frame, 0, 0, 0, 0, FrameDue(frame) ? 1 : 0);

    // Scenario 0: one spirit's hold runs, resets at stay / warp and restarts; scenario 1: 17 spirits overflow the 16 slots.
    {
        Slot holds[SlotCount] = {};
        int step = 0;
        auto hold = [&](uint32_t id, int would, uint64_t now) {
            golden::write_row(6, 0, step++, id, would, now, HoldFor(holds, id, would != 0, now));
        };
        hold(5, 1, 1000);
        hold(5, 1, 2500);
        hold(5, 1, 5200);
        hold(5, 0, 5300);
        hold(5, 1, 6000);
        hold(5, 1, 6001);
        hold(6, 0, 6002);
        hold(6, 1, 0);
        hold(6, 1, 700);
    }
    {
        Slot holds[SlotCount] = {};
        int step = 0;
        for (uint32_t id = 1; id <= 17; ++id)
            golden::write_row(6, 1, step++, id, 1, 100 + id, HoldFor(holds, id, true, 100 + id));
        for (uint32_t id : {1u, 2u, 16u, 17u})
            golden::write_row(6, 1, step++, id, 1, 900, HoldFor(holds, id, true, 900));
        golden::write_row(6, 1, step++, 2, 0, 950, HoldFor(holds, 2, false, 950));
        golden::write_row(6, 1, step++, 20, 1, 960, HoldFor(holds, 20, true, 960));
        golden::write_row(6, 1, step++, 20, 1, 1000, HoldFor(holds, 20, true, 1000));
    }
    return 0;
}
