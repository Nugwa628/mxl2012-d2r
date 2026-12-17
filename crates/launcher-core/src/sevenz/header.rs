use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::crc::crc32;
use crate::error::{Error, Result};

pub(super) const MAX_EXPANDED: u64 = 2 * 1024 * 1024 * 1024;
pub(super) const MAX_DICT: u64 = 64 * 1024 * 1024;
const MAX_HEADER: u64 = 64 * 1024 * 1024;
const START_HEADER_LEN: u64 = 32;
const SIGNATURE: [u8; 6] = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];

const K_END: u64 = 0x00;
const K_HEADER: u64 = 0x01;
const K_ARCHIVE_PROPERTIES: u64 = 0x02;
const K_ADDITIONAL_STREAMS: u64 = 0x03;
const K_MAIN_STREAMS: u64 = 0x04;
const K_FILES_INFO: u64 = 0x05;
const K_PACK_INFO: u64 = 0x06;
const K_UNPACK_INFO: u64 = 0x07;
const K_SUBSTREAMS_INFO: u64 = 0x08;
const K_SIZE: u64 = 0x09;
const K_CRC: u64 = 0x0A;
const K_FOLDER: u64 = 0x0B;
const K_CODERS_UNPACK_SIZE: u64 = 0x0C;
const K_NUM_UNPACK_STREAM: u64 = 0x0D;
const K_EMPTY_STREAM: u64 = 0x0E;
const K_EMPTY_FILE: u64 = 0x0F;
const K_ANTI: u64 = 0x10;
const K_NAMES: u64 = 0x11;
const K_ENCODED_HEADER: u64 = 0x17;
const SKIPPED_FILE_PROPERTIES: [u64; 6] = [0x12, 0x13, 0x14, 0x15, 0x18, 0x19];

pub(super) fn bad(msg: impl std::fmt::Display) -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("7z: {msg}"),
    ))
}

fn unsupported(msg: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("7z: {msg}"))
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Method {
    Copy,
    Lzma { props: u8, dict: u32 },
    Lzma2 { dict: u32 },
}

#[derive(Debug)]
pub(super) struct Sub {
    pub size: u64,
    pub crc: Option<u32>,
    pub entry: usize,
}

#[derive(Debug)]
pub(super) struct Folder {
    pub method: Method,
    pub unpack_size: u64,
    pub crc: Option<u32>,
    pub pack_offset: u64,
    pub pack_size: u64,
    pub subs: Vec<Sub>,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Dir,
    EmptyFile,
    Stream { folder: usize, sub: usize },
}

#[derive(Debug)]
pub(super) struct Entry {
    pub path: String,
    pub kind: Kind,
}

