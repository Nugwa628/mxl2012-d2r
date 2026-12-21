use std::collections::HashSet;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};

pub const LINK_PROTOCOL_VERSION: u16 = 1;
pub const MAX_BUNDLE_FILE_LEN: u64 = 64 * 1024;
const MIN_LEASE_TTL_MS: u32 = 5_000;
const MAX_LEASE_TTL_MS: u32 = 120_000;
const MAX_NODE_ID_LEN: usize = 15;
const MAX_TEMP_ATTEMPTS: usize = 32;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkBundle {
    pub version: u16,
    pub node_id: String,
    pub gsid: u32,
    pub hub_addrs: Vec<SocketAddr>,
    pub hub_cert_sha256: [u8; 32],
    pub node_cert_sha256: [u8; 32],
    pub lease_ttl_ms: u32,
    pub fence_margin_ms: u32,
    pub heartbeat_ms: u32,
}

fn bad<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Bundle(why.into()))
}

fn is_valid_node_id(node_id: &str) -> bool {
    (1..=MAX_NODE_ID_LEN).contains(&node_id.len())
        && node_id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

fn parse_hex32(key: &str, value: &str) -> Result<[u8; 32]> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return bad(format!("{key} is not 64 hex digits"));
    }
    let bytes = hex::decode(value).map_err(|_| Error::Bundle(format!("{key} is not 64 hex digits")))?;
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn parse_num<T: std::str::FromStr>(key: &str, value: &str) -> Result<T> {
    value
        .parse()
        .map_err(|_| Error::Bundle(format!("{key} is not a valid number")))
}

fn parse_addrs(value: &str) -> Result<Vec<SocketAddr>> {
    value
        .split(',')
        .map(|part| {
            part.trim().parse().map_err(|_| {
                Error::Bundle(format!("hub_addrs entry {:?} is not an address", part.trim()))
            })
        })
        .collect()
}

impl LinkBundle {
    pub fn hub_cert_fingerprint_hex(&self) -> String {
        hex::encode(self.hub_cert_sha256)
    }

    pub fn node_cert_fingerprint_hex(&self) -> String {
        hex::encode(self.node_cert_sha256)
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != LINK_PROTOCOL_VERSION {
            return bad("unsupported bundle version");
        }
        if !is_valid_node_id(&self.node_id) {
            return bad("node_id must match [a-z0-9-]{1,15}");
        }
        if self.gsid == 0 {
            return bad("gsid must be above zero");
        }
        if self.hub_addrs.is_empty() {
            return bad("hub_addrs is empty");
        }
        let mut seen = HashSet::new();
        if !self.hub_addrs.iter().all(|addr| seen.insert(*addr)) {
            return bad("hub_addrs repeats an address");
        }
        if !(MIN_LEASE_TTL_MS..=MAX_LEASE_TTL_MS).contains(&self.lease_ttl_ms) {
            return bad("lease_ttl_ms must be within 5000..=120000");
        }
        if self.fence_margin_ms == 0 || self.fence_margin_ms >= self.lease_ttl_ms {
            return bad("fence_margin_ms must be above zero and below lease_ttl_ms");
        }
        if self.heartbeat_ms == 0 || self.heartbeat_ms >= self.lease_ttl_ms {
            return bad("heartbeat_ms must be above zero and below lease_ttl_ms");
        }
        Ok(())
    }

    pub fn encode_text(&self) -> Result<String> {
        self.validate()?;
        let addrs: Vec<String> = self.hub_addrs.iter().map(ToString::to_string).collect();
        Ok(format!(
            "# d2-link node bundle\nversion = {}\nnode_id = {}\ngsid = {}\nhub_addrs = {}\nhub_cert_sha256 = {}\n\
             node_cert_sha256 = {}\nlease_ttl_ms = {}\nfence_margin_ms = {}\nheartbeat_ms = {}\n",
            self.version,
            self.node_id,
            self.gsid,
            addrs.join(","),
            self.hub_cert_fingerprint_hex(),
            self.node_cert_fingerprint_hex(),
            self.lease_ttl_ms,
            self.fence_margin_ms,
            self.heartbeat_ms,
        ))
    }

