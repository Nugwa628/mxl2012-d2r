//! Steam library parsing (`libraryfolders.vdf`, `appmanifest_*.acf`) and D2R lookup in a Steam root.

use std::path::{Path, PathBuf};

use crate::detect::find_child_ci;

/// A KeyValues (VDF/ACF) value: text, or an ordered list of children (keys may repeat).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// First child named `key` (case-insensitive) of an object.
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(children) => children.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Str(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut s = String::new();
                while let Some(n) = chars.next() {
                    match n {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(other) => s.push(other),
                            None => break,
                        },
                        n => s.push(n),
                    }
                }
                out.push(Token::Str(s));
            }
            c => {
                let mut s = String::from(c);
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || matches!(n, '{' | '}' | '"') {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                out.push(Token::Str(s));
            }
        }
    }
    out
}

/// Parses VDF text into its top-level pairs; malformed input yields what was read so far.
pub fn parse_vdf(text: &str) -> Vec<(String, Vdf)> {
    let tokens = tokenize(text);
    let mut pos = 0;
    parse_pairs(&tokens, &mut pos, 0)
}

const MAX_DEPTH: usize = 32;

fn parse_pairs(tokens: &[Token], pos: &mut usize, depth: usize) -> Vec<(String, Vdf)> {
    let mut pairs = Vec::new();
    while let Some(token) = tokens.get(*pos) {
        match token {
            Token::Close => {
                *pos += 1;
                break;
            }
            Token::Open => *pos += 1,
            Token::Str(key) => {
                *pos += 1;
                match tokens.get(*pos) {
                    Some(Token::Str(value)) => {
                        pairs.push((key.clone(), Vdf::Str(value.clone())));
                        *pos += 1;
                    }
                    Some(Token::Open) if depth < MAX_DEPTH => {
                        *pos += 1;
                        pairs.push((key.clone(), Vdf::Obj(parse_pairs(tokens, pos, depth + 1))));
                    }
                    _ => break,
                }
            }
        }
    }
    pairs
}

fn root_object<'a>(pairs: &'a [(String, Vdf)], name: &str) -> Option<&'a [(String, Vdf)]> {
    pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| match v {
        Vdf::Obj(children) => Some(children.as_slice()),
        Vdf::Str(_) => None,
    })
}

/// Library folder paths listed in `libraryfolders.vdf`: `"path"` of each numbered entry (newer Steam) or the
/// numbered value itself (older Steam); duplicates dropped, order kept.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    let pairs = parse_vdf(vdf);
    let mut out: Vec<PathBuf> = Vec::new();
    let Some(root) = root_object(&pairs, "libraryfolders") else { return out };
    for (key, value) in root {
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let path = match value {
            Vdf::Str(s) => Some(s.as_str()),
            obj => obj.get("path").and_then(Vdf::as_str),
        };
        if let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) {
            let path = PathBuf::from(path);
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// `(name, installdir)` of an `appmanifest_*.acf`.
pub fn parse_app_manifest(acf: &str) -> Option<(String, String)> {
    let pairs = parse_vdf(acf);
    let state = root_object(&pairs, "AppState")?;
    let field = |key: &str| {
        state
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .and_then(|(_, v)| v.as_str())
            .map(|s| s.trim().to_string())
    };
    Some((field("name")?, field("installdir")?))
}

/// True for the store name of the game, ignoring case and punctuation ("Diablo II: Resurrected", "Diablo 2 Resurrected").
pub fn is_d2r_name(name: &str) -> bool {
    let key: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    key == "diabloiiresurrected" || key == "diablo2resurrected"
}

fn is_single_segment(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\'])
}

/// The D2R folder inside a Steam library (`steamapps/common/<installdir>`), when its app manifest names the game.
pub fn find_d2r_in_library(library: &Path) -> Option<PathBuf> {
    let steamapps = find_child_ci(library, "steamapps")?;
    let mut manifests: Vec<PathBuf> = std::fs::read_dir(&steamapps)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            name.starts_with("appmanifest_") && name.ends_with(".acf")
        })
        .collect();
    manifests.sort();
    manifests.into_iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        let (name, installdir) = parse_app_manifest(&String::from_utf8_lossy(&bytes))?;
        (is_d2r_name(&name) && is_single_segment(&installdir)).then(|| steamapps.join("common").join(installdir))
    })
}

/// D2R folders of every library of one Steam root (the root itself plus those in `libraryfolders.vdf`); unvalidated.
pub fn find_d2r_in_steam_root(steam_root: &Path) -> Vec<PathBuf> {
    find_d2r_in_steam_root_filtered(steam_root, |_| true)
}

/// Like [`find_d2r_in_steam_root`], skipping `steam_root` or any library from `libraryfolders.vdf`
/// for which `allow_library` returns `false` before touching the filesystem.
pub fn find_d2r_in_steam_root_filtered(steam_root: &Path, mut allow_library: impl FnMut(&Path) -> bool) -> Vec<PathBuf> {
    if !allow_library(steam_root) {
        return Vec::new();
    }
    let mut libraries = vec![steam_root.to_path_buf()];
    let lists = [
        find_child_ci(steam_root, "steamapps").and_then(|d| find_child_ci(&d, "libraryfolders.vdf")),
        find_child_ci(steam_root, "config").and_then(|d| find_child_ci(&d, "libraryfolders.vdf")),
    ];
    for list in lists.into_iter().flatten() {
        let Ok(bytes) = std::fs::read(list) else { continue };
        for library in parse_library_folders(&String::from_utf8_lossy(&bytes)) {
            if allow_library(&library) && !libraries.contains(&library) {
                libraries.push(library);
            }
        }
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for library in libraries {
        if let Some(dir) = find_d2r_in_library(&library) {
            if !found.contains(&dir) {
                found.push(dir);
            }
        }
    }
    found
}
