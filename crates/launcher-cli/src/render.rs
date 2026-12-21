//! Human and JSON text of every command's result.

use std::fmt::Write as _;
use std::path::Path;

use launcher_core::auth::{redact_launch_args, AuthValueSource, LinuxAuthSummary};
use launcher_core::brand::BrandRealm;
use launcher_core::error::Error;
use launcher_core::types::{
    CleanupReport, Detection, InstallMode, InstallReport, LaunchCommand, PlayMode, PlayReport, PrefixReport, SaveCopy,
    SelfUpdateReport, Settings, SignInVerdict, Status, VerifyManifestReport, VerifyReport,
};
use serde_json::{json, Value};

/// What a command produced: the JSON document, the human text and the exit status.
pub struct Output {
    pub json: Value,
    pub text: String,
    pub code: i32,
}

impl Output {
    pub fn new(json: Value, text: impl Into<String>) -> Self {
        Self { json, text: text.into(), code: 0 }
    }

    pub fn ok(text: impl Into<String>) -> Self {
        Self::new(json!({ "ok": true }), text)
    }
}

pub fn output_text(output: &Output, json: bool) -> String {
    if json {
        return format!("{}\n", serde_json::to_string_pretty(&output.json).unwrap_or_default());
    }
    if output.text.is_empty() || output.text.ends_with('\n') {
        output.text.clone()
    } else {
        format!("{}\n", output.text)
    }
}

pub fn error_json(error: &Error, code: i32) -> String {
    json!({ "ok": false, "error": error.to_string(), "exit_code": code }).to_string()
}

pub fn status(s: &Status) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "{} (launcher {})", s.display_name, s.launcher_version);
    let _ = writeln!(t, "Site: {} (channel {})", s.site, s.channel);
    let _ = writeln!(t, "Install folder: {}", s.install_dir.display());
    let installed = match (&s.installed_version, s.foreign_install) {
        (_, true) => "not ours: the folder belongs to another product or has no install marker".to_string(),
        (Some(v), false) => v.clone(),
        (None, false) => "not installed".to_string(),
    };
    let _ = writeln!(t, "Installed: {installed}");
    match (&s.available, &s.offline_reason) {
        (Some(a), _) => {
            let test = if a.complete { "" } else { " (test package)" };
            let _ = writeln!(t, "Available: {}{test}, {} bytes", a.version, a.total_size);
        }
        (None, Some(reason)) => {
            let _ = writeln!(t, "Available: unknown ({reason})");
        }
        (None, None) => {}
    }
    if let Some(entry) = &s.launcher_update {
        let _ = writeln!(t, "Launcher update: {} is available (run self-update)", entry.version);
    }
    match &s.d2r {
        Some(d) => {
            let build = d
                .build_info
                .as_ref()
                .map_or(String::new(), |b| format!(" (version {}, build {})", b.version, b.build));
            let _ = writeln!(t, "Diablo II: Resurrected: {}{build}", d.path.display());
        }
        None => match &s.d2r_error {
            Some(error) => {
                let _ = writeln!(t, "Diablo II: Resurrected: invalid ({error})");
            }
            None => {
                let _ = writeln!(t, "Diablo II: Resurrected: not found");
            }
        },
    }
    if let Some(sign_in) = &s.sign_in {
        let verdict = match sign_in.verdict {
            SignInVerdict::Valid => "verified",
            SignInVerdict::Expired => "expired",
            SignInVerdict::ClockSkew => "clock skew",
            SignInVerdict::Missing => "missing",
            SignInVerdict::Unknown => "unknown",
        };
        let _ = writeln!(t, "D2R ownership: {verdict} ({})", sign_in.message);
    }
    let _ = writeln!(t, "Game running: {}", if s.game_running { "yes" } else { "no" });
    if let Some(reason) = launcher_core::ops::play_blocked(s) {
        let _ = writeln!(t, "Play is blocked: {reason}");
    }
    t
}

pub fn detection(d: &Detection) -> String {
    let mut t = String::new();
    section(&mut t, "Diablo II: Resurrected", d.installs.iter().map(|i| format!("{} [{}]", i.path.display(), i.source)));
    section(
        &mut t,
        "Wine prefixes",
        d.prefixes.iter().map(|p| format!("{} [{}]{}", p.path.display(), p.source, if p.has_d2r { " has D2R" } else { "" })),
    );
    section(&mut t, "Runners", d.runners.iter().map(|r| format!("{} ({})", r.name, r.path.display())));
    if let Some(auth) = &d.linux_auth {
        section(
            &mut t,
            "Linux login",
            [
                format!("cookie.bin: {}", auth_source_label(auth.cookie_path)),
                format!("MachineGuid: {}", auth_source_label(auth.machine_guid)),
                format!("Volume serial: {}", auth_source_label(auth.volume_serial)),
            ]
            .into_iter(),
        );
    }
    section(&mut t, "Warnings", d.warnings.iter().map(|w| format!("{}: {}", w.code, w.message)));
    t
}

