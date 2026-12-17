//! Blocking transport for `https://`, `http://`, `file://` and plain-folder sites (spec 8.3).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use url::Url;

use crate::confine;
use crate::error::{Error, Result};
use crate::events::Cancel;

const CHUNK: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// Total budget of one body; a longer transfer ends as a retryable error and resumes from its `.part`.
const BODY_TIMEOUT: Duration = Duration::from_secs(20 * 60);

pub struct Http {
    user_agent: String,
    agent: ureq::Agent,
}

impl Http {
    /// `product` is the brand's `userAgent`; requests send `<product>/<launcher version>`.
    pub fn new(product: &str) -> Result<Http> {
        if product.is_empty() || product.contains(['\r', '\n', '\0']) {
            return Err(Error::InvalidArgs("the User-Agent must be a single non-empty line".to_string()));
        }
        let user_agent = format!("{product}/{}", env!("CARGO_PKG_VERSION"));
        let config = ureq::Agent::config_builder()
            .user_agent(user_agent.as_str())
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RESPONSE_TIMEOUT))
            .timeout_recv_body(Some(BODY_TIMEOUT))
            .build();
        Ok(Http { user_agent, agent: config.into() })
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// Small document (channel file, manifest) with a size limit.
    pub fn get_bytes(&self, url: &str, max_bytes: u64, cancel: &Cancel) -> Result<Vec<u8>> {
        cancel.check()?;
        let interrupted = || cancel.is_cancelled();
        let mut out = Vec::new();
        match resolve(url)? {
            Location::File(path) => {
                let file = open_local(&path, url)?;
                read_limited(file, &mut out, max_bytes, url, &interrupted, ReadSide::Local)?;
            }
            Location::Remote(remote) => {
                let (status, mut response) = self.request(&remote, 0)?;
                if status != 200 {
                    return Err(status_error(status, url));
                }
                let reader = response.body_mut().as_reader();
                read_limited(reader, &mut out, max_bytes, url, &interrupted, ReadSide::Network)?;
            }
        }
        Ok(out)
    }

    /// Download into `part` (resumable with a `Range` request); returns the final size.
    pub fn get_to_file(&self, url: &str, part: &Path, cancel: &Cancel) -> Result<u64> {
        self.get_to_file_with(url, part, &|| cancel.is_cancelled(), &mut |_| {})
    }

    /// Like `get_to_file` with an interruption probe and a callback that receives the absolute size of `part` after each chunk.
    ///
    /// A `206` appends to an existing part, a `200` (server ignored the range) or a failed range restarts it from zero.
    pub fn get_to_file_with(
        &self,
        url: &str,
        part: &Path,
        interrupted: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64> {
        if interrupted() {
            return Err(Error::Cancelled);
        }
        match resolve(url)? {
            Location::File(path) => copy_local(&path, url, part, interrupted, progress),
            Location::Remote(remote) => self.fetch_remote(&remote, url, part, interrupted, progress),
        }
    }

    fn request(&self, url: &str, offset: u64) -> Result<(u16, ureq::http::Response<ureq::Body>)> {
        let mut request = self.agent.get(url);
        if offset > 0 {
            request = request.header("Range", format!("bytes={offset}-"));
        }
        let response = request.call().map_err(|e| transport_error(url, &e))?;
        Ok((response.status().as_u16(), response))
    }

    fn fetch_remote(
        &self,
        remote: &str,
        url: &str,
        part: &Path,
        interrupted: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64> {
        let mut allow_range = true;
        loop {
            let offset = if allow_range { part_len(part)? } else { 0 };
            let (status, mut response) = self.request(remote, offset)?;
            let (mut file, start) = match status {
                206 => {
                    let start = content_range_start(&response);
                    if start != Some(offset) {
                        truncate(part)?;
                        return Err(Error::Http {
                            status,
                            url: url.to_string(),
                            message: format!("the server resumed at {start:?} instead of {offset}"),
                        });
                    }
                    (confine::open_part(part, true)?, offset)
                }
                200 => (confine::open_part(part, false)?, 0),
                416 if offset > 0 => match content_range_total(&response) {
                    Some(total) if total == offset => return Ok(offset),
                    _ => {
                        truncate(part)?;
                        allow_range = false;
                        continue;
                    }
                },
                _ => return Err(status_error(status, url)),
            };
            let expected_end = response.body().content_length().map(|len| start + len);
            let reader = response.body_mut().as_reader();
            let end = pump(reader, &mut file, start, interrupted, progress, ReadSide::Network, url)?;
            if expected_end.is_some_and(|expected| end < expected) {
                return Err(Error::Http {
                    status: 0,
                    url: url.to_string(),
                    message: format!("connection closed after {end} of {} bytes", expected_end.unwrap_or(0)),
                });
            }
            return Ok(end);
        }
    }
}

/// Turn a site setting (URL or plain folder) into a root URL with a trailing `/`.
pub fn site_root(site: &str) -> Result<String> {
    let site = site.trim();
    if site.is_empty() {
        return Err(Error::InvalidArgs("the site is empty".to_string()));
    }
    let mut root = match resolve(site)? {
        Location::Remote(url) => url,
        Location::File(path) => Url::from_directory_path(&path)
            .map_err(|()| Error::InvalidArgs(format!("'{site}' is not a usable folder path")))?
            .to_string(),
    };
    if !root.ends_with('/') {
        root.push('/');
    }
    Ok(root)
}

/// Join a site-relative path onto a root from `site_root`.
pub fn join_url(root: &str, rel: &str) -> String {
    format!("{root}{}", rel.trim_start_matches('/'))
}

/// Statuses a retry cannot fix.
pub fn is_fatal_status(status: u16) -> bool {
    matches!(status, 403 | 404 | 410)
}

/// A failed attempt that is worth repeating: transport errors, other HTTP statuses, and corrupt or short data.
pub fn is_retryable(error: &Error) -> bool {
    match error {
        Error::Http { status, .. } => !is_fatal_status(*status),
        Error::HashMismatch { .. } | Error::SizeMismatch { .. } => true,
        _ => false,
    }
}

enum Location {
    Remote(String),
    File(PathBuf),
}

fn resolve(location: &str) -> Result<Location> {
    let lower = location.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let url = Url::parse(location).map_err(|e| Error::InvalidArgs(format!("invalid URL '{location}': {e}")))?;
        if url.host_str().is_none_or(str::is_empty) {
            return Err(Error::InvalidArgs(format!("URL '{location}' has no host")));
        }
        return Ok(Location::Remote(url.to_string()));
    }
    if lower.starts_with("file://") {
        let url = Url::parse(location).map_err(|e| Error::InvalidArgs(format!("invalid URL '{location}': {e}")))?;
        let path =
            url.to_file_path().map_err(|()| Error::InvalidArgs(format!("'{location}' is not a local file URL")))?;
        return Ok(Location::File(path));
    }
    if location.contains("://") {
        return Err(Error::Unsupported(format!(
            "'{location}' uses an unsupported scheme (http, https, file or a folder)"
        )));
    }
    Ok(Location::File(std::path::absolute(location)?))
}

