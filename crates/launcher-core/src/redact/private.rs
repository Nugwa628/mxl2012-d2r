//! What identifies this player, collected from the system and from the logs, and the cleaner that takes it out.

use std::collections::BTreeSet;

use super::{redact_emails, redact_home_dirs, redact_ips, redact_secrets};

/// Names and values that must not be in a report.
#[derive(Debug, Clone, Default)]
pub struct Private {
    pub homes: Vec<String>,
    pub users: Vec<String>,
    pub computers: Vec<String>,
    pub accounts: Vec<String>,
    pub secrets: Vec<String>,
}

/// Names that say nothing about the player but are ordinary words in the logs; only removed from home paths.
const ORDINARY_NAMES: &[&str] = &[
    "account", "admin", "administrator", "all users", "amazon", "app", "assassin", "barbarian", "build", "cache",
    "character", "client", "computer", "console", "data", "debug", "deck", "default", "default user", "desktop",
    "device", "diablo", "driver", "druid", "error", "frame", "game", "gamer", "games", "gaming", "guest", "home",
    "info", "intel", "laptop", "launcher", "linux", "local", "localhost", "loopback", "main", "master", "media",
    "mods", "necromancer", "nobody", "none", "null", "nvidia", "owner", "paladin", "player", "public", "radeon",
    "realm", "render", "root", "server", "settings", "shader", "sorceress", "steam", "steamuser", "system", "test",
    "tester", "texture", "thread", "true", "false", "ubuntu", "unknown", "user", "username", "users", "vulkan",
    "warlock", "window", "windows", "world",
];

/// Where a name is replaced: the shorter it is, the more it looks like a part of a normal word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Anywhere,
    WordStart,
    Word,
    /// Only as a whole path segment, as a quoted value or before `@`.
    Segment,
}

fn reach(name: &str) -> Option<Reach> {
    let len = name.chars().count();
    if len == 0 || ORDINARY_NAMES.contains(&name.to_lowercase().as_str()) || name.chars().all(|c| c.is_ascii_digit()) && len < 5 {
        return None;
    }
    Some(match len {
        1 => Reach::Segment,
        _ if !name.is_ascii() => Reach::Anywhere,
        2 | 3 => Reach::Segment,
        4 => Reach::Word,
        5 | 6 => Reach::WordStart,
        _ => Reach::Anywhere,
    })
}

struct Needle {
    chars: Vec<char>,
    text: String,
    reach: Reach,
    /// An 8.3 name: digits follow the `~`.
    digits: bool,
    label: &'static str,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn json_escaped(name: &str, upper: bool) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            out.push_str(&if upper { format!("\\u{unit:04X}") } else { format!("\\u{unit:04x}") });
        }
    }
    out
}