fn auth_source_label(source: AuthValueSource) -> &'static str {
    match source {
        AuthValueSource::Override => "override",
        AuthValueSource::Saved => "saved",
        AuthValueSource::Prefix => "detected from prefix",
        AuthValueSource::Missing => "not set",
    }
}

fn config_auth_label(source: AuthValueSource) -> &'static str {
    match source {
        AuthValueSource::Override => "override",
        AuthValueSource::Saved => "configured",
        AuthValueSource::Prefix => "detected from prefix",
        AuthValueSource::Missing => "not set",
    }
}

pub fn config(
    settings: &Settings,
    auth: &LinuxAuthSummary,
    effective_cookie_path: Option<&Path>,
    realm: Option<(&BrandRealm, PlayMode)>,
) -> String {
    let mut t = String::new();
    let shown_cookie = match auth.cookie_path {
        AuthValueSource::Override => effective_cookie_path,
        AuthValueSource::Saved => settings.cookie_path.as_deref(),
        AuthValueSource::Prefix | AuthValueSource::Missing => None,
    };
    match shown_cookie {
        Some(path) => {
            let _ = writeln!(t, "cookie.bin: {} ({})", config_auth_label(auth.cookie_path), path.display());
        }
        None => {
            let _ = writeln!(t, "cookie.bin: {}", config_auth_label(auth.cookie_path));
        }
    }
    let _ = writeln!(t, "MachineGuid: {}", config_auth_label(auth.machine_guid));
    let _ = writeln!(t, "Volume serial: {}", config_auth_label(auth.volume_serial));
    if let Some((realm, mode)) = realm {
        let _ = writeln!(t, "Play mode: {mode} (realm {} at {})", realm.display_name(), realm.server());
    }
    t
}

pub fn config_json(settings: &Settings, auth: &LinuxAuthSummary, realm: Option<(&BrandRealm, PlayMode)>) -> Value {
    let mut value = json!({
        "cookiePath": settings.cookie_path,
        "machineGuidSet": settings.machine_guid.is_some(),
        "volumeSerialSet": settings.volume_serial.is_some(),
        "linuxAuth": auth,
    });
    if let Some((realm, mode)) = realm {
        value["playMode"] = json!(mode);
        value["realm"] = json!({ "name": realm.display_name(), "server": realm.server() });
    }
    value
}

fn section(out: &mut String, title: &str, lines: impl Iterator<Item = String>) {
    let lines: Vec<String> = lines.collect();
    if lines.is_empty() {
        let _ = writeln!(out, "{title}: none");
        return;
    }
    let _ = writeln!(out, "{title}:");
    for line in lines {
        let _ = writeln!(out, "  {line}");
    }
}

pub fn install(r: &InstallReport) -> String {
    let verb = match r.mode {
        InstallMode::Install => "Installed",
        InstallMode::Update => "Updated to",
        InstallMode::Repair => "Repaired",
    };
    let mut t = String::new();
    if r.up_to_date {
        let _ = writeln!(t, "Already up to date ({}).", r.to_version);
    } else {
        let from = r.from_version.as_deref().map_or(String::new(), |v| format!(" from {v}"));
        let _ = writeln!(
            t,
            "{verb} {}{from} via {}: {} bytes fetched, {} files written, {} removed, {} kept.",
            r.to_version, r.via_used, r.bytes_fetched, r.applied.written, r.applied.removed, r.applied.kept
        );
    }
    if let Some(backup) = &r.backup {
        let _ = writeln!(t, "Saves copied to {}", backup.path.display());
    }
    if let Some(error) = &r.backup_error {
        let _ = writeln!(t, "Warning: {error}");
    }
    if !r.applied.foreign.is_empty() {
        let _ = writeln!(t, "Kept {} files that are not part of the release.", r.applied.foreign.len());
    }
    t
}

