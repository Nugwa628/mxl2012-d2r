#include "emit_common.h"
#include "whirlwind_logic.h"

#include <cstdint>

// Columns: fn a b c d e out. fn 0 ClassicDelay(a); 1 D2RSpeed(a=rate, b=ias, c=speedMax); 2 ClassicSpeed(a=rate, b=ias);
// 3 HitDelay(a=d2rFrames, b=rate, c=ias, d=speedMax, e=haveWeapon).
int main() {
    using namespace whirlwind;
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/whirlwind_logic.h");
    golden::write_header("fn", "a", "b", "c", "d", "e", "out");

    for (int32_t frames = -2; frames <= 40; ++frames) {
        golden::write_row(0, frames, 0, 0, 0, 0, ClassicDelay(frames));
    }
    golden::write_row(0, 200, 0, 0, 0, 0, ClassicDelay(200));

    for (const int32_t rate : {0, 15, 50, 100, 150}) {
        for (const int32_t ias : {-200, -120, -50, 0, 20, 60, 120, 200, 1000}) {
            for (const int32_t speedMax : {100, 175}) {
                golden::write_row(1, rate, ias, speedMax, 0, 0, D2RSpeed(rate, ias, speedMax));
            }
        }
    }

    for (const int32_t rate : {-50, 0, 99, 100, 150}) {
        for (const int32_t ias : {-120, 0, 60, 120}) {
            golden::write_row(2, rate, ias, 0, 0, 0, ClassicSpeed(rate, ias));
        }
    }

    for (int32_t frames = 8; frames <= 40; ++frames) {
        for (const int32_t ias : {0, 60, 120}) {
            for (const int32_t haveWeapon : {0, 1}) {
                golden::write_row(3, frames, 100, ias, 175, haveWeapon, HitDelay(frames, 100, ias, 175, haveWeapon != 0));
            }
        }
    }
    // Base-less rate, slow rate and non-positive classic speed edges.
    for (const int32_t rate : {-200, 0, 100}) {
        golden::write_row(3, 18, rate, 0, 175, 1, HitDelay(18, rate, 0, 175, true));
    }
    golden::write_row(3, 30, 100, 0, 175, 0, HitDelay(30, 100, 0, 175, false));
    return 0;
}