fn percent_encoded(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/:\\".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The name as logs may write it: plain, escaped in JSON, percent-encoded, or damaged by a wrong code page.
fn spellings(name: &str) -> BTreeSet<String> {
    let damaged = name.chars().map(|c| if c.is_ascii() { c } else { '\u{FFFD}' }).collect();
    let mut all = BTreeSet::from([name.to_string(), percent_encoded(name)]);
    if !name.is_ascii() {
        all.extend([json_escaped(name, false), json_escaped(name, true)]);
        if name.chars().any(|c| c.is_ascii_alphanumeric()) {
            all.insert(damaged);
        }
    }
    all
}

/// The start of the 8.3 form Windows gives a long folder name, up to and with the `~`.
fn short_name_stem(name: &str) -> Option<String> {
    let plain: String = name.chars().filter(|c| !matches!(c, ' ' | '.')).collect();
    let long = plain.len() != name.len() || plain.chars().count() > 8;
    (long && plain.is_ascii() && plain.len() >= 2)
        .then(|| format!("{}~", plain.chars().take(6).collect::<String>().to_uppercase()))
}

pub struct Cleaner {
    homes: Vec<String>,
    needles: Vec<Needle>,
}

impl Cleaner {
    pub fn new(private: &Private) -> Cleaner {
        let mut cleaner = Cleaner { homes: Vec::new(), needles: Vec::new() };
        for home in &private.homes {
            cleaner.add_home(home);
        }
        for (names, label) in [
            (&private.accounts, "<account>"),
            (&private.computers, "<computer>"),
            (&private.users, "<user>"),
        ] {
            for name in names {
                cleaner.add_name(name, label);
            }
        }
        for secret in private.secrets.iter().filter(|s| s.chars().count() >= 4) {
            cleaner.add_needle(secret, Reach::Anywhere, false, "<redacted>");
        }
        cleaner.sort();
        cleaner
    }

    /// Also removes the user and account names that `text` itself gives away.
    pub fn learn(&mut self, text: &str) {
        let users: BTreeSet<&str> = home_users(text).into_iter().map(|h| &text[h.user..h.end]).collect();
        let accounts: BTreeSet<&str> = account_values(text).into_iter().map(|(start, end)| &text[start..end]).collect();
        for user in users {
            self.add_name(user, "<user>");
        }
        for account in accounts {
            self.add_name(account, "<account>");
        }
        self.sort();
    }

    pub fn clean(&self, text: &str) -> String {
        let text = redact_secrets(text);
        let text = redact_patterns(&text);
        let text = redact_emails(&text);
        let text = redact_home_dirs(&text, &self.homes);
        let text = redact_home_users(&text);
        let text = redact_accounts(&text);
        let text = self.redact_names(&text);
        redact_ips(&text)
    }

    fn add_home(&mut self, home: &str) {
        let home = home.trim().trim_end_matches(['/', '\\']);
        if home.chars().count() < 4 {
            return;
        }
        for spelling in spellings(home) {
            if spelling.starts_with('/') {
                self.homes.push(format!("Z:{spelling}"));
            }
            self.homes.push(spelling);
        }
    }

    fn add_name(&mut self, name: &str, label: &'static str) {
        let name = name.trim();
        if let Some(stem) = short_name_stem(name) {
            self.add_needle(&stem, Reach::WordStart, true, label);
        }
        if let Some(reach) = reach(name) {
            for spelling in spellings(name) {
                self.add_needle(&spelling, reach, false, label);
            }
        }
    }

    fn add_needle(&mut self, text: &str, reach: Reach, digits: bool, label: &'static str) {
        if !self.needles.iter().any(|n| n.text == text) {
            let chars = text.chars().map(fold).collect();
            self.needles.push(Needle { chars, text: text.to_string(), reach, digits, label });
        }
    }

    /// Longest first, so that a name inside a longer one never leaves the rest behind.
    fn sort(&mut self) {
        self.needles.sort_by_key(|n| std::cmp::Reverse(n.chars.len()));
    }

    fn redact_names(&self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let mut i = 0;
        let mut before = None;
        while let Some(c) = input[i..].chars().next() {
            let first = fold(c);
            let hit = self
                .needles
                .iter()
                .filter(|n| n.chars[0] == first)
                .find_map(|n| n.match_end(input, i, before).map(|end| (end, n.label)));
            if let Some((end, label)) = hit {
                out.push_str(label);
                before = Some('>');
                i = end;
            } else {
                out.push(c);
                before = Some(c);
                i += c.len_utf8();
            }
        }
        out
    }
}

impl Needle {
    fn match_end(&self, input: &str, start: usize, before: Option<char>) -> Option<usize> {
        let mut rest = input[start..].char_indices();
        let mut end = start;
        for want in &self.chars {
            let (at, c) = rest.next()?;
            if fold(c) != *want {
                return None;
            }
            end = start + at + c.len_utf8();
        }
        if self.digits {
            let digits = input[end..].bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            end += digits;
        }
        let after = input[end..].chars().next();
        let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        let word = !letter(before) && !letter(after);
        let ok = match self.reach {
            Reach::Anywhere => true,
            Reach::WordStart => !letter(before),
            Reach::Word => word,
            Reach::Segment => {
                let separator = |c: Option<char>| matches!(c, Some('/' | '\\'));
                let open_end = after.is_none_or(|c| c.is_whitespace() || "/\\\"'<>|:;,)]}".contains(c));
                let quoted = matches!(before, Some('"' | '\''))
                    && after == before
                    && input[start..end] == self.text
                    && !input[end + 1..].trim_start().starts_with(':');
                separator(before) && open_end
                    || quoted
                    || !before.is_some_and(char::is_alphanumeric) && after == Some('@')
            }
        };
        ok.then_some(end)
    }
}

// ---------------------------------------------------------------- home folders of any user

struct HomeUser {
    /// Start of the path up to the home folder, when nothing but the root comes before it.
    root: Option<usize>,
    user: usize,
    end: usize,
}

fn is_separator(b: u8) -> bool {
    matches!(b, b'/' | b'\\')
}

fn skip_separators(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(|b| is_separator(*b)) {
        i += 1;
    }
    i
}

fn home_root_end(bytes: &[u8], i: usize) -> Option<usize> {
    let word = |i: usize, word: &str| {
        let end = i + word.len();
        let found = bytes.get(i..end).is_some_and(|s| s.eq_ignore_ascii_case(word.as_bytes()));
        (found && bytes.get(end).is_some_and(|b| is_separator(*b))).then(|| skip_separators(bytes, end))
    };
    word(i, "home")
        .or_else(|| word(i, "users"))
        .or_else(|| word(i, "documents and settings"))
        .or_else(|| word(i, "run").and_then(|i| word(i, "media")))
}

fn user_segment_end(input: &str, start: usize) -> usize {
    let rest = &input[start..];
    let stop = |c: char| c.is_control() || "/\\\"',;()[]{}<>:|".contains(c);
    let end = rest.find(stop).unwrap_or(rest.len());
    let segment = &rest[..end];
    let is_folder = rest[end..].starts_with(['/', '\\']);
    if is_folder && segment.len() <= 128 && !segment.starts_with(' ') && !segment.ends_with(' ') {
        return start + end;
    }
    start + segment.find(char::is_whitespace).unwrap_or(segment.len())
}

fn home_users(input: &str) -> Vec<HomeUser> {
    let bytes = input.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !is_separator(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = skip_separators(bytes, i);
        let word_before = |at: usize| at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || b"_.-~".contains(&bytes[at - 1]));
        let drive = start >= 2 && bytes[start - 1] == b':' && bytes[start - 2].is_ascii_alphabetic() && !word_before(start - 2);
        if start > 0 && bytes[start - 1] == b':' && !drive && i - start == 2 {
            continue;
        }
        let Some(user) = home_root_end(bytes, i) else { continue };
        let end = user_segment_end(input, user);
        let name = &input[user..end];
        // "home/.cache" is a folder of a home that is itself called "home".
        if name.is_empty() || name.starts_with('.') || name.eq_ignore_ascii_case("public") {
            continue;
        }
        let root = if drive { Some(start - 2) } else { (!word_before(start)).then_some(start) };
        found.push(HomeUser { root, user, end });
        i = end;
    }
    found
}

