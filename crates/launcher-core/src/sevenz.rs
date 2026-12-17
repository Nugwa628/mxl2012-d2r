//! Reader for the 7z subset the release packager writes (spec 8.4).

mod crc;
mod header;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use lzma_rust2::{Lzma2Reader, LzmaReader};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::types::ManifestFile;
use crc::Crc32;
use header::{bad, Archive, Folder, Kind, Method};

const CHUNK: usize = 64 * 1024;
const PROGRESS_STEP: u64 = 1024 * 1024;

/// Extract only the `wanted` entries (paths under `client/`) into `dest`, checking CRC32 and sha256; returns bytes written.
pub fn extract_selected(
    archive: &Path,
    dest: &Path,
    wanted: &[ManifestFile],
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<u64> {
    cancel.check()?;
    let parsed = header::read_archive(archive)?;
    let plan = Plan::new(&parsed, wanted)?;
    sink.emit(Event::Stage("Extracting archive".into()));
    let mut job = Job {
        archive,
        dest,
        sink,
        cancel,
        buf: vec![0u8; CHUNK],
        total: plan.total,
        done: 0,
        last_emit: 0,
    };
    for file in &plan.empty {
        job.write_empty(file)?;
    }
    for (index, folder) in parsed.folders.iter().enumerate() {
        let Some(last) = (0..folder.subs.len())
            .rev()
            .find(|s| plan.streams.contains_key(&(index, *s)))
        else {
            continue;
        };
        job.extract_folder(&parsed, folder, index, last, &plan)?;
    }
    job.emit_progress("", true);
    Ok(job.done)
}

struct Plan<'a> {
    streams: HashMap<(usize, usize), &'a ManifestFile>,
    empty: Vec<&'a ManifestFile>,
    total: u64,
}

impl<'a> Plan<'a> {
    fn new(archive: &Archive, wanted: &'a [ManifestFile]) -> Result<Self> {
        let by_path: HashMap<&str, usize> = archive
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.path.as_str(), i))
            .collect();
        let mut seen = HashSet::new();
        let mut plan = Plan {
            streams: HashMap::new(),
            empty: Vec::new(),
            total: 0,
        };
        for file in wanted {
            header::validate_path(&file.path)?;
            if !seen.insert(file.path.to_lowercase()) {
                return Err(Error::InvalidArgs(format!(
                    "wanted file listed twice: {}",
                    file.path
                )));
            }
            let entry = by_path
                .get(file.path.as_str())
                .map(|i| &archive.entries[*i])
                .ok_or_else(|| bad(format!("{} is missing from the archive", file.path)))?;
            let size = match entry.kind {
                Kind::Dir => {
                    return Err(bad(format!("{} is a directory in the archive", file.path)))
                }
                Kind::EmptyFile => 0,
                Kind::Stream { folder, sub } => archive.folders[folder].subs[sub].size,
            };
            if size != file.size {
                return Err(Error::SizeMismatch {
                    path: file.path.clone(),
                    expected: file.size,
                    actual: size,
                });
            }
            match entry.kind {
                Kind::Stream { folder, sub } => plan.streams.insert((folder, sub), file),
                _ => {
                    plan.empty.push(file);
                    None
                }
            };
            plan.total += size;
        }
        Ok(plan)
    }
}

struct Job<'a> {
    archive: &'a Path,
    dest: &'a Path,
    sink: &'a dyn Sink,
    cancel: &'a Cancel,
    buf: Vec<u8>,
    total: u64,
    done: u64,
    last_emit: u64,
}

