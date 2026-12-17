//! The automap's area level line: the `levels.txt` area level of the current level and difficulty, drawn as a retained HUD text.

use d2r_mod_sdk::hud::{Anchor, AnchoredPos, HudCommand, SetLayer, TextAlign};

/// Retained HUD layer that holds the line.
pub const LAYER_ID: &str = "qol.area_level";
/// Text colour (RGBA) of the line: the game's `$FontColorGoldYellow` of its `InfoText` lines.
pub const TEXT_RGBA: u32 = 0xC7B3_77FF;
/// Text size of the line in points: the game's `$MediumFontSize` of its `InfoText` lines.
pub const TEXT_PT: f32 = 26.0;

/// The area level columns of one `levels.txt` row: `MonLvl` (classic) and `MonLvlEx` (expansion) per difficulty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LevelRow {
    pub mon_lvl: [i16; 3],
    pub mon_lvl_ex: [i16; 3],
}

/// The parsed `levels.txt`: one row per data line, indexed by level id (the row order of the file).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LevelTable {
    rows: Vec<LevelRow>,
}

impl LevelTable {
    pub fn new(rows: Vec<LevelRow>) -> Self {
        Self { rows }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// Header names of the per-difficulty columns, `MonLvl<n>[Ex]` first and the `(N)`/`(H)` spelling second.
fn column_names(expansion: bool, difficulty: usize) -> [String; 2] {
    let suffix = if expansion { "Ex" } else { "" };
    let alias = match difficulty {
        0 => String::new(),
        1 => "(N)".to_owned(),
        _ => "(H)".to_owned(),
    };
    [format!("MonLvl{}{suffix}", difficulty + 1), format!("MonLvl{suffix}{alias}")]
}

fn find_column(header: &[&str], names: &[String; 2]) -> Option<usize> {
    names.iter().find_map(|name| header.iter().position(|h| h.trim().eq_ignore_ascii_case(name)))
}

/// A cell as the game stores it in a 16-bit record field; empty, malformed and out-of-range cells read as 0 (no level).
fn cell_i16(cells: &[&str], column: Option<usize>) -> i16 {
    column
        .and_then(|c| cells.get(c))
        .and_then(|cell| cell.trim().parse::<i32>().ok())
        .and_then(|v| i16::try_from(v).ok())
        .unwrap_or(0)
}

/// Parses the `MonLvl` columns of a `levels.txt` (tab separated, header row first) for all three difficulties.
pub fn parse_levels(tsv: &[u8]) -> LevelTable {
    let text = String::from_utf8_lossy(tsv);
    let mut lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let mut lines = lines.into_iter();
    let Some(header_line) = lines.next() else {
        return LevelTable::default();
    };
    let header: Vec<&str> = header_line.split('\t').collect();
    let mut mon_lvl_cols = [None; 3];
    let mut mon_lvl_ex_cols = [None; 3];
    for d in 0..3 {
        mon_lvl_cols[d] = find_column(&header, &column_names(false, d));
        mon_lvl_ex_cols[d] = find_column(&header, &column_names(true, d));
    }
    let rows = lines
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            let mut row = LevelRow::default();
            for d in 0..3 {
                row.mon_lvl[d] = cell_i16(&cells, mon_lvl_cols[d]);
                row.mon_lvl_ex[d] = cell_i16(&cells, mon_lvl_ex_cols[d]);
            }
            row
        })
        .collect();
    LevelTable::new(rows)
}

/// The area level of `level_id`, or 0 (no line) for a level outside the table, an unknown difficulty or a level without one.
/// An expansion game reads `MonLvlEx`, a classic game `MonLvl`.
pub fn area_level(table: &LevelTable, level_id: i32, difficulty: i32, expansion: bool) -> i32 {
    if level_id <= 0 || level_id as usize >= table.rows.len() || !(0..=2).contains(&difficulty) {
        return 0;
    }
    let row = &table.rows[level_id as usize];
    let value = if expansion { row.mon_lvl_ex } else { row.mon_lvl }[difficulty as usize];
    i32::from(value).max(0)
}

/// The text of the line.
pub fn format_line(level: i32) -> String {
    format!("Area Level {level}")
}

/// The retained layer with the area level line, anchored to the automap info block and right aligned.
pub fn line_layer(level: i32) -> SetLayer {
    SetLayer {
        layer_id: LAYER_ID.to_owned(),
        commands: vec![HudCommand::Text {
            pos: AnchoredPos::new(Anchor::AutomapInfo, 0.0, 0.0),
            text: format_line(level),
            rgba: TEXT_RGBA,
            pt: TEXT_PT,
            align: TextAlign::Right,
        }],
    }
}

/// What the HUD layer needs after a tick.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Keep,
    Set(SetLayer),
    Clear,
}

/// The area level line's state: the table, the game difficulty and what the HUD currently shows.
#[derive(Clone, Debug)]
pub struct AreaLevelState {
    levels: Option<LevelTable>,
    difficulty: Option<u8>,
    expansion: bool,
    shown: Option<(u32, i32)>,
}

