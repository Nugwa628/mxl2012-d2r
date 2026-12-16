// Golden table for the mercenary weapon and shield rule: every hire class against item type chains.
#include "emit_common.h"
#include "merc_equip_logic.h"

#include <cstdint>

namespace {

// An item as the type test sees it: its own type and one parent, -1 when absent.
struct Archetype {
    int32_t type1;
    int32_t type2;
};

}  // namespace

int main() {
    using namespace merc_equip;
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/merc_equip_logic.h");
    golden::write_header("class", "known", "type1", "type2", "wear");
    const int32_t classes[] = {271, 338, 359, 561, 560, 150};
    const Archetype items[] = {
        {TypeBow, TypeWeapon},      {TypeSword, TypeWeapon}, {TypeSpear, TypeWeapon}, {TypePolearm, TypeWeapon},
        {28, TypeWeapon},           {35, TypeWeapon},        {TypeShield, TypeAnyShield}, {TypeAnyShield, -1},
        {37, -1},                   {3, -1},
    };
    for (const int32_t cls : classes) {
        const HireClass* hire = ClassOf(cls);
        for (const Archetype& item : items) {
            const auto is_type = [&](int32_t t) { return t >= 0 && (item.type1 == t || item.type2 == t); };
            const int32_t wear = hire != nullptr && MayWear(*hire, is_type) ? 1 : 0;
            golden::write_row(cls, hire != nullptr ? 1 : 0, item.type1, item.type2, wear);
        }
    }
    return 0;
}