#[derive(Debug)]
pub(super) struct Archive {
    pub folders: Vec<Folder>,
    pub entries: Vec<Entry>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn u8(&mut self) -> Result<u8> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| bad("header truncated"))?;
        self.pos += 1;
        Ok(b)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(bad("header truncated"));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn number(&mut self) -> Result<u64> {
        let first = self.u8()?;
        let mut mask = 0x80u8;
        let mut value = 0u64;
        for i in 0..8 {
            if first & mask == 0 {
                let high = u64::from(first & (mask - 1));
                return Ok(value | (high << (8 * i)));
            }
            value |= u64::from(self.u8()?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    /// A count bounded by the header size, so hostile numbers cannot force huge allocations.
    fn count(&mut self) -> Result<usize> {
        let n = self.number()?;
        if n > self.data.len() as u64 {
            return Err(bad("implausible item count"));
        }
        Ok(n as usize)
    }

    fn bits(&mut self, n: usize) -> Result<Vec<bool>> {
        let bytes = self.take(n.div_ceil(8))?;
        Ok((0..n)
            .map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0)
            .collect())
    }

    fn digests(&mut self, n: usize) -> Result<Vec<Option<u32>>> {
        let defined = if self.u8()? != 0 {
            vec![true; n]
        } else {
            self.bits(n)?
        };
        defined
            .into_iter()
            .map(|d| if d { self.u32().map(Some) } else { Ok(None) })
            .collect()
    }
}

pub(super) fn read_archive(path: &Path) -> Result<Archive> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut start = [0u8; START_HEADER_LEN as usize];
    file.read_exact(&mut start)
        .map_err(|_| bad("file shorter than the start header"))?;
    if start[..6] != SIGNATURE {
        return Err(bad("not a 7z archive (bad signature)"));
    }
    if start[6] != 0 {
        return Err(unsupported(format!(
            "format version {}.{}",
            start[6], start[7]
        )));
    }
    let stored = u32::from_le_bytes([start[8], start[9], start[10], start[11]]);
    let actual_start = crc32(&start[12..32]);
    if actual_start != stored {
        return Err(Error::HashMismatch {
            path: "7z start header".into(),
            expected: format!("crc32:{stored:08x}"),
            actual: format!("crc32:{actual_start:08x}"),
        });
    }
    let offset = u64::from_le_bytes(start[12..20].try_into().expect("8 bytes"));
    let size = u64::from_le_bytes(start[20..28].try_into().expect("8 bytes"));
    let header_crc = u32::from_le_bytes(start[28..32].try_into().expect("4 bytes"));
    let header_at = START_HEADER_LEN
        .checked_add(offset)
        .ok_or_else(|| bad("header offset overflows"))?;
    if size == 0 {
        return Ok(Archive {
            folders: Vec::new(),
            entries: Vec::new(),
        });
    }
    if size > MAX_HEADER || header_at.checked_add(size).is_none_or(|end| end > file_len) {
        return Err(bad("header lies outside the file"));
    }
    file.seek(SeekFrom::Start(header_at))?;
    let mut header = vec![0u8; size as usize];
    file.read_exact(&mut header)?;
    let actual = crc32(&header);
    if actual != header_crc {
        return Err(Error::HashMismatch {
            path: "7z header".into(),
            expected: format!("crc32:{header_crc:08x}"),
            actual: format!("crc32:{actual:08x}"),
        });
    }
    let archive = parse_header(&header, header_at)?;
    check_tree(&archive.entries)?;
    Ok(archive)
}

fn parse_header(data: &[u8], pack_limit: u64) -> Result<Archive> {
    let mut r = Reader::new(data);
    match r.number()? {
        K_HEADER => {}
        K_ENCODED_HEADER => return Err(unsupported("encoded (compressed) header")),
        other => return Err(bad(format!("unexpected header type {other:#x}"))),
    }
    let mut id = r.number()?;
    if id == K_ARCHIVE_PROPERTIES || id == K_ADDITIONAL_STREAMS {
        return Err(unsupported("archive properties or additional streams"));
    }
    let mut folders = Vec::new();
    if id == K_MAIN_STREAMS {
        folders = parse_streams_info(&mut r, pack_limit)?;
        id = r.number()?;
    }
    let mut entries = Vec::new();
    if id == K_FILES_INFO {
        entries = parse_files_info(&mut r, &mut folders)?;
        id = r.number()?;
    }
    if id != K_END {
        return Err(bad(format!("unexpected header property {id:#x}")));
    }
    if entries.is_empty() && folders.iter().any(|f| !f.subs.is_empty()) {
        return Err(bad("streams without file entries"));
    }
    Ok(Archive { folders, entries })
}

