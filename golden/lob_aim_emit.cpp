// Golden table for the aimed lob skills' pure part: speed, octagonal distance, frames and target point.
// kind 0 velocity (a flags, b own, c vel, d vel_lev, e level -> r0), kind 1 distance (a dx, b dy -> r0),
// kind 2 frames (a distance, b velocity -> r0), kind 3 point (a flags, b ox, c oy, d tx, e ty -> r0 ok, r1 tx, r2 ty).
#include <cstdint>

#include "emit_common.h"
#include "lob_aim_logic.h"

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/lob_aim_logic.h");
    golden::write_header("kind", "a", "b", "c", "d", "e", "r0", "r1", "r2");
    const int32_t flag_sets[] = {0x0, 0x4, 0x10, 0x14, 0x400, 0x420};
    const int32_t owns[] = {-5, 0, 3, 300};
    const int32_t vels[] = {0, 10, 24, 255};
    const int32_t vel_levs[] = {0, 8, 255};
    const int32_t levels[] = {0, 1, 3, 20, 99};
    for (const int32_t f : flag_sets)
        for (const int32_t own : owns)
            for (const int32_t vel : vels)
                for (const int32_t vl : vel_levs)
                    for (const int32_t lvl : levels)
                        golden::write_row(0, f, own, vel, vl, lvl, lob_aim::Velocity(f, own, vel, vl, lvl), 0, 0);

    const int32_t deltas[] = {-300, -200, -61, -15, -10, -4, -1, 0, 1, 4, 10, 15, 61, 200, 300};
    for (const int32_t dx : deltas)
        for (const int32_t dy : deltas)
            golden::write_row(1, dx, dy, 0, 0, 0, lob_aim::Distance(dx, dy), 0, 0);

    const int32_t distances[] = {-1, 0, 1, 2, 10, 14, 15, 59, 60, 100, 500, 3000};
    const int32_t velocities[] = {-4608, 0, 1, 225, 3456, 4608, 73728, 100000};
    for (const int32_t d : distances)
        for (const int32_t v : velocities)
            golden::write_row(2, d, v, 0, 0, 0, lob_aim::Frames(d, v), 0, 0);

    const int32_t point_flags[] = {0x0, 0x1, 0x2, 0x20, 0x22, 0x400, 0x402, 0x420};
    const int32_t origins[][2] = {{5000, 3000}, {0, 0}};
    const int32_t targets[][2] = {{-60, 40}, {0, 0}, {120, -80}};
    for (const int32_t f : point_flags)
        for (const auto& o : origins)
            for (const auto& t : targets) {
                int32_t tx = t[0], ty = t[1];
                const bool ok = lob_aim::ResolvePoint(static_cast<uint32_t>(f), o[0], o[1], &tx, &ty);
                golden::write_row(3, f, o[0], o[1], t[0], t[1], ok ? 1 : 0, tx, ty);
            }
    return 0;
}