impl Default for AreaLevelState {
    fn default() -> Self {
        Self { levels: None, difficulty: None, expansion: true, shown: None }
    }
}

impl AreaLevelState {
    pub fn has_levels(&self) -> bool {
        self.levels.is_some()
    }

    pub fn set_levels(&mut self, levels: LevelTable) {
        self.levels = Some(levels);
        self.shown = None;
    }

    pub fn set_difficulty(&mut self, difficulty: Option<u8>) {
        self.difficulty = difficulty;
    }

    /// Forgets what the HUD shows so the next tick sends the layer again (a host call failed).
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// Forgets everything shown; true when a layer was on screen and needs clearing.
    pub fn reset(&mut self) -> bool {
        self.shown.take().is_some()
    }

    /// The layer change the HUD needs for the area `area_id` (0 for none): a new line, a clear, or nothing.
    pub fn update(&mut self, area_id: u32) -> Update {
        let level = match (&self.levels, self.difficulty) {
            (Some(table), Some(difficulty)) => {
                area_level(table, i32::try_from(area_id).unwrap_or(0), i32::from(difficulty), self.expansion)
            }
            _ => 0,
        };
        if level <= 0 {
            return if self.shown.take().is_some() { Update::Clear } else { Update::Keep };
        }
        if self.shown == Some((area_id, level)) {
            return Update::Keep;
        }
        self.shown = Some((area_id, level));
        Update::Set(line_layer(level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_mod_sdk::hud::UiAbiCodec;

    fn row(ex: i16) -> LevelRow {
        let d = |base: i16| if base > 0 { [base, base + 1, base + 2] } else { [base; 3] };
        LevelRow { mon_lvl: [1, 2, 3], mon_lvl_ex: d(ex) }
    }

    fn table() -> LevelTable {
        LevelTable::new(vec![row(0), row(0), row(75), row(300), row(0)])
    }

    #[test]
    fn expansion_reads_mon_lvl_ex_per_difficulty() {
        let t = table();
        assert_eq!(area_level(&t, 2, 0, true), 75);
        assert_eq!(area_level(&t, 2, 1, true), 76);
        assert_eq!(area_level(&t, 2, 2, true), 77);
        assert_eq!(area_level(&t, 3, 2, true), 302, "a 16-bit level");
    }

    #[test]
    fn classic_reads_mon_lvl() {
        assert_eq!(area_level(&table(), 2, 1, false), 2);
    }

    #[test]
    fn no_line_for_unknown_or_levelless_areas() {
        let t = table();
        assert_eq!(area_level(&t, 4, 0, true), 0, "a level without an area level");
        assert_eq!(area_level(&t, 0, 0, true), 0, "level 0 (none)");
        assert_eq!(area_level(&t, 5, 0, true), 0, "a level past the table");
        assert_eq!(area_level(&t, -1, 0, true), 0, "a negative level");
        assert_eq!(area_level(&t, 2, 3, true), 0);
        assert_eq!(area_level(&t, 2, -1, true), 0, "an unknown difficulty");
        assert_eq!(area_level(&LevelTable::default(), 2, 0, true), 0, "no table");
    }

    const TSV: &str = "Name\tId\tMonLvl\tMonLvl(N)\tMonLvl(H)\tMonLvlEx\tMonLvlEx(N)\tMonLvlEx(H)\r\n\
Null\t0\t0\t0\t0\t0\t0\t0\r\n\
Act 1 - Town\t1\t0\t0\t0\t0\t0\t0\r\n\
Act 1 - Wilderness 1\t2\t1\t2\t3\t75\t76\t77\r\n\
Deep\t3\t4\t5\t6\t300\t301\t302\r\n\
Bad\t4\t4\t5\t6\tx\t99999\t\r\n";

    #[test]
    fn parses_suffixed_columns_across_all_difficulties() {
        let t = parse_levels(TSV.as_bytes());
        assert_eq!(t.len(), 5);
        assert_eq!(area_level(&t, 2, 0, true), 75);
        assert_eq!(area_level(&t, 2, 1, true), 76);
        assert_eq!(area_level(&t, 2, 2, true), 77);
        assert_eq!(area_level(&t, 2, 0, false), 1);
        assert_eq!(area_level(&t, 2, 1, false), 2);
        assert_eq!(area_level(&t, 2, 2, false), 3);
        assert_eq!(area_level(&t, 3, 2, true), 302);
        assert_eq!(area_level(&t, 1, 0, true), 0, "a town has no line");
        assert_eq!(area_level(&t, 4, 0, true), 0, "a malformed cell is no level");
        assert_eq!(area_level(&t, 4, 1, true), 0, "an out-of-range cell is no level");
        assert_eq!(area_level(&t, 4, 2, true), 0, "an empty cell is no level");
        assert_eq!(area_level(&t, 4, 0, false), 4, "the classic columns of the same row still read");
    }

    #[test]
    fn parses_numbered_columns() {
        let tsv = "Id\tMonLvl1\tMonLvl2\tMonLvl3\tMonLvl1Ex\tMonLvl2Ex\tMonLvl3Ex\n0\t0\t0\t0\t0\t0\t0\n1\t9\t10\t11\t80\t85\t90\n";
        let t = parse_levels(tsv.as_bytes());
        assert_eq!(t.len(), 2, "the trailing newline adds no row");
        assert_eq!(area_level(&t, 1, 0, true), 80);
        assert_eq!(area_level(&t, 1, 1, true), 85);
        assert_eq!(area_level(&t, 1, 2, true), 90);
        assert_eq!(area_level(&t, 1, 2, false), 11);
    }

    #[test]
    fn missing_columns_and_empty_files_give_no_levels() {
        assert!(parse_levels(b"").is_empty());
        assert!(parse_levels(b"Name\tId\n").is_empty());
        let t = parse_levels(b"Name\tId\nNull\t0\nTown\t1\n");
        assert_eq!(t.len(), 2);
        assert_eq!(area_level(&t, 1, 0, true), 0);
    }

    #[test]
    fn line_text_matches_the_string_fix() {
        assert_eq!(format_line(75), "Area Level 75");
    }

    #[test]
    fn automap_info_text_command_has_the_golden_encoding() {
        let mut expected = vec![0x01u8];
        expected.extend_from_slice(&14u16.to_le_bytes());
        expected.extend_from_slice(b"qol.area_level");
        expected.extend_from_slice(&1u16.to_le_bytes());
        expected.push(0x02);
        expected.push(Anchor::AutomapInfo.to_tag());
        assert_eq!(Anchor::AutomapInfo.to_tag(), 9);
        expected.extend_from_slice(&0.0f32.to_le_bytes());
        expected.extend_from_slice(&0.0f32.to_le_bytes());
        expected.extend_from_slice(&13u16.to_le_bytes());
        expected.extend_from_slice(b"Area Level 75");
        expected.extend_from_slice(&0xC7B3_77FFu32.to_le_bytes());
        expected.extend_from_slice(&26.0f32.to_le_bytes());
        expected.push(0x02);
        let layer = line_layer(75);
        let bytes = layer.encode().unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(SetLayer::decode(&bytes).unwrap(), layer);
        assert_eq!(
            bytes,
            [
                0x01, 0x0E, 0x00, b'q', b'o', b'l', b'.', b'a', b'r', b'e', b'a', b'_', b'l', b'e', b'v', b'e', b'l', 0x01, 0x00, 0x02, 0x09, 0, 0,
                0, 0, 0, 0, 0, 0, 0x0D, 0x00, b'A', b'r', b'e', b'a', b' ', b'L', b'e', b'v', b'e', b'l', b' ', b'7', b'5', 0xFF, 0x77, 0xB3,
                0xC7, 0x00, 0x00, 0xD0, 0x41, 0x02,
            ]
        );
    }

    fn ready_state() -> AreaLevelState {
        let mut s = AreaLevelState::default();
        s.set_levels(table());
        s.set_difficulty(Some(1));
        s
    }

    #[test]
    fn the_layer_is_set_once_per_area_and_difficulty_level() {
        let mut s = ready_state();
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
        assert_eq!(s.update(2), Update::Keep, "retained: no resend");
        assert_eq!(s.update(3), Update::Set(line_layer(301)));
    }

    #[test]
    fn the_layer_is_cleared_in_an_area_without_a_level() {
        let mut s = ready_state();
        assert_eq!(s.update(0), Update::Keep, "nothing shown, nothing to clear");
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
        assert_eq!(s.update(4), Update::Clear);
        assert_eq!(s.update(4), Update::Keep);
    }

    #[test]
    fn the_layer_is_cleared_without_a_difficulty_or_table_and_on_reset() {
        let mut s = ready_state();
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
        s.set_difficulty(None);
        assert_eq!(s.update(2), Update::Clear);
        s.set_difficulty(Some(0));
        assert_eq!(s.update(2), Update::Set(line_layer(75)));
        assert!(s.reset(), "a shown layer needs clearing on disable");
        assert!(!s.reset());
        let mut empty = AreaLevelState::default();
        assert!(!empty.has_levels());
        assert_eq!(empty.update(2), Update::Keep);
    }

    #[test]
    fn a_difficulty_change_in_the_same_area_resends_the_layer() {
        let mut s = ready_state();
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
        s.set_difficulty(Some(2));
        assert_eq!(s.update(2), Update::Set(line_layer(77)));
    }

    #[test]
    fn invalidate_resends_after_a_failed_host_call() {
        let mut s = ready_state();
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
        s.invalidate();
        assert_eq!(s.update(2), Update::Set(line_layer(76)));
    }
}