fn parse_streams_info(r: &mut Reader, pack_limit: u64) -> Result<Vec<Folder>> {
    let mut folders: Vec<Folder> = Vec::new();
    let mut have_unpack = false;
    let mut have_substreams = false;
    let mut pack_sizes: Vec<u64> = Vec::new();
    let mut pack_pos = 0u64;
    loop {
        match r.number()? {
            K_END => break,
            K_PACK_INFO => {
                pack_pos = r.number()?;
                let n = r.count()?;
                loop {
                    match r.number()? {
                        K_END => break,
                        K_SIZE => pack_sizes = (0..n).map(|_| r.number()).collect::<Result<_>>()?,
                        K_CRC => {
                            r.digests(n)?;
                        }
                        other => {
                            return Err(bad(format!("unexpected pack info property {other:#x}")))
                        }
                    }
                }
                if pack_sizes.len() != n {
                    return Err(bad("pack sizes missing"));
                }
            }
            K_UNPACK_INFO => {
                folders = parse_unpack_info(r)?;
                have_unpack = true;
            }
            K_SUBSTREAMS_INFO => {
                if !have_unpack {
                    return Err(bad("substreams before folders"));
                }
                parse_substreams(r, &mut folders)?;
                have_substreams = true;
            }
            other => return Err(bad(format!("unexpected streams property {other:#x}"))),
        }
    }
    if have_unpack && !have_substreams {
        for f in &mut folders {
            f.subs.push(Sub {
                size: f.unpack_size,
                crc: f.crc,
                entry: usize::MAX,
            });
        }
    }
    if pack_sizes.len() != folders.len() {
        return Err(unsupported("pack stream count differs from folder count"));
    }
    let mut at = START_HEADER_LEN
        .checked_add(pack_pos)
        .ok_or_else(|| bad("pack position overflows"))?;
    for (f, size) in folders.iter_mut().zip(pack_sizes) {
        f.pack_offset = at;
        f.pack_size = size;
        at = at
            .checked_add(size)
            .ok_or_else(|| bad("pack size overflows"))?;
        if at > pack_limit {
            return Err(bad("pack stream lies outside the archive body"));
        }
        if matches!(f.method, Method::Copy) && f.pack_size != f.unpack_size {
            return Err(bad("copy folder with differing sizes"));
        }
    }
    Ok(folders)
}

fn parse_unpack_info(r: &mut Reader) -> Result<Vec<Folder>> {
    if r.number()? != K_FOLDER {
        return Err(bad("folder list missing"));
    }
    let n = r.count()?;
    if r.u8()? != 0 {
        return Err(unsupported("external folder data"));
    }
    let mut methods = Vec::with_capacity(n);
    for _ in 0..n {
        methods.push(parse_folder_method(r)?);
    }
    if r.number()? != K_CODERS_UNPACK_SIZE {
        return Err(bad("coder unpack sizes missing"));
    }
    let mut folders = Vec::with_capacity(n);
    let mut total = 0u64;
    for method in methods {
        let unpack_size = r.number()?;
        total = total
            .checked_add(unpack_size)
            .filter(|t| *t <= MAX_EXPANDED)
            .ok_or_else(|| unsupported("expanded size exceeds the 2 GiB limit"))?;
        folders.push(Folder {
            method,
            unpack_size,
            crc: None,
            pack_offset: 0,
            pack_size: 0,
            subs: Vec::new(),
        });
    }
    loop {
        match r.number()? {
            K_END => break,
            K_CRC => {
                for (f, crc) in folders.iter_mut().zip(r.digests(n)?) {
                    f.crc = crc;
                }
            }
            other => return Err(bad(format!("unexpected unpack info property {other:#x}"))),
        }
    }
    Ok(folders)
}

fn parse_folder_method(r: &mut Reader) -> Result<Method> {
    match r.number()? {
        1 => {}
        0 => return Err(bad("folder without coders")),
        n => {
            return Err(unsupported(format!(
                "{n} coders in one folder (filters or chains)"
            )))
        }
    }
    let flags = r.u8()?;
    if flags & 0x80 != 0 {
        return Err(unsupported("alternative coder methods"));
    }
    let id = r.take(usize::from(flags & 0x0F))?;
    if flags & 0x10 != 0 && (r.number()? != 1 || r.number()? != 1) {
        return Err(unsupported("coder with several streams"));
    }
    let props = if flags & 0x20 != 0 {
        let n = r.count()?;
        r.take(n)?
    } else {
        &[]
    };
    match (id, props) {
        ([0x00], []) => Ok(Method::Copy),
        ([0x21], [b]) => lzma2_dict(*b).map(|dict| Method::Lzma2 { dict }),
        ([0x03, 0x01, 0x01], [p, d @ ..]) if d.len() == 4 => {
            let dict = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
            if u64::from(dict) > MAX_DICT {
                return Err(unsupported(format!(
                    "LZMA dictionary {dict} exceeds the 64 MiB limit"
                )));
            }
            Ok(Method::Lzma { props: *p, dict })
        }
        ([0x00], _) | ([0x21], _) | ([0x03, 0x01, 0x01], _) => {
            Err(bad("malformed coder properties"))
        }
        _ => Err(unsupported(format!("coder method {}", hex::encode(id)))),
    }
}

