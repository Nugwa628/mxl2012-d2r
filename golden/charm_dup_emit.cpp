// Golden table for the carry1 duplicate rule: which of two copies is the active one, and where a stored copy lies.
#include <cstdint>

#include "charm_dup_logic.h"
#include "emit_common.h"

int main() {
    golden::write_oracle_header(golden::oracle_sha, "plugin/src/charm_dup_logic.h");
    golden::write_header("op", "a_page", "a_x", "a_y", "a_id", "b_page", "b_x", "b_y", "b_id", "tab_found", "tab_x", "tab_y", "tab_w", "tab_h",
                         "result");
    // op 0: Before(a, b) over both pages, a spread of cells (shared cells included) and both unit id orders.
    const int32_t pages[] = {charm_dup::BackpackPage, charm_dup::CharmInvPage};
    const int32_t xs[] = {0, 1, 5};
    const int32_t ys[] = {0, 1, 3};
    const uint32_t id_pairs[][2] = {{10, 20}, {20, 10}};
    for (const int32_t ap : pages)
        for (const int32_t ax : xs)
            for (const int32_t ay : ys)
                for (const int32_t bp : pages)
                    for (const int32_t bx : xs)
                        for (const int32_t by : ys)
                            for (const auto& ids : id_pairs) {
                                const charm_dup::Copy a{ids[0], 7, ap, ax, ay};
                                const charm_dup::Copy b{ids[1], 7, bp, bx, by};
                                golden::write_row(0, ap, ax, ay, ids[0], bp, bx, by, ids[1], 0, 0, 0, 0, 0, charm_dup::Before(a, b) ? 1 : 0);
                            }
    // op 1: PlaceOf(page, x, y, area) with no charm tab and with tab rectangles (the oracle's own vectors and a full 16 x 16 page).
    const int32_t tabs[][5] = {{0, 0, 0, 0, 0}, {1, 0, 0, 10, 6}, {1, 6, 10, 10, 6}, {1, 0, 0, 16, 16}};
    const int32_t place_pages[] = {0, 3, 4, 6};
    const int32_t place_xs[] = {0, 9, 10, 12, 15};
    const int32_t place_ys[] = {0, 3, 5, 6, 10, 15};
    for (const auto& tab : tabs)
        for (const int32_t page : place_pages)
            for (const int32_t x : place_xs)
                for (const int32_t y : place_ys) {
                    const charm_dup::CharmArea area = charm_dup::TabArea(tab[0], tab[1], tab[2], tab[3], tab[4]);
                    golden::write_row(1, page, x, y, 0, 0, 0, 0, 0, tab[0], tab[1], tab[2], tab[3], tab[4],
                                      static_cast<int>(charm_dup::PlaceOf(page, x, y, area)));
                }
    return 0;
}
