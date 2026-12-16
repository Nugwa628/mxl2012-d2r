// Golden table for the player Chance to Block: the full parameter grid plus the oracle test's named cases.
#include <cstdint>

#include "block_rate_logic.h"
#include "emit_common.h"

namespace {
void Row(bool shield, int32_t toBlock, int32_t blockFactor, int32_t dex, int32_t level, bool expansion) {
	block_rate::Inputs in;
	in.hasShield = shield;
	in.toBlock = toBlock;
	in.blockFactor = blockFactor;
	in.dexterity = dex;
	in.level = level;
	in.expansion = expansion;
	golden::write_row(shield ? 1 : 0, toBlock, blockFactor, dex, level, expansion ? 1 : 0, block_rate::Rate(in));
}
}  // namespace

int main() {
	golden::write_oracle_header(golden::oracle_sha, "plugin/src/block_rate_logic.h");
	golden::write_header("shield", "toblock", "factor", "dex", "level", "expansion", "rate");

	// no shield: nothing, whatever the stats
	for (const bool expansion : {false, true}) {
		Row(false, 60, 3, 300, 50, expansion);
	}

	constexpr int32_t toBlocks[] = {0, 30, 50, 75};
	constexpr int32_t factors[] = {0, 3, 30};
	constexpr int32_t dexes[] = {0, 10, 15, 16, 100, 250};
	constexpr int32_t levels[] = {0, 1, 2, 80};
	for (const int32_t toBlock : toBlocks) {
		for (const int32_t factor : factors) {
			for (const int32_t dex : dexes) {
				for (const int32_t level : levels) {
					for (const bool expansion : {false, true}) {
						Row(true, toBlock, factor, dex, level, expansion);
					}
				}
			}
		}
	}

	// the oracle test's named cases: vanilla Paladin, caps, level floor, dexterity below 15, class factors, overflow guard
	struct Case {
		int32_t toBlock, factor, dex, level;
		bool expansion;
	};
	constexpr Case named[] = {
	    {30, 30, 140, 80, true},   {50, 25, 200, 20, true},  {75, 0, 2015, 1, true},   {10, 0, 25, 0, true},
	    {10, 0, 25, 1, true},      {40, 3, 15, 30, true},    {40, 3, 10, 30, true},    {50, 0, 250, 100, true},
	    {30, 3, 100, 60, true},    {30, 30, 140, 80, false}, {70, 30, 140, 80, false}, {1000, 3, 30000, 1, true},
	};
	for (const Case& c : named) {
		Row(true, c.toBlock, c.factor, c.dex, c.level, c.expansion);
	}
	return 0;
}
