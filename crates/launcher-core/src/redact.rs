//! Takes private data out of log text. The rules are those of `d2r-client` (`src/diag/redact.rs`), extended by [`private`].

pub mod private;

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;

fn process_salt_state() -> &'static RandomState {
    static SALT: OnceLock<RandomState> = OnceLock::new();
    SALT.get_or_init(RandomState::new)
}

fn hash16(tag: u8, bytes: &[u8]) -> u16 {
    let mut hasher = process_salt_state().build_hasher();
    hasher.write_u8(tag);
    hasher.write(bytes);
    let h = hasher.finish();
    ((h ^ (h >> 16) ^ (h >> 32) ^ (h >> 48)) & 0xffff) as u16
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

fn redact_ip(ip: IpAddr) -> String {
    if is_loopback_ip(ip) {
        return "loopback".to_owned();
    }
    match ip {
        IpAddr::V4(v4) => format!("v4:peer#{:04x}", hash16(4, &v4.octets())),
        IpAddr::V6(v6) => format!("v6:peer#{:04x}", hash16(6, &v6.octets())),
    }
}

fn redact_socket_addr(addr: SocketAddr) -> String {
    format!("{}:{}", redact_ip(addr.ip()), addr.port())
}

fn is_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || p.contains('\\')
}

fn match_windows_prefix_len(slice: &str, prefix: &str) -> Option<usize> {
    let rb = slice.as_bytes();
    let pb = prefix.as_bytes();
    let mut ri = 0;
    let mut pi = 0;
    while pi < pb.len() {
        if ri >= rb.len() {
            return None;
        }
        if matches!(pb[pi], b'/' | b'\\') {
            if !matches!(rb[ri], b'/' | b'\\') {
                return None;
            }
            while pi < pb.len() && matches!(pb[pi], b'/' | b'\\') {
                pi += 1;
            }
            while ri < rb.len() && matches!(rb[ri], b'/' | b'\\') {
                ri += 1;
            }
        } else {
            if !rb[ri].eq_ignore_ascii_case(&pb[pi]) {
                return None;
            }
            ri += 1;
            pi += 1;
        }
    }
    Some(ri)
}

fn is_win_home_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    !(b.is_ascii_alphanumeric() || b == b'_')
}

fn is_unix_home_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-') {
        return false;
    }
    !(b == b'/' && i >= 2 && bytes[i - 2] == b':')
}

fn is_generic_user_stop(b: u8) -> bool {
    b < 0x20
        || b.is_ascii_whitespace()
        || matches!(
            b,
            b'/' | b'\\'
                | b'"'
                | b'\''
                | b','
                | b';'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'<'
                | b'>'
                | b':'
                | b'|'
        )
}