fn redact_home_users(input: &str) -> String {
    let spans = home_users(input).into_iter().map(|h| match h.root {
        Some(root) => (root, h.end, "~"),
        None => (h.user, h.end, "<user>"),
    });
    replace_spans(input, spans)
}

fn replace_spans<'a>(input: &str, spans: impl IntoIterator<Item = (usize, usize, &'a str)>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut done = 0;
    for (start, end, with) in spans {
        if start >= done {
            out.push_str(&input[done..start]);
            out.push_str(with);
            done = end;
        }
    }
    out.push_str(&input[done..]);
    out
}

// ---------------------------------------------------------------- account names

const ACCOUNT_KEYS: &[&str] = &[
    "account", "account_name", "account-name", "accountname", "account_id", "account-id", "accountid", "acct",
    "battletag", "battle_tag", "battle-tag", "bnet_id", "login", "steam_id", "steamid", "user", "user_name",
    "user-name", "username",
];
const ACCOUNT_PHRASES: &[&str] = &["signed in as ", "logged in as ", "log in as ", "sign in as "];
const NO_ACCOUNT: &[&str] = &["", "-", "local", "none", "null", "true", "false", "some", "<account>", "<user>", "~"];

fn is_key_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

/// The spans of the values of account fields, without quotes.
fn account_values(input: &str) -> Vec<(usize, usize)> {
    let bytes = input.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !is_key_byte(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_key_byte(bytes[i]) {
            i += 1;
        }
        let key = &input[start..i];
        let value = if ACCOUNT_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            account_field(input, start, i)
        } else {
            None
        };
        if let Some((from, to)) = value.or_else(|| account_phrase(input, start)) {
            if !NO_ACCOUNT.contains(&input[from..to].to_ascii_lowercase().as_str()) && !input[from..to].starts_with('<') {
                found.push((from, to));
                i = to;
            }
        }
    }
    found
}

fn skip_blanks(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    i
}

fn value_end(input: &str, from: usize) -> usize {
    let stop = |c: char| c.is_whitespace() || c.is_control() || ",;&)]}\"'\\".contains(c);
    input[from..].find(stop).map_or(input.len(), |n| from + n)
}