fn lzma2_dict(b: u8) -> Result<u32> {
    if b > 40 {
        return Err(bad("invalid LZMA2 dictionary size"));
    }
    let dict = if b == 40 {
        u64::from(u32::MAX)
    } else {
        (2 | u64::from(b & 1)) << (b / 2 + 11)
    };
    if dict > MAX_DICT {
        return Err(unsupported(format!(
            "LZMA2 dictionary {dict} exceeds the 64 MiB limit"
        )));
    }
    Ok(dict as u32)
}

fn parse_substreams(r: &mut Reader, folders: &mut [Folder]) -> Result<()> {
    let mut counts = vec![1usize; folders.len()];
    let mut id = r.number()?;
    if id == K_NUM_UNPACK_STREAM {
        let mut total = 0usize;
        for c in &mut counts {
            *c = r.count()?;
            total = total
                .checked_add(*c)
                .ok_or_else(|| bad("implausible stream count"))?;
        }
        if total > r.data.len() {
            return Err(bad("implausible stream count"));
        }
        id = r.number()?;
    }
    let have_sizes = id == K_SIZE;
    for (f, &n) in folders.iter_mut().zip(&counts) {
        if n == 0 {
            continue;
        }
        let mut sum = 0u64;
        for _ in 1..n {
            if !have_sizes {
                return Err(bad("substream sizes missing"));
            }
            let s = r.number()?;
            sum = sum
                .checked_add(s)
                .filter(|t| *t <= f.unpack_size)
                .ok_or_else(|| bad("substream sizes exceed the folder"))?;
            f.subs.push(Sub {
                size: s,
                crc: None,
                entry: usize::MAX,
            });
        }
        f.subs.push(Sub {
            size: f.unpack_size - sum,
            crc: None,
            entry: usize::MAX,
        });
    }
    if have_sizes {
        id = r.number()?;
    }
    let folder_crc_covers = |f: &Folder| f.subs.len() == 1 && f.crc.is_some();
    let mut unknown = 0usize;
    for f in folders.iter_mut() {
        if folder_crc_covers(f) {
            f.subs[0].crc = f.crc;
        } else {
            unknown += f.subs.len();
        }
    }
    loop {
        match id {
            K_END => break,
            K_CRC => {
                let mut digests = r.digests(unknown)?.into_iter();
                for f in folders.iter_mut().filter(|f| !folder_crc_covers(f)) {
                    for s in &mut f.subs {
                        s.crc = digests.next().flatten();
                    }
                }
            }
            other => return Err(bad(format!("unexpected substreams property {other:#x}"))),
        }
        id = r.number()?;
    }
    Ok(())
}