pub fn play(r: &PlayReport, plan_only: bool) -> String {
    let mut t = String::new();
    match (r.pid, plan_only) {
        (Some(pid), _) => {
            let log = r.log_path.as_ref().map_or(String::new(), |p| format!(", log {}", p.display()));
            let _ = writeln!(t, "Started the game (pid {pid}{log}).");
        }
        (None, _) => {
            let _ = writeln!(t, "Plan only, nothing was started.");
            t.push_str(&command_details(&r.command));
        }
    }
    for warning in &r.warnings {
        let _ = writeln!(t, "Warning: {}", warning.message);
    }
    t
}

fn command_details(c: &LaunchCommand) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "program: {}", c.program.display());
    let _ = writeln!(t, "cwd: {}", c.cwd.display());
    for arg in redact_launch_args(&c.args) {
        let _ = writeln!(t, "arg: {arg}");
    }
    for (key, value) in &c.env_set {
        let _ = writeln!(t, "env: {key}={value}");
    }
    for key in &c.env_remove {
        let _ = writeln!(t, "env removed: {key}");
    }
    t
}

/// One copy-pasteable shell line: `cd CWD && env -u X K=V PROGRAM ARGS`.
pub fn shell_command(c: &LaunchCommand) -> String {
    let mut line = format!("cd {} && env", quote(&c.cwd.to_string_lossy()));
    for key in &c.env_remove {
        let _ = write!(line, " -u {}", quote(key));
    }
    for (key, value) in &c.env_set {
        let _ = write!(line, " {}={}", quote(key), quote(value));
    }
    let _ = write!(line, " {}", quote(&c.program.to_string_lossy()));
    for arg in &c.args {
        let _ = write!(line, " {}", quote(arg));
    }
    line
}

fn quote(text: &str) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

pub fn verify(r: &VerifyReport) -> String {
    let build = r.data_build.map_or("unknown".to_string(), |b| b.to_string());
    format!("Game data read successfully: build {build}, loaded in {} ms.", r.load_ms)
}

pub fn cleanup(r: &CleanupReport) -> String {
    format!("Removed {} entries, kept {}.", r.removed.len(), r.kept.len())
}

pub fn self_update(r: &SelfUpdateReport) -> String {
    r.message.clone()
}

pub fn saves(copies: &[SaveCopy]) -> String {
    if copies.is_empty() {
        return "No save copies.".to_string();
    }
    copies
        .iter()
        .map(|c| format!("{}  ({} files, {} bytes)", c.name, c.file_count, c.total_bytes))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn prefix(r: &PrefixReport) -> String {
    r.message.clone()
}

pub fn manifest_check(r: &VerifyManifestReport) -> String {
    if r.is_ok() {
        let test = if r.complete { "" } else { " (test package)" };
        return format!("ok: {} {}{test}, {} files, {} bytes", r.product, r.version, r.file_count, r.total_size);
    }
    let mut t = format!("{} problems in {} {}:\n", r.problems.len(), r.product, r.version);
    for problem in &r.problems {
        let _ = writeln!(t, "  {problem}");
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::types::SignInInfo;

    fn base_status() -> Status {
        Status {
            launcher_version: "0.1.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/".into(),
            channel: "stable".into(),
            install_dir: "/opt/example/inst".into(),
            installed_version: None,
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: None,
            d2r_error: None,
            sign_in: None,
            game_running: false,
        }
    }

    fn sign_in(verdict: SignInVerdict, message: &str) -> Option<SignInInfo> {
        Some(SignInInfo { verdict, account_ts: None, age_days: None, message: message.into() })
    }

    #[test]
    fn valid_sign_in_renders_as_verified_d2r_ownership() {
        let s = Status { sign_in: sign_in(SignInVerdict::Valid, "signed in 2 days ago"), ..base_status() };
        assert!(status(&s).contains("D2R ownership: verified (signed in 2 days ago)"));
    }

    #[test]
    fn missing_sign_in_renders_as_missing_d2r_ownership() {
        let s = Status { sign_in: sign_in(SignInVerdict::Missing, "no cookie"), ..base_status() };
        let text = status(&s);
        assert!(text.contains("D2R ownership: missing (no cookie)") && !text.contains("Battle.net sign-in"), "{text}");
    }

    #[test]
    fn rejected_d2r_folder_renders_the_refusal_reason() {
        let s = Status { d2r_error: Some("/x is not a Diablo II: Resurrected folder".into()), ..base_status() };
        assert!(status(&s).contains("Diablo II: Resurrected: invalid (/x is not a Diablo II: Resurrected folder)"));
        assert!(status(&base_status()).contains("Diablo II: Resurrected: not found"));
    }
}