fn account_field(input: &str, start: usize, key_end: usize) -> Option<(usize, usize)> {
    let bytes = input.as_bytes();
    // A JSON text inside a string writes its quotes as \".
    let quote_at = |i: usize| match bytes.get(i) {
        Some(b'"' | b'\'') => Some(i + 1),
        Some(b'\\') if bytes.get(i + 1) == Some(&b'"') => Some(i + 2),
        _ => None,
    };
    let quoted_key = start > 0 && matches!(bytes[start - 1], b'"' | b'\'') && quote_at(key_end).is_some();
    let mut i = skip_blanks(bytes, if quoted_key { quote_at(key_end)? } else { key_end });
    let colon = match bytes.get(i)? {
        b'=' => false,
        b':' if bytes.get(i + 1) != Some(&b':') => true,
        _ => return None,
    };
    i = skip_blanks(bytes, i + 1);
    if input[i..].starts_with("Some(") {
        i += 5;
    }
    if let Some(from) = quote_at(i) {
        let len = input[from..].find(['"', '\\', '\n', '\r']).unwrap_or(input.len() - from);
        let len = if bytes[i] == b'\'' { input[from..].find(['\'', '\n', '\r']).unwrap_or(len) } else { len };
        return Some((from, from + len));
    }
    let end = value_end(input, i);
    // "user=3.2ms" is a time, "account: could not sign in" a message.
    let amount = bytes.get(i).is_some_and(u8::is_ascii_digit) && input[start..key_end].to_ascii_lowercase().starts_with("user");
    let prose = colon && !quoted_key && !super::ends_value_list(bytes, end);
    (!amount && !prose).then_some((i, end))
}

fn account_phrase(input: &str, start: usize) -> Option<(usize, usize)> {
    let phrase = ACCOUNT_PHRASES
        .iter()
        .find(|p| input.as_bytes()[start..].get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p.as_bytes())))?;
    let from = start + phrase.len();
    let from = from + usize::from(input[from..].starts_with(['"', '\'']));
    let end = value_end(input, from);
    Some((from, from + input[from..end].trim_end_matches(['.', '!']).len()))
}

fn redact_accounts(input: &str) -> String {
    replace_spans(input, account_values(input).into_iter().map(|(start, end)| (start, end, "<account>")))
}

// ---------------------------------------------------------------- values that are private by their form

fn redact_patterns(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    let mut before = None;
    while let Some(c) = input[i..].chars().next() {
        let word_before = before.is_some_and(|b: char| b.is_alphanumeric());
        let hit = if input[i..].starts_with("-----BEGIN ") {
            private_key_end(input, i).map(|end| (end, "<redacted-key>"))
        } else if input[i..].starts_with("://") {
            url_login_end(input, i + 3).map(|end| (end, "://<redacted>"))
        } else if !word_before && c.is_alphanumeric() {
            private_token(input, i, before)
        } else {
            None
        };
        if let Some((end, with)) = hit {
            spans.push((i, end, with));
            before = bytes.get(end - 1).copied().map(char::from);
            i = end;
        } else {
            before = Some(c);
            i += c.len_utf8();
        }
    }
    replace_spans(input, spans)
}

fn private_key_end(input: &str, start: usize) -> Option<usize> {
    let line_end = input[start..].find('\n').map_or(input.len(), |n| start + n);
    if !input[start..line_end].contains("PRIVATE KEY") {
        return None;
    }
    let after = start + "-----BEGIN ".len();
    let close = input[after..].find("-----END ").map(|n| after + n + "-----END ".len());
    Some(close.map_or(input.len(), |from| input[from..].find("-----").map_or(input.len(), |n| from + n + 5)))
}

/// `user:password@` or `user@` of a URL whose host part starts at `from`.
fn url_login_end(input: &str, from: usize) -> Option<usize> {
    let host_end = input[from..]
        .find(|c: char| c.is_whitespace() || "/\\\"'<>?#,;".contains(c))
        .map_or(input.len(), |n| from + n);
    input[from..host_end].rfind('@').map(|n| from + n + 1)
}

fn run_len(bytes: &[u8], ok: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|b| ok(**b)).count()
}