fn parse_files_info(r: &mut Reader, folders: &mut [Folder]) -> Result<Vec<Entry>> {
    let n = r.count()?;
    let mut names: Option<Vec<String>> = None;
    let mut empty_stream = vec![false; n];
    let mut empty_file: Vec<bool> = Vec::new();
    loop {
        let id = r.number()?;
        if id == K_END {
            break;
        }
        let size = usize::try_from(r.number()?).map_err(|_| bad("property size overflows"))?;
        let mut p = Reader::new(r.take(size)?);
        match id {
            K_EMPTY_STREAM => empty_stream = p.bits(n)?,
            K_EMPTY_FILE => empty_file = p.bits(empty_stream.iter().filter(|e| **e).count())?,
            K_ANTI => return Err(unsupported("anti items")),
            K_NAMES => names = Some(parse_names(&mut p, n)?),
            id if SKIPPED_FILE_PROPERTIES.contains(&id) => {}
            other => return Err(unsupported(format!("file property {other:#x}"))),
        }
    }
    let names = names.ok_or_else(|| bad("file names missing"))?;
    let mut entries = Vec::with_capacity(n);
    let (mut folder, mut sub, mut empty_idx) = (0usize, 0usize, 0usize);
    for (path, empty) in names.into_iter().zip(empty_stream) {
        validate_path(&path)?;
        let kind = if empty {
            let is_file = empty_file.get(empty_idx).copied().unwrap_or(false);
            empty_idx += 1;
            if is_file {
                Kind::EmptyFile
            } else {
                Kind::Dir
            }
        } else {
            while folder < folders.len() && sub >= folders[folder].subs.len() {
                folder += 1;
                sub = 0;
            }
            let f = folders
                .get_mut(folder)
                .ok_or_else(|| bad("more files than streams"))?;
            f.subs[sub].entry = entries.len();
            let kind = Kind::Stream { folder, sub };
            sub += 1;
            kind
        };
        entries.push(Entry { path, kind });
    }
    if folders
        .iter()
        .flat_map(|f| &f.subs)
        .any(|s| s.entry == usize::MAX)
    {
        return Err(bad("streams without file entries"));
    }
    Ok(entries)
}

fn parse_names(p: &mut Reader, n: usize) -> Result<Vec<String>> {
    if p.u8()? != 0 {
        return Err(unsupported("external file names"));
    }
    let rest = p.take(p.remaining())?;
    if rest.len() % 2 != 0 {
        return Err(bad("odd name data length"));
    }
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let mut names = Vec::with_capacity(n);
    let mut parts = units.split(|u| *u == 0);
    for _ in 0..n {
        let part = parts.next().ok_or_else(|| bad("fewer names than files"))?;
        names.push(String::from_utf16(part).map_err(|_| bad("file name is not valid UTF-16"))?);
    }
    // After the last NUL the split yields exactly one empty tail.
    match (parts.next(), parts.next()) {
        (Some([]), None) => Ok(names),
        _ => Err(bad("name data length mismatch")),
    }
}

/// Refuses anything that could escape the destination or confuse Windows.
pub(super) fn validate_path(path: &str) -> Result<()> {
    let unsafe_path = |why: &str| Error::UnsafePath(format!("{path:?}: {why}"));
    if path.is_empty() || path.len() > 4096 {
        return Err(unsafe_path("empty or too long"));
    }
    if path.starts_with('/') {
        return Err(unsafe_path("absolute"));
    }
    for c in path.chars() {
        if c == '\\' {
            return Err(unsafe_path("backslash"));
        }
        if c.is_control() {
            return Err(unsafe_path("control character"));
        }
        if matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') {
            return Err(unsafe_path("reserved character"));
        }
    }
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return Err(unsafe_path("empty, '.' or '..' component"));
        }
        if comp.ends_with('.') || comp.ends_with(' ') {
            return Err(unsafe_path("component ends with a dot or space"));
        }
        let stem = comp.split('.').next().unwrap_or("").to_ascii_uppercase();
        let numbered = stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9');
        if numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
            return Err(unsafe_path("DOS device name"));
        }
    }
    Ok(())
}

/// Rejects duplicate entries (case-insensitively) and files that are also directories.
fn check_tree(entries: &[Entry]) -> Result<()> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut dirs: HashSet<String> = HashSet::new();
    for e in entries {
        let lower = e.path.to_lowercase();
        if !seen.insert(lower.clone()) {
            return Err(Error::UnsafePath(format!(
                "{:?}: duplicate archive entry",
                e.path
            )));
        }
        for (at, _) in lower.match_indices('/') {
            dirs.insert(lower[..at].to_string());
        }
        if matches!(e.kind, Kind::Dir) {
            dirs.insert(lower);
        }
    }
    for e in entries.iter().filter(|e| !matches!(e.kind, Kind::Dir)) {
        if dirs.contains(&e.path.to_lowercase()) {
            return Err(Error::UnsafePath(format!(
                "{:?}: archive entry is both a file and a directory",
                e.path
            )));
        }
    }
    Ok(())
}