fn part_len(part: &Path) -> Result<u64> {
    confine::refuse_link(part)?;
    match fs::metadata(part) {
        Ok(meta) if meta.is_file() => Ok(meta.len()),
        Ok(_) => Err(Error::Io(io::Error::other(format!("{} is not a file", part.display())))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e.into()),
    }
}

fn truncate(part: &Path) -> Result<()> {
    match fs::remove_file(part) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn header_str<'a>(response: &'a ureq::http::Response<ureq::Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name).and_then(|v| v.to_str().ok())
}

/// `Content-Range: bytes START-END/TOTAL`.
fn content_range_start(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    let value = header_str(response, "content-range")?.trim().strip_prefix("bytes ")?;
    value.split(['-', '/']).next()?.trim().parse().ok()
}

/// `Content-Range: bytes */TOTAL` of a 416 answer.
fn content_range_total(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    let value = header_str(response, "content-range")?.trim().strip_prefix("bytes ")?;
    value.rsplit('/').next()?.trim().parse().ok()
}

fn status_error(status: u16, url: &str) -> Error {
    let message = ureq::http::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("unexpected status")
        .to_string();
    Error::Http { status, url: url.to_string(), message }
}

fn transport_error(url: &str, error: &ureq::Error) -> Error {
    Error::Http { status: 0, url: url.to_string(), message: error.to_string() }
}

#[derive(Clone, Copy)]
enum ReadSide {
    Network,
    Local,
}

fn read_error(side: ReadSide, url: &str, error: io::Error) -> Error {
    match side {
        ReadSide::Network => Error::Http { status: 0, url: url.to_string(), message: error.to_string() },
        ReadSide::Local => Error::Io(error),
    }
}

fn read_limited(
    mut reader: impl Read,
    out: &mut Vec<u8>,
    max_bytes: u64,
    url: &str,
    interrupted: &dyn Fn() -> bool,
    side: ReadSide,
) -> Result<()> {
    let mut buf = vec![0u8; CHUNK];
    loop {
        if interrupted() {
            return Err(Error::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| read_error(side, url, e))?;
        if n == 0 {
            return Ok(());
        }
        if out.len() as u64 + n as u64 > max_bytes {
            return Err(Error::Refused(format!("the response from {url} is larger than {max_bytes} bytes")));
        }
        out.extend_from_slice(&buf[..n]);
    }
}

/// Copy `reader` to `file`, checking for interruption per chunk; `start` is the size already in the file.
fn pump(
    mut reader: impl Read,
    file: &mut File,
    start: u64,
    interrupted: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64),
    side: ReadSide,
    url: &str,
) -> Result<u64> {
    let mut buf = vec![0u8; CHUNK];
    let mut position = start;
    progress(position);
    loop {
        if interrupted() {
            return Err(Error::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| read_error(side, url, e))?;
        if n == 0 {
            return Ok(position);
        }
        file.write_all(&buf[..n])?;
        position += n as u64;
        progress(position);
    }
}

fn open_local(path: &Path, url: &str) -> Result<File> {
    File::open(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => status_error(404, url),
        io::ErrorKind::PermissionDenied => status_error(403, url),
        _ => Error::Io(e),
    })
}

fn copy_local(
    path: &Path,
    url: &str,
    part: &Path,
    interrupted: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64),
) -> Result<u64> {
    let mut source = open_local(path, url)?;
    let total = source.metadata()?.len();
    let offset = part_len(part)?;
    let (mut file, start) = if offset > 0 && offset < total {
        source.seek(SeekFrom::Start(offset))?;
        (confine::open_part(part, true)?, offset)
    } else if offset == total && offset > 0 {
        return Ok(offset);
    } else {
        (confine::open_part(part, false)?, 0)
    };
    pump(source, &mut file, start, interrupted, progress, ReadSide::Local, url)
}