fn is_grouped_hex(bytes: &[u8], groups: &[usize], separators: &[u8]) -> bool {
    let mut i = 0;
    for (n, len) in groups.iter().enumerate() {
        if n > 0 {
            if !bytes.get(i).is_some_and(|b| separators.contains(b)) {
                return false;
            }
            i += 1;
        }
        if !bytes.get(i..i + len).is_some_and(|g| g.iter().all(u8::is_ascii_hexdigit)) {
            return false;
        }
        i += len;
    }
    !bytes.get(i).is_some_and(|b| b.is_ascii_alphanumeric() || separators.contains(b))
}

const TOKEN_PREFIXES: &[&str] = &["ghp_", "gho_", "ghs_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "AKIA"];

fn private_token(input: &str, i: usize, before: Option<char>) -> Option<(usize, &'static str)> {
    let rest = &input.as_bytes()[i..];
    if is_grouped_hex(rest, &[8, 4, 4, 4, 12], b"-") {
        return Some((i + 36, "<redacted-id>"));
    }
    if !matches!(before, Some(':' | '-')) && (is_grouped_hex(rest, &[2; 6], b":") || is_grouped_hex(rest, &[2; 6], b"-")) {
        return Some((i + 17, "<redacted-address>"));
    }
    if rest.starts_with(b"S-1-5-21-") {
        return Some((i + run_len(rest, |b| b.is_ascii_digit() || matches!(b, b'S' | b'-')), "<redacted-id>"));
    }
    if rest.starts_with(b"eyJ") {
        let len = run_len(rest, |b| b.is_ascii_alphanumeric() || b"-_.=".contains(&b));
        if len >= 20 && rest[..len].contains(&b'.') {
            return Some((i + len, "<redacted>"));
        }
    }
    if TOKEN_PREFIXES.iter().any(|p| rest.starts_with(p.as_bytes())) {
        let len = run_len(rest, |b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
        if len >= 16 {
            return Some((i + len, "<redacted>"));
        }
    }
    // The Battle.net web token: US-<32 hex>-<number>.
    if rest.len() > 36 && rest[2] == b'-' && rest[..2].iter().all(u8::is_ascii_alphabetic) && rest[35] == b'-' {
        let digits = run_len(&rest[36..], |b| b.is_ascii_digit());
        if digits > 0 && rest[3..35].iter().all(u8::is_ascii_hexdigit) {
            return Some((i + 36 + digits, "<redacted>"));
        }
    }
    if rest.starts_with(b"7656119") && run_len(rest, |b| b.is_ascii_digit()) == 17 {
        return Some((i + 17, "<account>"));
    }
    battle_tag_end(input, i).map(|end| (end, "<account>"))
}

/// `Name#1234`: 3 to 12 letters and digits starting with a letter, then 4 to 7 digits.
fn battle_tag_end(input: &str, i: usize) -> Option<usize> {
    let rest = &input[i..];
    let name_len = rest.find(|c: char| !c.is_alphanumeric())?;
    let name = &rest[..name_len];
    if !rest[name_len..].starts_with('#') {
        return None;
    }
    let digits = run_len(rest.as_bytes().get(name_len + 1..)?, |b| b.is_ascii_digit());
    let end = name_len + 1 + digits;
    let closed = !rest[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
    let ok = (2..=12).contains(&name.chars().count())
        && name.chars().next().is_some_and(char::is_alphabetic)
        && !name.eq_ignore_ascii_case("peer")
        && (4..=7).contains(&digits)
        && closed;
    ok.then_some(i + end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(parts: &[&str], separator: &str) -> String {
        parts.join(separator)
    }

    fn private(user: &str) -> Private {
        Private {
            homes: vec![home(&["C:", "Users", user], "\\"), home(&["", "home", user], "/")],
            users: vec![user.into()],
            ..Private::default()
        }
    }

    const NAMES: [&str; 14] = [
        "Al", "Bo", "max", "Erik", "Ender", "sirina", "Annabelle", "John Smith", "J. R. Doe", "Jörg", "Zoë K", "王伟", "Дмитрий",
        "けんじ",
    ];

    #[test]
    fn a_user_name_is_gone_from_every_spelling_of_its_folder() {
        for name in NAMES {
            let cleaner = Cleaner::new(&private(name));
            let win = home(&["C:", "Users", name], "\\");
            let linux = home(&["", "home", name], "/");
            let json = win.replace('\\', "\\\\");
            for text in [
                format!("open {win}\\AppData\\Local\\x.log failed"),
                format!("open {}\\AppData", win.to_lowercase()),
                format!("open {}/AppData/Local", win.replace('\\', "/")),
                format!("{{\"path\":\"{json}\\\\Saved Games\",\"n\":1}}"),
                format!("{{\"path\":\"{}\\\\Saved Games\"}}", json_escaped(&json, false)),
                format!("{{\"path\":\"{}\\\\Saved Games\"}}", json_escaped(&json, true)),
                format!("{{\"path\":\"{}\\/x\"}}", linux.replace('/', "\\/")),
                format!("dir {linux}/.d2r-client/logs"),
                format!("dir {linux}"),
                format!("(\"{linux}\", 3)"),
                format!("Z:{}\\games", linux.replace('/', "\\")),
                format!("z:{}\\\\games", linux.replace('/', "\\\\")),
                format!("\\\\?\\unix{}\\games", linux.replace('/', "\\")),
                format!("file://{}/a.txt", percent_encoded(&linux)),
                format!("/run/media/{name}/Disk/x"),
                format!("/mnt/old/Users/{name}/x"),
                format!("D:\\Backup\\{name}\\x"),
            ] {
                let out = cleaner.clean(&text);
                let lower = out.to_lowercase();
                for spelling in spellings(name).iter().map(|s| s.to_lowercase()) {
                    let left = if spelling.is_ascii() && spelling.len() < 4 {
                        lower.split(|c: char| !c.is_alphanumeric()).any(|word| word == spelling)
                    } else {
                        lower.contains(&spelling)
                    };
                    assert!(!left, "{name}: {text} -> {out}");
                }
                assert_eq!(cleaner.clean(&out), out, "not stable");
            }
        }
    }

    #[test]
    fn short_folder_names_are_removed() {
        let cleaner = Cleaner::new(&private("John Smith"));
        let temp = home(&["C:", "Users", "JOHNSM~1", "AppData"], "\\");
        for text in [temp.as_str(), "D:\\x\\johnsm~2\\y", "TEMP=JOHNSM~1"] {
            assert!(!cleaner.clean(text).to_lowercase().contains("johnsm"), "{text}");
        }
        let cleaner = Cleaner::new(&private("Alexandria"));
        assert_eq!(cleaner.clean("D:\\ALEXAN~1\\x"), "D:\\<user>\\x");
    }

    #[test]
    fn a_short_or_ordinary_name_does_not_touch_normal_words() {
        let line = "alloc 12 MB, normal map al=3 all al-Qa max=12 \"max\": 4 maximum real AL enderman render shader player \
            programs prewarm users: 3 bond bo.x Bob";
        for name in ["Al", "Bo", "max", "player", "render", "User"] {
            assert_eq!(Cleaner::new(&private(name)).clean(line), line, "{name}");
        }
        let cleaner = Cleaner::new(&private("Ender"));
        assert_eq!(cleaner.clean("render sender ender Ender's enderfile"), "render sender <user> <user>'s <user>file");
        let cleaner = Cleaner::new(&private("Erik"));
        assert_eq!(cleaner.clean("Erika erik generik Erik_2"), "Erika <user> generik <user>_2");
        let cleaner = Cleaner::new(&private("Al"));
        assert_eq!(cleaner.clean("ssh Al@box as \"Al\""), "ssh <user>@box as \"<user>\"");
    }

    #[test]
    fn unknown_users_in_home_paths_are_removed_and_learned() {
        let mut cleaner = Cleaner::new(&Private::default());
        let text = format!("cache {}\\AppData, built by Wilhelmina", home(&["Z:", "home", "wilhelmina"], "\\"));
        cleaner.learn(&text);
        assert_eq!(cleaner.clean(&text), "cache ~\\AppData, built by <user>");
        let spaced = format!("see {}\\AppData\\x and D:\\y", home(&["C:", "Users", "Eva Maria B"], "\\"));
        assert_eq!(cleaner.clean(&spaced), "see ~\\AppData\\x and D:\\y");
        let public = home(&["C:", "Users", "Public"], "\\");
        assert_eq!(cleaner.clean(&format!("{public}\\x")), format!("{public}\\x"));
        let cache = home(&["", "srv", "home", ".cache", "x"], "/");
        assert_eq!(cleaner.clean(&cache), cache);
        let host = home(&["https:", "", "home", "x and data", "home"], "/");
        assert_eq!(cleaner.clean(&host), host);
    }

    #[test]
    fn the_computer_name_is_removed() {
        let private = Private { computers: vec!["DESKTOP-7QX2".into(), "sirina-pc".into()], ..Private::default() };
        let out = Cleaner::new(&private).clean("host desktop-7qx2, \\\\DESKTOP-7QX2\\share, sirina-pc.local");
        assert_eq!(out, "host <computer>, \\\\<computer>\\share, <computer>.local");
    }

    #[test]
    fn account_names_are_removed_but_the_character_stays() {
        let private = Private { accounts: vec!["Stormcaller".into()], ..Private::default() };
        let mut cleaner = Cleaner::new(&private);
        let text = "restored realm=R account=Mausi77 char=Totemia\n{\"account\":\"Frau Holle\",\"character\":\"Amaja\"}\n\
            Member { user: \"Totemia*x\", account: Some(\"Zed_99\"), character: \"Totemia\" }\nlogin: signed in as Kiwi22.\n\
            friend Stormcaller online, Mausi77 left\nBattleTag Drache#21345 id 76561190000000001";
        cleaner.learn(text);
        let out = cleaner.clean(text);
        for gone in ["Mausi77", "Frau Holle", "Zed_99", "Kiwi22", "Stormcaller", "Drache", "21345", "7656119"] {
            assert!(!out.contains(gone), "{gone}: {out}");
        }
        for kept in ["char=Totemia", "\"character\":\"Amaja\"", "character: \"Totemia\""] {
            assert!(out.contains(kept), "{kept}: {out}");
        }
        assert_eq!(cleaner.clean(&out), out);

        let plain = "restored account=local char=X user=3.2ms create_account=true account: could not connect, compile #3 of ps#4";
        assert_eq!(Cleaner::new(&Private::default()).clean(plain), plain);
        assert_eq!(cleaner.clean("account: Mira\n"), "account: <account>\n");
    }

    #[test]
    fn values_that_are_private_by_their_form_are_removed() {
        let cleaner = Cleaner::new(&Private { secrets: vec!["a1b2c3d4".into()], ..Private::default() });
        let hex = "0123456789abcdef0123456789abcdef";
        let key = ["-----BEGIN RSA", "PRIVATE KEY-----"].join(" ");
        for (text, gone) in [
            ("id 11111111-2222-3333-4444-555555555555 end".to_string(), "3333"),
            ("mac 00:1a:2B:3c:4d:5e end".into(), "2B"),
            ("mac 00-1a-2B-3c-4d-5e end".into(), "2B"),
            ("sid S-1-5-21-111-222-333-1001 end".into(), "222"),
            (format!("st US-{hex}-123456 end"), "abcdef"),
            ("jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln end".into(), "eyJ"),
            ("get https://bob:hunter2@example.org/x end".into(), "hunter2"),
            (format!("{key}\nMIIabc\n-----END RSA PRIVATE KEY----- end"), "MIIabc"),
            ("volume A1B2C3D4 end".into(), "A1B2"),
            ("api_key=zzz9999 end".into(), "zzz9999"),
            ("mail to max.muster@example.org end".into(), "muster"),
            ("from 203.0.113.7 or peer_198.51.100.3:4000 or 2001:db8::7 end".into(), "113"),
            ("from 203.0.113.7 or peer_198.51.100.3:4000 or 2001:db8::7 end".into(), "198.51"),
            ("from 203.0.113.7 or peer_198.51.100.3:4000 or 2001:db8::7 end".into(), "db8"),
        ] {
            let out = cleaner.clean(&text);
            assert!(!out.contains(gone) && out.ends_with(" end"), "{text} -> {out}");
            assert_eq!(cleaner.clean(&out), out);
        }
    }

    #[test]
    fn game_log_lines_stay_readable() {
        let text = "1211 glass pass: 4 pipelines ([(0, 0), (0, 4)]), pass=2 passes\n\
            standard: ps c557999cc08a016c5045931ac3df56a7948665ae9cfb525e3479613a3d10c269 at 0x00006ffff6b95f10\n\
            {\"adapter\":\"AMD Radeon RX 9070 XT (RADV GFX1201)\",\"driver_info\":\"Mesa 26.3.2\"}\n\
            d2r-client 1.0.13 os 10.0.26100.4349 utc: 2026-12-24T23:59:06.510Z local=127.0.0.1x\n\
            thread 'main' (360) panicked at src/crash.rs:24:37: token 12\n   3: core::panicking::panic_fmt";
        assert_eq!(Cleaner::new(&private("Al")).clean(text), text);
    }
}
