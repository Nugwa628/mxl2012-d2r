use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};

pub const SCRUBBED_PASSWORD_ENV_VARS: &[&str] = &[
    "NODE_HOST_PASSWORD",
    "D2R_REALM_PASSWORD",
    "D2R_REALM_GAME_PASSWORD",
];

pub fn scrub_child_env(cmd: &mut Command, extra_vars: &[String]) {
    for var in SCRUBBED_PASSWORD_ENV_VARS {
        cmd.env_remove(var);
    }
    for var in extra_vars {
        let trimmed = var.trim();
        if !trimmed.is_empty() {
            cmd.env_remove(trimmed);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeIdentity {
    pub base_path: PathBuf,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    pub fingerprint: String,
}

pub fn identity_base_path(identity_dir: &Path) -> PathBuf {
    identity_dir.join("node")
}

fn with_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

pub fn parse_fingerprint_output(stdout: &str) -> Result<String> {
    let trimmed = stdout.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Identity(format!(
            "expected 64 ASCII hex digits from node-identity, got {trimmed:?}"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

pub fn ensure_node_identity(staged_server: &Path, identity_dir: &Path) -> Result<NodeIdentity> {
    ensure_node_identity_with_scrub(staged_server, identity_dir, &[])
}

pub fn ensure_node_identity_with_scrub(
    staged_server: &Path,
    identity_dir: &Path,
    extra_scrub_env_vars: &[String],
) -> Result<NodeIdentity> {
    // d2-server node-identity appends .crt/.key directly and does not create parent directories.
    fs::create_dir_all(identity_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(identity_dir, fs::Permissions::from_mode(0o700))?;
    }

    let base_path = identity_base_path(identity_dir);
    let cert_path = with_suffix(&base_path, ".crt");
    let key_path = with_suffix(&base_path, ".key");

    let mut cmd = Command::new(staged_server);
    cmd.args(["node-identity", "--quic-identity"])
        .arg(&base_path)
        .arg("--print-fp");
    scrub_child_env(&mut cmd, extra_scrub_env_vars);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().map_err(|e| {
        Error::Identity(format!(
            "failed to run {} node-identity: {e}",
            staged_server.display()
        ))
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(Error::Identity(if detail.is_empty() {
            format!("node-identity exited with status {}", output.status)
        } else {
            format!("node-identity exited with status {}: {detail}", output.status)
        }));
    }

    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|e| Error::Identity(format!("node-identity output was not valid UTF-8: {e}")))?;
    let fingerprint = parse_fingerprint_output(stdout)?;

    if !cert_path.is_file() {
        return Err(Error::Identity(format!(
            "expected node certificate at {} after node-identity",
            cert_path.display()
        )));
    }
    if !key_path.is_file() {
        return Err(Error::Identity(format!(
            "expected node private key at {} after node-identity",
            key_path.display()
        )));
    }

    Ok(NodeIdentity {
        base_path,
        cert_path,
        key_path,
        fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_path_and_fingerprint_parsing() {
        let base = identity_base_path(Path::new("/tmp/data/node/identity"));
        assert_eq!(base, PathBuf::from("/tmp/data/node/identity/node"));
        assert_eq!(with_suffix(&base, ".crt"), PathBuf::from("/tmp/data/node/identity/node.crt"));
        assert_eq!(with_suffix(&base, ".key"), PathBuf::from("/tmp/data/node/identity/node.key"));

        let upper = "ABCDEF01".repeat(8);
        let parsed = parse_fingerprint_output(&format!("  {upper}\r\n")).unwrap();
        assert_eq!(parsed, upper.to_ascii_lowercase());

        assert!(matches!(parse_fingerprint_output(""), Err(Error::Identity(_))));
        assert!(matches!(parse_fingerprint_output(&"ab".repeat(31)), Err(Error::Identity(_))));
        assert!(matches!(parse_fingerprint_output(&"ab".repeat(33)), Err(Error::Identity(_))));
        assert!(matches!(parse_fingerprint_output(&"zz".repeat(32)), Err(Error::Identity(_))));
    }

    #[test]
    fn scrub_child_env_removes_default_and_custom_password_vars() {
        let extra = vec![
            "CUSTOM_HOST_PASS_ENV".to_owned(),
            "   ".to_owned(),
            String::new(),
        ];

        let mut cmd = Command::new("placeholder");
        cmd.env("NODE_HOST_PASSWORD", "pw1")
            .env("D2R_REALM_PASSWORD", "pw2")
            .env("D2R_REALM_GAME_PASSWORD", "pw3")
            .env("CUSTOM_HOST_PASS_ENV", "pw4")
            .env("KEEP_UNRELATED_VAR", "keep-value");
        scrub_child_env(&mut cmd, &extra);

        let env_map: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        for name in [
            "NODE_HOST_PASSWORD",
            "D2R_REALM_PASSWORD",
            "D2R_REALM_GAME_PASSWORD",
            "CUSTOM_HOST_PASS_ENV",
        ] {
            assert_eq!(
                env_map.get(std::ffi::OsStr::new(name)),
                Some(&None),
                "expected {name} to be marked removed"
            );
        }
        assert_eq!(
            env_map.get(std::ffi::OsStr::new("KEEP_UNRELATED_VAR")),
            Some(&Some(std::ffi::OsStr::new("keep-value")))
        );

        #[cfg(unix)]
        {
            let mut probe = Command::new("/bin/sh");
            probe
                .args([
                    "-c",
                    "printf '%s|%s|%s|%s|%s' \"${NODE_HOST_PASSWORD-unset}\" \"${D2R_REALM_PASSWORD-unset}\" \"${D2R_REALM_GAME_PASSWORD-unset}\" \"${CUSTOM_HOST_PASS_ENV-unset}\" \"${KEEP_UNRELATED_VAR-unset}\"",
                ])
                .env("NODE_HOST_PASSWORD", "pw1")
                .env("D2R_REALM_PASSWORD", "pw2")
                .env("D2R_REALM_GAME_PASSWORD", "pw3")
                .env("CUSTOM_HOST_PASS_ENV", "pw4")
                .env("KEEP_UNRELATED_VAR", "keep-value");
            scrub_child_env(&mut probe, &extra);
            let output = probe.output().unwrap();
            assert!(output.status.success());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                "unset|unset|unset|unset|keep-value"
            );
        }
    }
}