    pub fn decode_text(text: &str) -> Result<Self> {
        let mut fields: Vec<(&str, &str)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return bad(format!("line {line:?} is not key = value"));
            };
            let (key, value) = (key.trim(), value.trim());
            if fields.iter().any(|(k, _)| *k == key) {
                return bad(format!("duplicate key {key}"));
            }
            fields.push((key, value));
        }
        const KEYS: [&str; 9] = [
            "version",
            "node_id",
            "gsid",
            "hub_addrs",
            "hub_cert_sha256",
            "node_cert_sha256",
            "lease_ttl_ms",
            "fence_margin_ms",
            "heartbeat_ms",
        ];
        if let Some((key, _)) = fields.iter().find(|(k, _)| !KEYS.contains(k)) {
            return bad(format!("unknown key {key}"));
        }
        let get = |key: &str| match fields.iter().find(|(k, _)| *k == key) {
            Some((_, v)) => Ok(*v),
            None => bad(format!("missing key {key}")),
        };
        let bundle = Self {
            version: parse_num("version", get("version")?)?,
            node_id: get("node_id")?.to_owned(),
            gsid: parse_num("gsid", get("gsid")?)?,
            hub_addrs: parse_addrs(get("hub_addrs")?)?,
            hub_cert_sha256: parse_hex32("hub_cert_sha256", get("hub_cert_sha256")?)?,
            node_cert_sha256: parse_hex32("node_cert_sha256", get("node_cert_sha256")?)?,
            lease_ttl_ms: parse_num("lease_ttl_ms", get("lease_ttl_ms")?)?,
            fence_margin_ms: parse_num("fence_margin_ms", get("fence_margin_ms")?)?,
            heartbeat_ms: parse_num("heartbeat_ms", get("heartbeat_ms")?)?,
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub fn load_file(path: &Path) -> Result<Self> {
        if std::fs::metadata(path)?.len() > MAX_BUNDLE_FILE_LEN {
            return bad("bundle file is larger than 64 KiB");
        }
        Self::decode_text(&std::fs::read_to_string(path)?)
    }

    pub fn save_file(&self, path: &Path) -> Result<()> {
        let text = self.encode_text()?;
        if path.file_name().is_none() {
            return bad(format!("bundle path {} has no file name", path.display()));
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let (tmp, mut file) = create_temp_file(path)?;
        let write_result = (|| -> std::io::Result<()> {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            replace_file(&tmp, path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        })();
        if let Err(e) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(Error::Bundle(format!(
                "failed to save bundle {}: {e}",
                path.display()
            )));
        }
        Ok(())
    }
}

fn create_temp_file(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let pid = std::process::id();
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut tmp_os = path.as_os_str().to_owned();
        tmp_os.push(format!(".{pid}.{seq}.tmp"));
        let tmp = PathBuf::from(tmp_os);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("unable to allocate unique temp file beside {}", path.display()),
    ))
}