fn redact_home_dirs(input: &str, homes: &[String]) -> String {
    let mut sorted_homes: Vec<&str> = homes.iter().map(String::as_str).collect();
    sorted_homes.sort_by_key(|h| std::cmp::Reverse(h.len()));

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut active_end = None;
        for &home in &sorted_homes {
            let win = is_windows_path(home);
            let ok_before = if win {
                is_win_home_boundary_before(bytes, i)
            } else {
                is_unix_home_boundary_before(bytes, i)
            };
            if !ok_before {
                continue;
            }
            let matched_len = if win {
                match_windows_prefix_len(&input[i..], home)
            } else {
                input[i..].starts_with(home).then_some(home.len())
            };
            if let Some(len) = matched_len {
                let end = i + len;
                let ok_after = bytes.get(end).is_none_or(|&b| is_generic_user_stop(b));
                if ok_after {
                    active_end = Some(end);
                    break;
                }
            }
        }
        if let Some(end) = active_end {
            out.push('~');
            i = end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_secrets(input: &str) -> String {
    redact_standalone_cookie_paths(&redact_kv_secrets(&redact_cli_flags(input)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SecretKind {
    Secret,
    Cookie,
    CookiePath,
}

impl SecretKind {
    fn format_value(self, raw_val: &str) -> String {
        match self {
            Self::Secret => "<redacted>".to_owned(),
            Self::Cookie => "<redacted-cookie>".to_owned(),
            Self::CookiePath => redact_cookie_path_value(raw_val),
        }
    }
}

fn redact_cookie_path_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "<redacted-path>".to_owned();
    }
    let basename = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    format!("<redacted-path>/{basename}")
}

fn classify_cli_flag(flag_lower: &str) -> Option<SecretKind> {
    match flag_lower {
        "cookie-path" | "cookie_path" | "cookie-file" | "cookie_file" => {
            Some(SecretKind::CookiePath)
        }
        "cookie" | "bnet-cookie" | "cookie-data" | "cookie-payload" => Some(SecretKind::Cookie),
        "password" | "pass" | "passwd" | "pwd" | "token" | "auth-token" | "auth_token"
        | "session-token" | "session_token" | "game-token" | "game_token" | "secret"
        | "join-ticket" | "join_ticket" | "ticket" | "machine-guid" | "machine_guid"
        | "volume-serial" | "volume_serial" | "api-key" | "access-token" | "session-id" => Some(SecretKind::Secret),
        _ => None,
    }
}

const KV_KEYS: &[(&str, SecretKind)] = &[
    ("cookie_path", SecretKind::CookiePath),
    ("cookie-path", SecretKind::CookiePath),
    ("cookiepath", SecretKind::CookiePath),
    ("cookie_file", SecretKind::CookiePath),
    ("cookie-file", SecretKind::CookiePath),
    ("cookiefile", SecretKind::CookiePath),
    ("cookie_payload", SecretKind::Cookie),
    ("cookie_data", SecretKind::Cookie),
    ("cookie_value", SecretKind::Cookie),
    ("bnet_cookie", SecretKind::Cookie),
    ("set-cookie", SecretKind::Cookie),
    ("cookie", SecretKind::Cookie),
    ("password", SecretKind::Secret),
    ("passwd", SecretKind::Secret),
    ("pass", SecretKind::Secret),
    ("pwd", SecretKind::Secret),
    ("auth_token", SecretKind::Secret),
    ("auth-token", SecretKind::Secret),
    ("authtoken", SecretKind::Secret),
    ("session_token", SecretKind::Secret),
    ("session-token", SecretKind::Secret),
    ("sessiontoken", SecretKind::Secret),
    ("game_token", SecretKind::Secret),
    ("game-token", SecretKind::Secret),
    ("gametoken", SecretKind::Secret),
    ("access_token", SecretKind::Secret),
    ("refresh_token", SecretKind::Secret),
    ("token", SecretKind::Secret),
    ("join_ticket", SecretKind::Secret),
    ("join-ticket", SecretKind::Secret),
    ("jointicket", SecretKind::Secret),
    ("ticket", SecretKind::Secret),
    ("machine_guid", SecretKind::Secret),
    ("machine-guid", SecretKind::Secret),
    ("machineguid", SecretKind::Secret),
    ("volume_serial", SecretKind::Secret),
    ("volume-serial", SecretKind::Secret),
    ("volumeserial", SecretKind::Secret),
    ("client_secret", SecretKind::Secret),
    ("secret_key", SecretKind::Secret),
    ("api_key", SecretKind::Secret),
    ("api-key", SecretKind::Secret),
    ("apikey", SecretKind::Secret),
    ("access_key", SecretKind::Secret),
    ("private_key", SecretKind::Secret),
    ("auth_key", SecretKind::Secret),
    ("session_key", SecretKind::Secret),
    ("session_id", SecretKind::Secret),
    ("sessionid", SecretKind::Secret),
    ("cd_key", SecretKind::Secret),
    ("cdkey", SecretKind::Secret),
    ("credentials", SecretKind::Secret),
    ("credential", SecretKind::Secret),
    ("secret", SecretKind::Secret),
];

fn is_flag_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    b.is_ascii_whitespace() || matches!(b, b'(' | b'[' | b'"' | b'\'' | b',' | b';')
}

fn consume_quoted_value(input: &str, start: usize) -> Option<(usize, &str, char)> {
    let bytes = input.as_bytes();
    let quote = *bytes.get(start)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut j = start + 1;
    while j < bytes.len() {
        let b = bytes[j];
        if b == b'\\' && j + 1 < bytes.len() {
            let escaped_len = input[j + 1..].chars().next().map_or(0, char::len_utf8);
            j += 1 + escaped_len;
            continue;
        }
        if b == b'\n' || b == b'\r' {
            return Some((j, &input[start + 1..j], quote as char));
        }
        if b == quote {
            return Some((j + 1, &input[start + 1..j], quote as char));
        }
        j += 1;
    }
    Some((bytes.len(), &input[start + 1..], quote as char))
}

fn is_unquoted_value_stop(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(b, b',' | b';' | b'&' | b')' | b']' | b'}' | b'"' | b'\'' | b'\r' | b'\n')
}

fn consume_cookie_path_unquoted(input: &str, start: usize) -> usize {
    let line_end = input[start..]
        .find(['\r', '\n', '"', '\'', ';', ','])
        .map_or(input.len(), |off| start + off);
    let line = &input[start..line_end];
    let lower = line.to_ascii_lowercase();
    for marker in ["cookie.bin", "cookie.dat", "cookie.txt", ".cookie"] {
        if let Some(pos) = lower.find(marker) {
            let end = start + pos + marker.len();
            if end == line_end || is_unquoted_value_stop(input.as_bytes()[end]) {
                return end;
            }
        }
    }
    let bytes = input.as_bytes();
    let mut j = start;
    while j < line_end && !is_unquoted_value_stop(bytes[j]) {
        j += 1;
    }
    j
}

fn consume_cookie_unquoted(input: &str, start: usize, header_style: bool) -> usize {
    let bytes = input.as_bytes();
    let mut j = start;
    while j < bytes.len() && !is_unquoted_value_stop(bytes[j]) {
        j += 1;
    }
    while bytes.get(j) == Some(&b';') {
        let mut next = j + 1;
        while next < bytes.len() && matches!(bytes[next], b' ' | b'\t') {
            next += 1;
        }
        if next >= bytes.len() || is_unquoted_value_stop(bytes[next]) {
            break;
        }
        let mut tok_end = next;
        while tok_end < bytes.len() && !is_unquoted_value_stop(bytes[tok_end]) {
            tok_end += 1;
        }
        let seg = &input[next..tok_end];
        if header_style || seg.contains('=') || bytes.get(tok_end) == Some(&b';') {
            j = tok_end;
        } else {
            break;
        }
    }
    j
}

fn consume_secret_value(input: &str, start: usize, kind: SecretKind) -> (usize, String) {
    consume_secret_value_with_style(input, start, kind, false)
}

fn consume_secret_value_with_style(
    input: &str,
    start: usize,
    kind: SecretKind,
    header_style: bool,
) -> (usize, String) {
    let bytes = input.as_bytes();
    if start >= bytes.len() {
        return (start, String::new());
    }
    if let Some((end, inner, q)) = consume_quoted_value(input, start) {
        let replaced = kind.format_value(inner);
        return (end, format!("{q}{replaced}{q}"));
    }
    if bytes[start] == b'{' {
        if let Some(rel) = input[start..].find(['}', '\r', '\n']) {
            if bytes[start + rel] == b'}' {
                return (start + rel + 1, kind.format_value(&input[start..start + rel + 1]));
            }
        }
    }
    if bytes[start] == b'[' {
        let mut depth = 0usize;
        let mut j = start;
        while j < bytes.len() {
            match bytes[j] {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return (j + 1, kind.format_value(&input[start..j + 1]));
                    }
                }
                b'\r' | b'\n' => break,
                _ => {}
            }
            j += 1;
        }
    }
    let end = match kind {
        SecretKind::CookiePath => consume_cookie_path_unquoted(input, start),
        SecretKind::Cookie => consume_cookie_unquoted(input, start, header_style),
        SecretKind::Secret => {
            let mut j = start;
            while j < bytes.len() && !is_unquoted_value_stop(bytes[j]) {
                j += 1;
            }
            j
        }
    };
    (end, kind.format_value(&input[start..end]))
}

