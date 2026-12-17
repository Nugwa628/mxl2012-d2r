//! Voice-line chat limiter: Baal's laugh once per 30 s and the Act 5 soldiers' calls once per 5 s, through the `ui.subtitle` hook.

/// The `vo.json` key of Baal's laugh, which Median's skills and missiles reach.
pub const LIMITED_KEY: &str = "baallaugh1";
/// Baal's laugh cooldown in milliseconds.
pub const COOLDOWN_MS: u64 = 30_000;
/// The Act 5 soldiers' "Over here!" line (summon missiles).
pub const SOLDIER_OVER_HERE: &str = "sol_overhere";
/// The Act 5 soldiers' "Help us!" line (death coil).
pub const SOLDIER_HELP_US: &str = "sol_helpus";
/// Cooldown of each soldier line in milliseconds.
pub const SOLDIER_COOLDOWN_MS: u64 = 5_000;
/// Longest sound path the game copies when it builds a voice key.
pub const PATH_MAX: usize = 0x9b;

/// A rate-limited voice key and its cooldown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limited {
    pub key: &'static str,
    pub cooldown_ms: u64,
}

pub const LIMITED_LINES: [Limited; 3] = [
    Limited { key: LIMITED_KEY, cooldown_ms: COOLDOWN_MS },
    Limited { key: SOLDIER_OVER_HERE, cooldown_ms: SOLDIER_COOLDOWN_MS },
    Limited { key: SOLDIER_HELP_US, cooldown_ms: SOLDIER_COOLDOWN_MS },
];

const fn lower(c: u8) -> u8 {
    if c.is_ascii_uppercase() { c + (b'a' - b'A') } else { c }
}

/// True when the sound `path` (for example `Monster\baal\baallaugh1.flac`) gives the voice key `key`: the file name after the
/// last `\` or `/`, up to its last `.`, without a trailing `_hd`, compared without case. Empty paths give no key.
pub fn path_key_is(path: &str, key: &str) -> bool {
    let bytes = &path.as_bytes()[..path.len().min(PATH_MAX)];
    let mut start = 0;
    let mut end = bytes.len();
    for (i, &c) in bytes.iter().enumerate() {
        if c == b'\\' || c == b'/' {
            start = i + 1;
            end = bytes.len();
        } else if c == b'.' {
            end = i;
        }
    }
    if end - start >= 3 && bytes[end - 3] == b'_' && lower(bytes[end - 2]) == b'h' && lower(bytes[end - 1]) == b'd' {
        end -= 3;
    }
    let name = &bytes[start..end];
    !name.is_empty() && name.len() == key.len() && name.iter().zip(key.bytes()).all(|(&a, b)| lower(a) == b)
}

/// A line at `now` (ms) goes to the chat when none went out yet (`last` 0) or the last one is at least `cooldown_ms` ago.
/// A clock that went back counts as "long ago", so no line is lost for good.
pub const fn line_allowed(now: u64, last: u64, cooldown_ms: u64) -> bool {
    last == 0 || now < last || now - last >= cooldown_ms
}

/// The index in [`LIMITED_LINES`] of the voice key `key` (the game lower-cases it), or `None` for a line that is not limited.
pub fn limited_index_for_key(key: &str) -> Option<usize> {
    LIMITED_LINES.iter().position(|l| l.key.eq_ignore_ascii_case(key))
}

/// The index in [`LIMITED_LINES`] of the key a sound `path` gives, or `None` for a line that is not limited.
pub fn limited_index_for_path(path: &str) -> Option<usize> {
    LIMITED_LINES.iter().position(|l| path_key_is(path, l.key))
}

/// What to do with one voice subtitle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Throttled,
}

/// The last time (ms, 0 = never) each limited line went to the chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Throttle {
    last: [u64; LIMITED_LINES.len()],
}

