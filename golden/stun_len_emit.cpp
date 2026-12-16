// Golden table for the 1.13c stun length of srv_dmg_func 7: dParam1 wins, else Param1 + (level - 1) * Param2.
#include <cstdint>

#include "emit_common.h"
#include "stun_len_logic.h"

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/stun_len_logic.h");
    golden::write_header("d_param1", "param1", "param2", "level", "takes_skill", "skill_len");
    const int32_t d_params[] = {-5, 0, 1, 25};
    const int32_t params[][2] = {{0, 0}, {4, 30}, {10, 5}, {15, 5}, {-3, 7}, {1000, 100000}};
    const int32_t levels[] = {-1, 0, 1, 2, 3, 8, 22, 30, 90};
    for (const int32_t d : d_params)
        for (const auto& p : params)
            for (const int32_t lvl : levels)
                golden::write_row(d, p[0], p[1], lvl, stun_len::TakesSkillLength(d) ? 1 : 0, stun_len::StunLength(p[0], p[1], lvl));
    return 0;
}