impl Job<'_> {
    fn emit_progress(&mut self, label: &str, force: bool) {
        if force || self.done - self.last_emit >= PROGRESS_STEP {
            self.last_emit = self.done;
            self.sink.emit(Event::Progress {
                done: self.done,
                total: self.total,
                label: label.to_string(),
            });
        }
    }

    fn write_empty(&mut self, file: &ManifestFile) -> Result<()> {
        self.cancel.check()?;
        let out = create_output(self.dest, &file.path)?;
        let result = verify_sha(&file.path, file, &Sha256::new().finalize());
        finish_output(out, result)
    }

    fn extract_folder(
        &mut self,
        archive: &Archive,
        folder: &Folder,
        index: usize,
        last: usize,
        plan: &Plan,
    ) -> Result<()> {
        let mut reader = open_decoder(self.archive, folder)?;
        for (sub_index, sub) in folder.subs.iter().enumerate().take(last + 1) {
            let entry = &archive.entries[sub.entry];
            match plan.streams.get(&(index, sub_index)) {
                Some(file) => self.copy_wanted(&mut reader, sub.size, sub.crc, file)?,
                None => self.drain(&mut reader, sub.size, sub.crc, &entry.path)?,
            }
        }
        Ok(())
    }

    fn drain(
        &mut self,
        reader: &mut dyn Read,
        size: u64,
        crc: Option<u32>,
        path: &str,
    ) -> Result<()> {
        let mut state = Crc32::new();
        let mut left = size;
        while left > 0 {
            self.cancel.check()?;
            let n = read_chunk(reader, &mut self.buf, left)?;
            state.update(&self.buf[..n]);
            left -= n as u64;
        }
        verify_crc(path, crc, state.finish())
    }

    fn copy_wanted(
        &mut self,
        reader: &mut dyn Read,
        size: u64,
        crc: Option<u32>,
        file: &ManifestFile,
    ) -> Result<()> {
        self.cancel.check()?;
        let mut out = create_output(self.dest, &file.path)?;
        let result = self.pump(reader, size, crc, file, &mut out.0);
        finish_output(out, result)
    }

    fn pump(
        &mut self,
        reader: &mut dyn Read,
        size: u64,
        crc: Option<u32>,
        file: &ManifestFile,
        out: &mut File,
    ) -> Result<()> {
        let mut state = Crc32::new();
        let mut sha = Sha256::new();
        let mut left = size;
        while left > 0 {
            self.cancel.check()?;
            let n = read_chunk(reader, &mut self.buf, left)?;
            let chunk = &self.buf[..n];
            state.update(chunk);
            sha.update(chunk);
            out.write_all(chunk)?;
            left -= n as u64;
            self.done += n as u64;
            self.emit_progress(&file.path, false);
        }
        verify_crc(&file.path, crc, state.finish())?;
        verify_sha(&file.path, file, &sha.finalize())?;
        out.flush()?;
        Ok(())
    }
}

fn read_chunk(reader: &mut dyn Read, buf: &mut [u8], left: u64) -> Result<usize> {
    let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
    loop {
        match reader.read(&mut buf[..want]) {
            Ok(0) => return Err(bad("stream ends before its declared size")),
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
}

fn verify_crc(path: &str, expected: Option<u32>, actual: u32) -> Result<()> {
    match expected {
        Some(want) if want != actual => Err(Error::HashMismatch {
            path: path.to_string(),
            expected: format!("crc32:{want:08x}"),
            actual: format!("crc32:{actual:08x}"),
        }),
        _ => Ok(()),
    }
}

fn verify_sha(path: &str, file: &ManifestFile, digest: &[u8]) -> Result<()> {
    let actual = hex::encode(digest);
    if actual.eq_ignore_ascii_case(&file.sha256) {
        Ok(())
    } else {
        Err(Error::HashMismatch {
            path: path.to_string(),
            expected: file.sha256.clone(),
            actual,
        })
    }
}

fn open_decoder(archive: &Path, folder: &Folder) -> Result<Box<dyn Read>> {
    let mut file = File::open(archive)?;
    file.seek(SeekFrom::Start(folder.pack_offset))?;
    let packed = BufReader::with_capacity(CHUNK, file.take(folder.pack_size));
    Ok(match folder.method {
        Method::Copy => Box::new(packed),
        Method::Lzma2 { dict } => Box::new(Lzma2Reader::new(packed, dict, None)),
        Method::Lzma { props, dict } => Box::new(LzmaReader::new_with_props(
            packed,
            folder.unpack_size,
            props,
            dict,
            None,
        )?),
    })
}

struct Output(File, PathBuf);

/// Creates `dest/rel` (parents included) without ever following a link.
fn create_output(dest: &Path, rel: &str) -> Result<Output> {
    let mut path = dest.to_path_buf();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let last = parts.peek().is_none();
        match fs::symlink_metadata(&path) {
            Ok(meta) if last && meta.is_file() => {}
            Ok(meta) if !last && meta.is_dir() => {}
            Ok(_) => {
                return Err(Error::UnsafePath(format!(
                    "{rel}: {} is a link or the wrong type",
                    path.display()
                )))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !last {
                    fs::create_dir(&path)?;
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)?;
    Ok(Output(file, path))
}

/// Removes the partial file when the write or verification failed.
fn finish_output(out: Output, result: Result<()>) -> Result<()> {
    if result.is_err() {
        drop(out.0);
        let _ = fs::remove_file(&out.1);
    }
    result
}