impl Throttle {
    /// Judges a subtitle with voice key `voice_key` at `now_ms`; a limited line that passes is recorded, one that is
    /// throttled leaves the cooldown running from the line that went out.
    pub fn check(&mut self, voice_key: Option<&str>, now_ms: u64) -> Verdict {
        let Some(index) = voice_key.and_then(limited_index_for_key) else {
            return Verdict::Pass;
        };
        if line_allowed(now_ms, self.last[index], LIMITED_LINES[index].cooldown_ms) {
            self.last[index] = now_ms;
            Verdict::Pass
        } else {
            Verdict::Throttled
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_keys_follow_the_game_rule() {
        assert!(path_key_is("Monster\\baal\\baallaugh1.flac", LIMITED_KEY));
        assert!(path_key_is("monster/baal/BaalLaugh1.wav", LIMITED_KEY));
        assert!(path_key_is("baallaugh1", LIMITED_KEY));
        assert!(path_key_is("Monster\\baal\\baallaugh1_hd.flac", LIMITED_KEY));
        assert!(path_key_is("a.b\\baallaugh1.flac", LIMITED_KEY));
        assert!(!path_key_is("Monster\\baal\\baallaugh2.flac", LIMITED_KEY));
        assert!(!path_key_is("Monster\\baal\\baallaugh10.flac", LIMITED_KEY));
        assert!(!path_key_is("Monster\\baal\\baallaugh.flac", LIMITED_KEY));
        assert!(!path_key_is("Monster\\soldier\\sol_overhere.flac", LIMITED_KEY));
        assert!(!path_key_is("Monster\\baal\\.flac", LIMITED_KEY));
        assert!(!path_key_is("", LIMITED_KEY));
        assert!(!path_key_is("Monster\\baal\\", LIMITED_KEY));
    }

    #[test]
    fn cooldown_is_thirty_seconds() {
        assert_eq!(COOLDOWN_MS, 30_000);
        assert!(line_allowed(5000, 0, COOLDOWN_MS));
        assert!(!line_allowed(5001, 5000, COOLDOWN_MS) && !line_allowed(5000, 5000, COOLDOWN_MS));
        assert!(!line_allowed(5000 + COOLDOWN_MS - 1, 5000, COOLDOWN_MS));
        assert!(line_allowed(5000 + COOLDOWN_MS, 5000, COOLDOWN_MS));
        assert!(line_allowed(5000 + 10 * COOLDOWN_MS, 5000, COOLDOWN_MS));
        assert!(line_allowed(4000, 5000, COOLDOWN_MS), "a clock that went back prints");
    }

    #[test]
    fn casts_every_four_seconds_print_at_one_thirty_three_and_sixty_five_seconds() {
        let (mut last, mut printed) = (0, Vec::new());
        for t in (1000..=71_000).step_by(4000) {
            if line_allowed(t, last, COOLDOWN_MS) {
                last = t;
                printed.push(t);
            }
        }
        assert_eq!(printed, [1000, 33_000, 65_000]);
    }

    #[test]
    fn limited_indexes_for_paths_and_keys() {
        assert_eq!(limited_index_for_path("Monster\\baal\\baallaugh1.flac"), Some(0));
        assert_eq!(limited_index_for_path("Monster\\soldier\\sol_overhere.flac"), Some(1));
        assert_eq!(limited_index_for_path("sol_helpus_hd.flac"), Some(2));
        assert_eq!(limited_index_for_path("Monster\\soldier\\sol_overhere2.flac"), None);
        assert_eq!(limited_index_for_path("Monster\\baal\\baallaugh2.flac"), None);
        assert_eq!(limited_index_for_path(""), None);
        assert_eq!(limited_index_for_key("baallaugh1"), Some(0));
        assert_eq!(limited_index_for_key("BaalLaugh1"), Some(0));
        assert_eq!(limited_index_for_key("sol_helpus"), Some(2));
        assert_eq!(limited_index_for_key("baallaugh2"), None);
        assert_eq!(LIMITED_LINES[1].cooldown_ms, 5000);
        assert_eq!(LIMITED_LINES[2].cooldown_ms, 5000);
    }

    #[test]
    fn baal_laugh_is_throttled_for_thirty_seconds_then_allowed_again() {
        let mut t = Throttle::default();
        assert_eq!(t.check(Some("baallaugh1"), 5000), Verdict::Pass);
        assert_eq!(t.check(Some("baallaugh1"), 5001), Verdict::Throttled);
        assert_eq!(t.check(Some("baallaugh1"), 5000 + COOLDOWN_MS - 1), Verdict::Throttled);
        assert_eq!(t.check(Some("baallaugh1"), 5000 + COOLDOWN_MS), Verdict::Pass);
        assert_eq!(t.check(Some("baallaugh1"), 5000 + COOLDOWN_MS + 1), Verdict::Throttled);
    }

    #[test]
    fn throttled_lines_do_not_extend_the_cooldown() {
        let mut t = Throttle::default();
        assert_eq!(t.check(Some("baallaugh1"), 1000), Verdict::Pass);
        for now in (5000..31_000).step_by(5000) {
            assert_eq!(t.check(Some("baallaugh1"), now), Verdict::Throttled);
        }
        assert_eq!(t.check(Some("baallaugh1"), 31_000), Verdict::Pass);
    }

    #[test]
    fn soldier_lines_have_their_own_five_second_cooldowns() {
        let mut t = Throttle::default();
        assert_eq!(t.check(Some("sol_overhere"), 1000), Verdict::Pass);
        assert_eq!(t.check(Some("sol_helpus"), 1500), Verdict::Pass, "another key has its own cooldown");
        assert_eq!(t.check(Some("sol_overhere"), 5999), Verdict::Throttled);
        assert_eq!(t.check(Some("sol_overhere"), 6000), Verdict::Pass);
        assert_eq!(t.check(Some("sol_helpus"), 6499), Verdict::Throttled);
        assert_eq!(t.check(Some("sol_helpus"), 6500), Verdict::Pass);
        assert_eq!(t.check(Some("baallaugh1"), 1600), Verdict::Pass, "Baal is independent of the soldiers");
    }

    #[test]
    fn other_voice_keys_and_missing_keys_are_untouched() {
        let mut t = Throttle::default();
        for now in [1000, 1001, 1002] {
            assert_eq!(t.check(Some("andariel_greet"), now), Verdict::Pass);
            assert_eq!(t.check(Some("baallaugh2"), now), Verdict::Pass);
            assert_eq!(t.check(Some(""), now), Verdict::Pass);
            assert_eq!(t.check(None, now), Verdict::Pass);
        }
        assert_eq!(t, Throttle::default());
    }

    #[test]
    fn a_clock_that_went_back_allows_the_line() {
        let mut t = Throttle::default();
        assert_eq!(t.check(Some("baallaugh1"), 90_000), Verdict::Pass);
        assert_eq!(t.check(Some("baallaugh1"), 1000), Verdict::Pass);
    }
}