fn redact_cli_flags(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-'
            && bytes.get(i + 1) == Some(&b'-')
            && is_flag_boundary_before(bytes, i)
        {
            let name_start = i + 2;
            let mut name_end = name_start;
            while name_end < bytes.len()
                && (bytes[name_end].is_ascii_alphanumeric()
                    || bytes[name_end] == b'-'
                    || bytes[name_end] == b'_')
            {
                name_end += 1;
            }
            let flag_name = &input[name_start..name_end];
            if let Some(kind) = classify_cli_flag(&flag_name.to_ascii_lowercase()) {
                if bytes.get(name_end) == Some(&b'=') {
                    let val_start = name_end + 1;
                    let (val_end, replacement) = consume_secret_value(input, val_start, kind);
                    if val_end > val_start {
                        out.push_str(&input[i..=name_end]);
                        out.push_str(&replacement);
                        i = val_end;
                        continue;
                    }
                } else if matches!(bytes.get(name_end), Some(b' ' | b'\t')) {
                    let mut val_start = name_end;
                    while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                        val_start += 1;
                    }
                    let starts_next_flag = bytes.get(val_start) == Some(&b'-')
                        && bytes.get(val_start + 1) == Some(&b'-');
                    if val_start < bytes.len()
                        && !starts_next_flag
                        && !matches!(bytes[val_start], b'\r' | b'\n')
                    {
                        let (val_end, replacement) = consume_secret_value(input, val_start, kind);
                        if val_end > val_start {
                            out.push_str(&input[i..val_start]);
                            out.push_str(&replacement);
                            i = val_end;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_key_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Nothing but the end of the line or of a list follows at `i`.
fn ends_value_list(bytes: &[u8], i: usize) -> bool {
    let rest = bytes[i..].iter().find(|b| !matches!(b, b' ' | b'\t'));
    rest.is_none_or(|b| matches!(b, b'\r' | b'\n' | b',' | b';' | b')' | b']' | b'}'))
}

fn is_labeled_space_key(key: &str) -> bool {
    matches!(
        key,
        "machine_guid"
            | "machine-guid"
            | "machineguid"
            | "volume_serial"
            | "volume-serial"
            | "volumeserial"
    )
}

fn redact_kv_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if is_key_boundary_before(bytes, i) && lower[i..].starts_with("bearer") {
            let after = i + 6;
            if matches!(bytes.get(after), Some(b' ' | b'\t')) {
                let mut val_start = after;
                while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                    val_start += 1;
                }
                let starts_quoted = matches!(bytes.get(val_start), Some(b'"' | b'\''));
                if val_start < bytes.len()
                    && (starts_quoted || !is_unquoted_value_stop(bytes[val_start]))
                {
                    let (val_end, replacement) =
                        consume_secret_value(input, val_start, SecretKind::Secret);
                    if val_end > val_start {
                        out.push_str(&input[i..val_start]);
                        out.push_str(&replacement);
                        i = val_end;
                        continue;
                    }
                }
            }
        }

        if is_key_boundary_before(bytes, i) {
            let mut matched = None;
            for &(key, kind) in KV_KEYS {
                if lower[i..].starts_with(key) {
                    let key_end = i + key.len();
                    if key_end < bytes.len()
                        && (bytes[key_end].is_ascii_alphanumeric()
                            || bytes[key_end] == b'_'
                            || bytes[key_end] == b'-')
                    {
                        continue;
                    }
                    matched = Some((key, key_end, kind));
                    break;
                }
            }
            if let Some((key, mut p, kind)) = matched {
                let quoted_key = i > 0
                    && matches!(bytes[i - 1], b'"' | b'\'')
                    && bytes.get(p) == Some(&bytes[i - 1]);
                if quoted_key {
                    p += 1;
                }
                let after_key = p;
                while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
                    p += 1;
                }
                let sep = bytes.get(p).copied();
                let valid_sep = match sep {
                    Some(b'=') => true,
                    Some(b':') => bytes.get(p + 1) != Some(&b':'),
                    _ => false,
                };
                if valid_sep {
                    p += 1;
                    while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
                        p += 1;
                    }
                    if p < bytes.len() && !matches!(bytes[p], b'\r' | b'\n') {
                        let (val_end, replacement) =
                            consume_secret_value_with_style(input, p, kind, sep == Some(b':'));
                        let quoted = matches!(bytes[p], b'"' | b'\'');
                        let plain_number = !quoted
                            && val_end - p <= 3
                            && bytes[p..val_end].iter().all(u8::is_ascii_digit);
                        // Renderer logs write "glass pass: 4 pipelines".
                        let prose = key == "pass"
                            && sep == Some(b':')
                            && !quoted_key
                            && !quoted
                            && !ends_value_list(bytes, val_end);
                        if val_end > p && !plain_number && !prose {
                            out.push_str(&input[i..p]);
                            out.push_str(&replacement);
                            i = val_end;
                            continue;
                        }
                    }
                } else if !quoted_key
                    && is_labeled_space_key(key)
                    && p > after_key
                    && p < bytes.len()
                    && !matches!(bytes[p], b'\r' | b'\n')
                {
                    let (val_end, replacement) = consume_secret_value(input, p, kind);
                    if val_end > p {
                        out.push_str(&input[i..p]);
                        out.push_str(&replacement);
                        i = val_end;
                        continue;
                    }
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn starts_with_path_root(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('/')
        || s.starts_with("~/")
        || s.starts_with("~\\")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

fn is_path_delim(c: char) -> bool {
    matches!(
        c,
        '\r' | '\n' | '"' | '\'' | ';' | ',' | '(' | '[' | '=' | '<' | '>'
    )
}

fn find_path_start_before_sep(input: &str, sep_idx: usize) -> Option<usize> {
    if input[..sep_idx].ends_with("<redacted-path>") {
        return Some(sep_idx - "<redacted-path>".len());
    }
    let bytes = input.as_bytes();
    let line_start = input[..sep_idx]
        .rfind(is_path_delim)
        .map_or(0, |pos| pos + 1);
    let mut start = sep_idx;
    while start > line_start && !bytes[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    // Bridge multi-word directory segments back to an earlier path-separated segment on the same line.
    while !starts_with_path_root(&input[start..sep_idx]) {
        let mut scan = start;
        let mut found_prev = None;
        while scan > line_start {
            let mut ws = scan;
            while ws > line_start && bytes[ws - 1].is_ascii_whitespace() {
                ws -= 1;
            }
            if ws == scan || ws == line_start {
                break;
            }
            let mut tok_start = ws;
            while tok_start > line_start && !bytes[tok_start - 1].is_ascii_whitespace() {
                tok_start -= 1;
            }
            let tok = &input[tok_start..ws];
            if tok.contains('/') || tok.contains('\\') {
                let lower = tok.to_ascii_lowercase();
                let is_prior_cookie = lower.ends_with("cookie.bin")
                    || lower.ends_with("cookie.dat")
                    || lower.ends_with("cookie.txt")
                    || lower.ends_with(".cookie");
                if !is_prior_cookie {
                    found_prev = Some(tok_start);
                }
                break;
            }
            scan = tok_start;
        }
        if let Some(prev_start) = found_prev {
            start = prev_start;
        } else {
            break;
        }
    }
    (start < sep_idx || matches!(bytes[sep_idx], b'/' | b'\\')).then_some(start)
}

fn redact_standalone_cookie_paths(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut ranges: Vec<(usize, usize, String)> = Vec::new();
    let markers = ["cookie.bin", "cookie.dat", "cookie.txt"];
    for marker in markers {
        let mut search = 0;
        while let Some(rel) = lower[search..].find(marker) {
            let name_start = search + rel;
            let name_end = name_start + marker.len();
            search = name_end;
            if name_start == 0 || !matches!(bytes[name_start - 1], b'/' | b'\\') {
                continue;
            }
            if name_end < bytes.len()
                && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
            {
                continue;
            }
            let sep_idx = name_start - 1;
            if let Some(path_start) = find_path_start_before_sep(input, sep_idx) {
                let basename = &input[name_start..name_end];
                ranges.push((path_start, name_end, format!("<redacted-path>/{basename}")));
            }
        }
    }
    let mut ext_search = 0;
    while let Some(rel) = lower[ext_search..].find(".cookie") {
        let ext_start = ext_search + rel;
        let ext_end = ext_start + ".cookie".len();
        ext_search = ext_end;
        if ext_end < bytes.len()
            && (bytes[ext_end].is_ascii_alphanumeric() || bytes[ext_end] == b'_')
        {
            continue;
        }
        let mut name_start = ext_start;
        while name_start > 0
            && !matches!(bytes[name_start - 1], b'/' | b'\\')
            && !is_unquoted_value_stop(bytes[name_start - 1])
        {
            name_start -= 1;
        }
        if name_start > 0 && matches!(bytes[name_start - 1], b'/' | b'\\') {
            if let Some(path_start) = find_path_start_before_sep(input, name_start - 1) {
                let basename = &input[name_start..ext_end];
                ranges.push((path_start, ext_end, format!("<redacted-path>/{basename}")));
            }
        }
    }
    if ranges.is_empty() {
        return input.to_owned();
    }
    ranges.sort_by_key(|(s, _, _)| *s);
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    for (s, e, rep) in ranges {
        if s < cursor {
            continue;
        }
        out.push_str(&input[cursor..s]);
        out.push_str(&rep);
        cursor = e;
    }
    out.push_str(&input[cursor..]);
    out
}

fn is_email_local_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn is_valid_email_domain(domain: &str) -> bool {
    let mut labels = domain.split('.');
    let mut count = 0usize;
    let mut last = "";
    for label in &mut labels {
        if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        count += 1;
        last = label;
    }
    count >= 2 && last.len() >= 2 && last.bytes().all(|b| b.is_ascii_alphabetic())
}

fn redact_emails(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut replacements: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut local_start = i;
            while local_start > 0 && is_email_local_byte(bytes[local_start - 1]) {
                local_start -= 1;
            }
            let mut domain_end = i + 1;
            while domain_end < bytes.len() && is_email_domain_byte(bytes[domain_end]) {
                domain_end += 1;
            }
            let local = &input[local_start..i];
            let domain = &input[i + 1..domain_end].trim_end_matches('.');
            let domain_actual_end = i + 1 + domain.len();
            if !local.is_empty()
                && !local.starts_with('.')
                && !local.ends_with('.')
                && is_valid_email_domain(domain)
            {
                replacements.push((local_start, domain_actual_end));
                i = domain_actual_end;
                continue;
            }
        }
        i += 1;
    }
    if replacements.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    for (s, e) in replacements {
        if s < cursor {
            continue;
        }
        out.push_str(&input[cursor..s]);
        out.push_str("<redacted-email>");
        cursor = e;
    }
    out.push_str(&input[cursor..]);
    out
}

fn parse_optional_port(input: &str, after_ip: usize) -> Option<(u16, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(after_ip) != Some(&b':') {
        return None;
    }
    let port_start = after_ip + 1;
    let mut port_end = port_start;
    while port_end < bytes.len() && bytes[port_end].is_ascii_digit() && port_end - port_start <= 5 {
        port_end += 1;
    }
    if port_end == port_start {
        return None;
    }
    if let Some(&next) = bytes.get(port_end) {
        if next.is_ascii_alphanumeric() || next == b'_' || next == b':' || next == b'.' {
            return None;
        }
    }
    let port: u16 = input[port_start..port_end].parse().ok()?;
    Some((port, port_end))
}

fn is_ipv4_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    !(b.is_ascii_alphanumeric() || b == b'.')
}

fn is_ipv6_boundary_before(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let b = bytes[i - 1];
    if b == b':' {
        if i < 2 {
            return false;
        }
        let prev = bytes[i - 2];
        if prev == b':' || prev == b'.' {
            return false;
        }
        if !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-') {
            return true;
        }
        let mut start = i - 1;
        while start > 0
            && (bytes[start - 1].is_ascii_alphanumeric()
                || bytes[start - 1] == b'_'
                || bytes[start - 1] == b'-')
        {
            start -= 1;
        }
        return bytes[start..i - 1].iter().any(|&c| !c.is_ascii_hexdigit());
    }
    !(b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

fn split_ipv6_and_port(cand: &str) -> Option<(Ipv6Addr, u16)> {
    let (host, port_str) = cand.rsplit_once(':')?;
    if port_str.is_empty()
        || port_str.len() > 5
        || !port_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    if host == "::" || host.bytes().filter(|&b| b == b':').count() < 2 {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    let v6: Ipv6Addr = host.parse().ok()?;
    Some((v6, port))
}

fn redact_ips(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            let max_end = (i + 80).min(bytes.len());
            if let Some(rel) = bytes[i + 1..max_end].iter().position(|&b| b == b']') {
                let close = i + 1 + rel;
                let inner = &input[i + 1..close];
                let ip_part = match inner.split_once('%') {
                    Some((addr, zone))
                        if !zone.is_empty() && !zone.bytes().any(|b| b.is_ascii_whitespace()) =>
                    {
                        addr
                    }
                    Some(_) => "",
                    None => inner,
                };
                if ip_part.contains(':') {
                    if let Ok(v6) = ip_part.parse::<Ipv6Addr>() {
                        if let Some((port, end)) = parse_optional_port(input, close + 1) {
                            out.push_str(&redact_socket_addr(SocketAddr::new(
                                IpAddr::V6(v6),
                                port,
                            )));
                            i = end;
                            continue;
                        }
                        out.push_str(&redact_ip(IpAddr::V6(v6)));
                        i = close + 1;
                        continue;
                    }
                }
            }
        }

        if is_ipv4_boundary_before(bytes, i) && bytes[i].is_ascii_digit() {
            let mut end = i;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            let next_ok = bytes
                .get(end)
                .is_none_or(|&b| !(b.is_ascii_alphabetic() || b == b'_' || b == b'.'));
            if next_ok {
                let cand = &input[i..end];
                if cand.bytes().filter(|&b| b == b'.').count() == 3 {
                    if let Ok(v4) = cand.parse::<Ipv4Addr>() {
                        if let Some((port, port_end)) = parse_optional_port(input, end) {
                            out.push_str(&redact_socket_addr(SocketAddr::new(
                                IpAddr::V4(v4),
                                port,
                            )));
                            i = port_end;
                            continue;
                        }
                        out.push_str(&redact_ip(IpAddr::V4(v4)));
                        i = end;
                        continue;
                    }
                }
            }
        }

        if is_ipv6_boundary_before(bytes, i) && (bytes[i].is_ascii_hexdigit() || bytes[i] == b':') {
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_hexdigit() || matches!(bytes[end], b':' | b'.'))
            {
                end += 1;
            }
            let next_ok = bytes
                .get(end)
                .is_none_or(|&b| !(b.is_ascii_alphanumeric() || b == b'_'));
            if next_ok {
                let mut trim_end = end;
                while trim_end > i && bytes[trim_end - 1] == b'.' {
                    trim_end -= 1;
                }
                if trim_end > i + 1
                    && bytes[trim_end - 1] == b':'
                    && bytes[trim_end - 2] != b':'
                {
                    trim_end -= 1;
                }
                let cand = &input[i..trim_end];
                if cand != "::" && cand.bytes().filter(|&b| b == b':').count() >= 2 {
                    if let Ok(v6) = cand.parse::<Ipv6Addr>() {
                        let mut consume_end = trim_end;
                        if bytes.get(trim_end) == Some(&b'%') {
                            let mut z = trim_end + 1;
                            while z < bytes.len()
                                && (bytes[z].is_ascii_alphanumeric()
                                    || matches!(bytes[z], b'_' | b'-' | b'.'))
                            {
                                z += 1;
                            }
                            if z > trim_end + 1 {
                                consume_end = z;
                            }
                        }
                        out.push_str(&redact_ip(IpAddr::V6(v6)));
                        i = consume_end;
                        continue;
                    }
                    if let Some((v6, port)) = split_ipv6_and_port(cand) {
                        out.push_str(&redact_socket_addr(SocketAddr::new(
                            IpAddr::V6(v6),
                            port,
                        )));
                        i = trim_end;
                        continue;
                    }
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redact_text(input: &str) -> String {
        private::Cleaner::new(&private::Private::default()).clean(input)
    }

    #[test]
    fn redacts_passwords_tokens_tickets_and_device_ids() {
        let s = r#"login password=hunter2 pass=abc123 "password":"top secret" auth_token=tok_999 join_ticket=deadbeef01234567 MachineGuid={11111111-2222-3333-4444-555555555555} VolumeSerial=A1B2C3D4 Authorization: Bearer eyJhbGciOi"#;
        let out = redact_text(s);
        for secret in [
            "hunter2",
            "abc123",
            "top secret",
            "tok_999",
            "deadbeef01234567",
            "11111111-2222",
            "A1B2C3D4",
            "eyJhbGciOi",
        ] {
            assert!(!out.contains(secret), "leaked {secret:?} in {out}");
        }
        assert!(out.contains("password=<redacted>"), "{out}");
        assert!(out.contains("\"password\":\"<redacted>\""), "{out}");
        assert!(out.contains("Bearer <redacted>"), "{out}");
    }

    #[test]
    fn redacts_cli_secret_flags_both_forms() {
        let mac_home = ["", "Users", "alice"].join("/");
        let s = format!(
            "cmd --password s3cr3t --token=tok123 --auth-token mytok --secret=xyz --join-ticket abcd1234 --cookie=RAWCOOKIE --cookie-path {mac_home}/ClientSdk/cookie.bin --quic-only"
        );
        let out = redact_text(&s);
        for leaked in ["s3cr3t", "tok123", "mytok", "xyz", "abcd1234", "RAWCOOKIE", "alice"] {
            assert!(!out.contains(leaked), "leaked {leaked:?} in {out}");
        }
        assert!(out.contains("--password <redacted>"), "{out}");
        assert!(out.contains("--token=<redacted>"), "{out}");
        assert!(out.contains("--cookie=<redacted-cookie>"), "{out}");
        assert!(out.contains("--cookie-path <redacted-path>/cookie.bin"), "{out}");
        assert!(out.contains("--quic-only"), "{out}");
    }

    #[test]
    fn redacts_cookie_payloads_and_paths_keeping_basename() {
        let win_home = ["C:", "Users", "Bob"].join("\\");
        let lin_home = ["", "home", "bob"].join("/");
        let mac_home = ["", "Users", "tester"].join("/");
        let s = format!(
            "cookie=AAAA== failed to read {win_home}\\AppData\\Local\\Blizzard Entertainment\\ClientSdk\\cookie.bin and {lin_home}/.local/ClientSdk/cookie.bin and {mac_home}/Library/Application Support/Battle.net/ClientSdk/cookie.bin"
        );
        let out = redact_text(&s);
        assert!(!out.contains("AAAA=="), "{out}");
        assert!(!out.contains("Bob"), "{out}");
        assert!(!out.contains("bob"), "{out}");
        assert!(!out.contains("tester"), "{out}");
        assert!(out.contains("cookie=<redacted-cookie>"), "{out}");
        assert_eq!(out.matches("<redacted-path>/cookie.bin").count(), 3, "{out}");
    }

    #[test]
    fn redacts_emails() {
        let addr = ["alice.smith+test", "example.co.uk"].join("@");
        let out = redact_text(&format!("account {addr} logged in"));
        assert_eq!(out, "account <redacted-email> logged in");
    }

    #[test]
    fn redacts_ips_and_preserves_loopback_hostnames_and_versions() {
        let s = "v=1.0.7 dt=16.67ms gw=realm.example.com:6112 region=us-east local=127.0.0.1:6112 local6=[::1]:6112 bare6=::1 peer4=203.0.113.42:4000 bare4=203.0.113.42 peer6=[2001:db8::9]:4000 barev6=2001:db8::9";
        let out = redact_text(s);
        assert!(out.contains("v=1.0.7"), "{out}");
        assert!(out.contains("dt=16.67ms"), "{out}");
        assert!(out.contains("gw=realm.example.com:6112"), "{out}");
        assert!(out.contains("region=us-east"), "{out}");
        assert!(out.contains("local=loopback:6112"), "{out}");
        assert!(out.contains("local6=loopback:6112"), "{out}");
        assert!(out.contains("bare6=loopback"), "{out}");
        assert!(!out.contains("203.0.113.42"), "{out}");
        assert!(!out.contains("2001:db8::9"), "{out}");

        let expected_v4 = redact_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42)));
        let expected_v6 = redact_ip(IpAddr::V6("2001:db8::9".parse().unwrap()));
        assert!(expected_v4.starts_with("v4:peer#") && expected_v4.len() == 12);
        assert!(expected_v6.starts_with("v6:peer#") && expected_v6.len() == 12);
        assert!(out.contains(&format!("peer4={expected_v4}:4000")), "{out}");
        assert!(out.contains(&format!("bare4={expected_v4}")), "{out}");
        assert!(out.contains(&format!("peer6={expected_v6}:4000")), "{out}");
        assert!(out.contains(&format!("barev6={expected_v6}")), "{out}");
    }

    #[test]
    fn redact_text_is_idempotent() {
        let addr = ["a", "b.org"].join("@");
        let lin_home = ["", "home", "user"].join("/");
        let sample = format!(
            "user={addr} password=secret cookie=payload cookie_path={lin_home}/cookie.bin peer=198.51.100.7:6112 peer6=[2001:db8::1]:6112 local=127.0.0.1:80"
        );
        let once = redact_text(&sample);
        let twice = redact_text(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn redact_ips_handles_multibyte_utf8_straddling_bracket_window() {
        for pad in [48usize, 78] {
            let euro_straddle = format!("[{}€€€tail", "a".repeat(pad));
            let dash_straddle = format!("[{}——tail", "b".repeat(pad));
            let cjk_straddle = format!("[{}日本語テストtail", "c".repeat(pad));
            assert_eq!(redact_text(&euro_straddle), euro_straddle);
            assert_eq!(redact_text(&dash_straddle), dash_straddle);
            assert_eq!(redact_text(&cjk_straddle), cjk_straddle);
        }
    }

    #[test]
    fn redacts_home_dirs_in_backtraces_pdb_paths_and_active_env_without_breaking_cookies() {
        let h_alice = ["", "home", "alice"].join("/");
        let w_bob = ["C:", "Users", "Bob"].join("\\");
        let m_tester = ["", "Users", "tester"].join("/");
        let w_player = ["c:", "users", "player"].join("/");
        let h_bob = ["", "home", "bob"].join("/");
        let sample = format!(
            "at {h_alice}/repo/src/main.rs:42 [{w_bob}\\proj\\src\\lib.rs:99] dir={m_tester}/Library/App {w_player}/Saved/file.log cookie={h_bob}/.local/ClientSdk/cookie.bin"
        );
        let out = redact_text(&sample);
        assert!(out.contains("at ~/repo/src/main.rs:42"), "{out}");
        assert!(out.contains(r"[~\proj\src\lib.rs:99]"), "{out}");
        assert!(out.contains("dir=~/Library/App"), "{out}");
        assert!(out.contains("~/Saved/file.log"), "{out}");
        assert!(!out.contains("alice"), "{out}");
        assert!(!out.contains("Bob"), "{out}");
        assert!(!out.contains("tester"), "{out}");
        assert!(!out.contains("player"), "{out}");

        let w_alice = ["C:", "Users", "Alice"].join("\\");
        let with_cookie = format!("read {w_alice}\\AppData\\cookie.bin and [{w_alice}\\src\\main.rs:10]");
        let out2 = redact_text(&with_cookie);
        assert!(out2.contains("<redacted-path>/cookie.bin"), "{out2}");
        assert!(out2.contains(r"[~\src\main.rs:10]"), "{out2}");

        let custom_homes = vec![r"D:\Profiles\Example".to_owned(), "/srv/work/sample".to_owned()];
        let out3 = redact_home_dirs(
            r"opened d:/profiles/example/cfg.toml and /srv/work/sample/data.bin",
            &custom_homes,
        );
        assert_eq!(out3, "opened ~/cfg.toml and ~/data.bin");
    }

    #[test]
    fn redacts_ipv6_colon_prefixed_unbracketed_port_and_zone_ids() {
        let s = "peer:2001:db8::9 ip:2001:db8::1 full=2001:db8:1:2:3:4:5:6:6112 zone=[fe80::1%eth0]:6112 numzone=[fe80::1%12] rawzone=fe80::1%en0";
        let out = redact_text(s);
        for leaked in ["2001:db8::9", "2001:db8::1", "2001:db8:1:2:3:4:5:6", "fe80::1", "eth0", "%12", "en0"] {
            assert!(!out.contains(leaked), "leaked {leaked:?} in {out}");
        }
        let r9 = redact_ip(IpAddr::V6("2001:db8::9".parse().unwrap()));
        let r1 = redact_ip(IpAddr::V6("2001:db8::1".parse().unwrap()));
        let rfull = redact_ip(IpAddr::V6("2001:db8:1:2:3:4:5:6".parse().unwrap()));
        let rfe = redact_ip(IpAddr::V6("fe80::1".parse().unwrap()));
        assert!(out.contains(&format!("peer:{r9}")), "{out}");
        assert!(out.contains(&format!("ip:{r1}")), "{out}");
        assert!(out.contains(&format!("full={rfull}:6112")), "{out}");
        assert!(out.contains(&format!("zone={rfe}:6112")), "{out}");
        assert!(out.contains(&format!("numzone={rfe}")), "{out}");
        assert!(out.contains(&format!("rawzone={rfe}")), "{out}");

        // Non-IPv6 9-group hex runs and Rust paths must not produce partial substring matches.
        let non_ip = "foo::dead::beef hex=ab:cd:ef:12:34:56:78:9a:bc";
        assert_eq!(redact_text(non_ip), non_ip);
    }

    #[test]
    fn redacts_quoted_bearer_single_quoted_kv_debug_arrays_multi_cookies_and_multispace_cookie_paths() {
        let w_alice = ["C:", "Users", "Alice"].join("\\");
        let s = format!(
            concat!(
                r#"Authorization: Bearer "eyJabc.def" Bearer 'eyJghi.jkl' "#,
                r#"'password': 'p1' password='p2' "#,
                r#"join_ticket=[1, 2, 3, 4] "#,
                r#"Cookie: a=1; b=2; c=3 "#,
                r#"cookie=x=9; y=8 next=ok "#,
                r#"failed {}\My Saved Games\ClientSdk\cookie.bin"#,
            ),
            w_alice
        );
        let out = redact_text(&s);
        for leaked in [
            "eyJabc.def",
            "eyJghi.jkl",
            "p1",
            "p2",
            "1, 2, 3, 4",
            "a=1",
            "b=2",
            "c=3",
            "x=9",
            "y=8",
            "Alice",
            "My Saved Games",
        ] {
            assert!(!out.contains(leaked), "leaked {leaked:?} in {out}");
        }
        assert!(out.contains(r#"Bearer "<redacted>""#), "{out}");
        assert!(out.contains("Bearer '<redacted>'"), "{out}");
        assert!(out.contains("'password': '<redacted>'"), "{out}");
        assert!(out.contains("password='<redacted>'"), "{out}");
        assert!(out.contains("join_ticket=<redacted>"), "{out}");
        assert!(out.contains("Cookie: <redacted-cookie>"), "{out}");
        assert!(out.contains("cookie=<redacted-cookie> next=ok"), "{out}");
        assert!(out.contains("failed <redacted-path>/cookie.bin"), "{out}");
        assert_eq!(redact_text(&out), out);
    }

    #[test]
    fn redacts_labeled_device_tokens_colon_prefixed_ips_and_dot_cookie_paths() {
        let h_alice = ["", "home", "alice"].join("/");
        let s = format!(
            "MachineGuid {{aaaa-bbbb}} VolumeSerial 0xDEADBEEF peer:203.0.113.9:6112 file={h_alice}/.bnet/session.cookie"
        );
        let out = redact_text(&s);
        assert!(!out.contains("aaaa-bbbb"), "{out}");
        assert!(!out.contains("DEADBEEF"), "{out}");
        assert!(!out.contains("203.0.113.9"), "{out}");
        assert!(!out.contains("alice"), "{out}");
        assert!(out.contains("MachineGuid <redacted>"), "{out}");
        assert!(out.contains("VolumeSerial <redacted>"), "{out}");
        assert!(out.contains("peer:v4:peer#"), "{out}");
        assert!(out.contains("file=<redacted-path>/session.cookie"), "{out}");
    }

    #[test]
    fn redact_socket_addr_formats_loopback_and_peers() {
        let lo4: SocketAddr = "127.0.0.1:6112".parse().unwrap();
        let lo6: SocketAddr = "[::1]:6112".parse().unwrap();
        assert_eq!(redact_socket_addr(lo4), "loopback:6112");
        assert_eq!(redact_socket_addr(lo6), "loopback:6112");
        let p4: SocketAddr = "198.51.100.2:4000".parse().unwrap();
        let r4 = redact_socket_addr(p4);
        assert!(r4.starts_with("v4:peer#") && r4.ends_with(":4000"), "{r4}");
    }
}