#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

    let encode = |p: &Path| -> std::io::Result<Vec<u16>> {
        let mut wide = Vec::new();
        for unit in p.as_os_str().encode_wide() {
            if unit == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "path contains interior NUL",
                ));
            }
            wide.push(unit);
        }
        wide.push(0);
        Ok(wide)
    };
    let src = encode(from)?;
    let dst = encode(to)?;
    // SAFETY: `src` and `dst` are valid NUL-terminated UTF-16 paths for the duration of the call.
    let ok = unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> LinkBundle {
        LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-a".into(),
            gsid: 7,
            hub_addrs: vec![
                "203.0.113.10:6114".parse().unwrap(),
                "[2001:db8::1]:6114".parse().unwrap(),
            ],
            hub_cert_sha256: [0xab; 32],
            node_cert_sha256: [0x01; 32],
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        }
    }

    #[test]
    fn text_round_trip_comments_and_fingerprints() {
        let bundle = sample();
        let text = bundle.encode_text().unwrap();
        assert_eq!(bundle.hub_cert_fingerprint_hex(), "ab".repeat(32));
        assert_eq!(bundle.node_cert_fingerprint_hex(), "01".repeat(32));
        assert_eq!(LinkBundle::decode_text(&text).unwrap(), bundle);

        let with_comments = format!("\n# leading comment\n\n{text}\n   # trailing comment\n");
        assert_eq!(LinkBundle::decode_text(&with_comments).unwrap(), bundle);
        assert_eq!(LinkBundle::decode_text(&with_comments).unwrap().encode_text().unwrap(), text);
    }

    #[test]
    fn invalid_fields_are_rejected() {
        type Mutation = Box<dyn Fn(&mut LinkBundle)>;
        let cases: Vec<Mutation> = vec![
            Box::new(|b| b.version = 2),
            Box::new(|b| b.node_id = "Node A".into()),
            Box::new(|b| b.node_id = "node_1".into()),
            Box::new(|b| b.node_id = String::new()),
            Box::new(|b| b.node_id = "a".repeat(16)),
            Box::new(|b| b.gsid = 0),
            Box::new(|b| b.hub_addrs.clear()),
            Box::new(|b| b.hub_addrs.push(b.hub_addrs[0])),
            Box::new(|b| b.lease_ttl_ms = 4_999),
            Box::new(|b| b.lease_ttl_ms = 120_001),
            Box::new(|b| b.fence_margin_ms = 0),
            Box::new(|b| b.fence_margin_ms = b.lease_ttl_ms),
            Box::new(|b| b.heartbeat_ms = 0),
            Box::new(|b| b.heartbeat_ms = b.lease_ttl_ms),
        ];
        for (i, mutate) in cases.iter().enumerate() {
            let mut bundle = sample();
            mutate(&mut bundle);
            assert!(matches!(bundle.validate(), Err(Error::Bundle(_))), "case {i}");
            assert!(matches!(bundle.encode_text(), Err(Error::Bundle(_))), "encode case {i}");
        }
    }

    #[test]
    fn decode_rejects_malformed_text() {
        let good = sample().encode_text().unwrap();
        let replace = |from: &str, to: &str| good.replace(from, to);
        let bad_texts = [
            format!("{good}extra = 1\n"),
            format!("{good}gsid = 8\n"),
            good.replace("gsid = 7\n", ""),
            replace("gsid = 7", "gsid = seven"),
            replace("hub_addrs = 203.0.113.10:6114,[2001:db8::1]:6114", "hub_addrs = nonsense"),
            replace(
                "hub_addrs = 203.0.113.10:6114,[2001:db8::1]:6114",
                "hub_addrs = 203.0.113.10:6114,203.0.113.10:6114",
            ),
            replace(&"ab".repeat(32), &"zz".repeat(32)),
            replace(&"ab".repeat(32), &"ab".repeat(31)),
            replace("version = 1", "version = 2"),
            format!("{good}not a pair\n"),
        ];
        for (i, text) in bad_texts.iter().enumerate() {
            assert!(matches!(LinkBundle::decode_text(text), Err(Error::Bundle(_))), "case {i}");
        }
        assert!(matches!(LinkBundle::decode_text(""), Err(Error::Bundle(_))));
    }

    #[test]
    fn file_round_trip_and_size_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested").join("node.bundle");
        let bundle = sample();
        bundle.save_file(&path).unwrap();
        assert_eq!(LinkBundle::load_file(&path).unwrap(), bundle);

        std::fs::write(&path, vec![b'#'; (MAX_BUNDLE_FILE_LEN + 1) as usize]).unwrap();
        assert!(matches!(LinkBundle::load_file(&path), Err(Error::Bundle(_))));
        assert!(matches!(LinkBundle::load_file(&tmp.path().join("missing")), Err(Error::Io(_))));
    }

    #[test]
    fn save_file_overwrites_atomically_and_leaves_no_tmp_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bundles");
        let path = dir.join("community.bundle");

        let first = sample();
        first.save_file(&path).unwrap();

        let mut second = sample();
        second.node_id = "node-b".into();
        second.gsid = 42;
        second.save_file(&path).unwrap();

        assert_eq!(LinkBundle::load_file(&path).unwrap(), second);

        let entries: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["community.bundle".to_owned()]);
    }

    #[test]
    fn save_file_cleans_up_temp_file_on_replace_error() {
        let tmp = tempfile::tempdir().unwrap();
        let target_dir = tmp.path().join("existing-dir");
        std::fs::create_dir_all(&target_dir).unwrap();

        let err = sample().save_file(&target_dir).unwrap_err();
        assert!(matches!(err, Error::Bundle(_)));

        let leftover_tmps: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty(), "leftover tmp files: {leftover_tmps:?}");
    }

    #[cfg(unix)]
    #[test]
    fn save_file_sets_owner_only_mode_0600() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("owner-only.bundle");
        let bundle = sample();
        bundle.save_file(&path).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        bundle.save_file(&path).unwrap();
        let overwritten_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(overwritten_mode, 0o600);
    }
}
