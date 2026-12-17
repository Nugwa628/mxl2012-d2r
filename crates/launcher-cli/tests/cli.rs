//! The command line against a `file://` site, a fake D2R folder and fake runners; exit codes and JSON are checked.

#![cfg(unix)]

#[path = "support/site.rs"]
mod site;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use site::*;

const BIN: &str = env!("CARGO_BIN_EXE_d2r-mod-launcher-cli");

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", self.stdout))
    }
}

struct Fx {
    s: Scratch,
    site: Site,
    d2r: PathBuf,
    prefix: PathBuf,
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let s = Scratch::new(tag);
        let site = Site::new(s.path("site"));
        let (prefix, d2r) = fake_d2r(&s.root);
        brand_file(&s.root);
        fs::create_dir_all(s.path("home")).unwrap();
        Fx { s, site, d2r, prefix }
    }

    fn inst(&self) -> PathBuf {
        self.s.path("inst")
    }

    fn data(&self) -> PathBuf {
        self.s.path("data")
    }

    fn client(&self, rel: &str) -> PathBuf {
        self.inst().join(rel)
    }

    fn globals(&self) -> Vec<String> {
        let path = |p: PathBuf| p.to_string_lossy().into_owned();
        vec![
            "--brand".into(),
            path(self.s.path("brand.json")),
            "--data-dir".into(),
            path(self.data()),
            "--install-dir".into(),
            path(self.inst()),
            "--site".into(),
            self.site.url(),
            "--channel".into(),
            CHANNEL.into(),
            "--game-dir".into(),
            path(self.d2r.clone()),
            "--prefix".into(),
            path(self.prefix.clone()),
            "--runner".into(),
            "wine=/bin/true".into(),
        ]
    }

    /// The program with a clean environment so no detection reads the real home folder.
    fn command(&self) -> Command {
        let mut command = Command::new(BIN);
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.s.path("home"))
            .env("XDG_DATA_HOME", self.s.path("xdg"));
        command
    }

    fn run_in(&self, mut command: Command, args: &[&str]) -> Out {
        let output = command.args(self.globals()).args(args).output().unwrap();
        Out {
            code: output.status.code().expect("the program was not killed by a signal"),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn cli(&self, args: &[&str]) -> Out {
        self.run_in(self.command(), args)
    }

    fn ok(&self, args: &[&str]) -> Out {
        let out = self.cli(args);
        assert_eq!(out.code, 0, "{args:?}\nstdout: {}\nstderr: {}", out.stdout, out.stderr);
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        self.ok(&all).json()
    }
}

fn assert_files(fx: &Fx, release: &Release) {
    for (path, bytes) in &release.files {
        assert_eq!(&fs::read(fx.client(path)).unwrap(), bytes, "{path}");
    }
}

#[test]
fn version_prints_the_brand_and_json() {
    let fx = Fx::new("version");
    let out = fx.ok(&["version"]);
    assert!(out.stdout.starts_with("Example Mod Launcher 0.1.0"), "{}", out.stdout);
    let json = fx.json(&["version"]);
    assert_eq!(json["product_id"], PRODUCT);
    assert_eq!(json["launcher_version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn check_manifest_needs_no_data_folder_and_reports_problems() {
    let fx = Fx::new("check-manifest");
    fx.site.publish(CHANNEL, &Release::new("0.0.1"));
    let manifest = fx.site.dir.join("releases/0.0.1/release-manifest.json");
    let manifest = manifest.to_str().unwrap();
    let brand = fx.s.path("brand.json");
    let run = |args: &[&str]| {
        let output = fx.command().args(["--brand", brand.to_str().unwrap()]).args(args).output().unwrap();
        (output.status.code().unwrap(), String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let (code, stdout) = run(&["check-manifest", manifest]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.starts_with("ok: example-mod 0.0.1"), "{stdout}");
    let (code, stdout) = run(&["--json", "check-manifest", manifest]);
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!((code, json["problems"].as_array().unwrap().len(), json["file_count"].as_u64()), (0, 0, Some(4)));
    assert!(!fx.s.path("xdg").exists() && !fx.data().exists(), "no data folder or lock is created");

    let broken = fx.s.path("broken.json");
    let text = fs::read_to_string(manifest).unwrap().replace("\"fileCount\": 4", "\"fileCount\": 9");
    fs::write(&broken, text).unwrap();
    let (code, stdout) = run(&["check-manifest", broken.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(stdout.contains("fileCount 9"), "{stdout}");
    let (code, _) = run(&["check-manifest", "/nonexistent/manifest.json"]);
    assert_eq!(code, 1);
}

#[test]
fn usage_errors_exit_2_and_help_exits_0() {
    let fx = Fx::new("usage");
    for args in [
        vec!["frobnicate"],
        vec![],
        vec!["play", "--dry-run", "--print-command"],
        vec!["install", "--via", "zip"],
        vec!["prefix", "bootstrap", "--copy-data"],
        vec!["saves", "restore"],
    ] {
        let out = fx.run_in(fx.command(), &args);
        assert_eq!(out.code, 2, "{args:?}: {}", out.stderr);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{args:?}");
    }
    let out = fx.command().args(["--runner", "bogus", "version"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = fx.command().arg("--help").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("--install-dir") && help.contains("self-update") && !help.contains("check-manifest"), "{help}");
}

#[test]
fn install_update_repair_uninstall_lifecycle_over_objects() {
    let fx = Fx::new("lifecycle");
    let v1 = Release::new("0.0.1");
    fx.site.publish(CHANNEL, &v1);

    let status = fx.json(&["status", "--offline"]);
    assert_eq!(status["installed_version"], Value::Null);
    assert_eq!(status["foreign_install"], false);
    assert_eq!(status["d2r"]["path"], fx.d2r.to_str().unwrap());
    assert_eq!(status["available"], Value::Null);

    let online = fx.json(&["status"]);
    assert_eq!(online["available"]["version"], "0.0.1");

    let report = fx.json(&["install", "--via", "objects"]);
    assert_eq!((report["to_version"].as_str(), report["via_used"].as_str()), (Some("0.0.1"), Some("objects")));
    assert_eq!(report["up_to_date"], false);
    assert_files(&fx, &v1);
    assert_eq!(fx.json(&["status", "--offline"])["installed_version"], "0.0.1");

    let human = fx.ok(&["update"]);
    assert!(human.stdout.contains("Already up to date (0.0.1)"), "{}", human.stdout);
    assert_eq!(fx.json(&["update"])["up_to_date"], true);

    write_file(&fx.client("client/d2r-saves/A.d2s"), b"character");
    write_file(&fx.client("client/mods/mods-state.json"), b"{}");
    let v2 = Release::new("0.0.2")
        .with("client/d2-server.exe", payload("server v2", 5500))
        .with("client/mods/example-mod/data/b.txt", payload("b", 700))
        .without("client/mods/example-mod/data/a.txt");
    fx.site.publish(CHANNEL, &v2);
    let report = fx.json(&["update"]);
    assert_eq!((report["from_version"].as_str(), report["to_version"].as_str()), (Some("0.0.1"), Some("0.0.2")));
    assert_eq!(report["applied"]["removed"], 1);
    assert!(report["backup"]["name"].as_str().unwrap().ends_with("0.0.1 to 0.0.2"));
    assert_files(&fx, &v2);
    assert!(!fx.client("client/mods/example-mod/data/a.txt").exists());

    let victim = fx.client("client/d2r-client.exe");
    let mut damaged = fs::read(&victim).unwrap();
    damaged[3] ^= 0x55;
    fs::write(&victim, damaged).unwrap();
    let report = fx.json(&["repair"]);
    assert_eq!((report["mode"].as_str(), report["applied"]["written"].as_u64()), (Some("repair"), Some(1)));
    assert_files(&fx, &v2);

    let out = fx.ok(&["uninstall"]);
    assert!(out.stdout.contains("saves were kept"), "{}", out.stdout);
    assert_eq!(fs::read(fx.client("client/d2r-saves/A.d2s")).unwrap(), b"character");
    assert_eq!(fs::read(fx.client("client/mods/mods-state.json")).unwrap(), b"{}");
    assert!(!victim.exists() && !fx.inst().join(".launcher-install.json").exists());
    assert_eq!(fx.cli(&["uninstall"]).code, 3, "a second uninstall is refused");

    let out = fx.ok(&["cleanup"]);
    assert!(out.stdout.starts_with("Removed"), "{}", out.stdout);
    assert!(fx.data().join("save-copies").is_dir());
}

#[test]
fn seven_z_and_auto_transports() {
    let fx = Fx::new("transports");
    let good = Release::new("0.0.1").archive(ArchiveKind::Garbage);
    fx.site.publish(CHANNEL, &good);
    assert_ne!(fx.cli(&["install", "--via", "7z"]).code, 0);
    assert!(!fx.client("client/d2r-client.exe").exists());
    let out = fx.ok(&["--json", "install", "--via", "auto"]);
    assert_eq!(out.json()["via_used"], "objects");
    assert!(out.stderr.contains("falling back to objects"), "{}", out.stderr);
    assert_files(&fx, &good);

    if !sevenzip_available() {
        eprintln!("skipped the real 7z part: no 7z binary");
        return;
    }
    let fx = Fx::new("transports-7z");
    let real = Release::new("0.0.1").archive(ArchiveKind::Real7z);
    fx.site.publish(CHANNEL, &real);
    assert_eq!(fx.json(&["install", "--via", "7z"])["via_used"], "7z");
    assert_files(&fx, &real);
    fx.ok(&["clean-cache"]);
    assert!(!fx.data().join("download").exists());
}

#[test]
fn refusals_exit_3_and_failures_exit_1() {
    let fx = Fx::new("exit-codes");
    fx.site.publish(CHANNEL, &Release::new("0.0.1"));
    write_file(&fx.client("client/user.txt"), b"theirs");
    let out = fx.cli(&["install"]);
    assert_eq!(out.code, 3, "{}", out.stderr);
    assert!(out.stderr.contains("refused"), "{}", out.stderr);
    assert!(!fx.client("client/d2r-client.exe").exists());
    let out = fx.cli(&["--json", "install"]);
    let json = out.json();
    assert_eq!((out.code, json["ok"].clone(), json["exit_code"].clone()), (3, Value::Bool(false), 3.into()));
    assert!(out.stderr.is_empty(), "a JSON error goes to stdout");

    let report = fx.json(&["install", "--replace"]);
    assert_eq!(report["applied"]["foreign"][0], "client/user.txt");
    assert_eq!(fs::read(fx.client("client/user.txt")).unwrap(), b"theirs");

    let site = [("--site", "/nonexistent/site")];
    let out = fx.cli_with(&[], &site, &["update"]);
    assert_eq!(out.code, 1, "{}", out.stderr);
    let offline = fx.cli_with(&[], &site, &["--json", "status"]);
    assert_eq!(offline.code, 0);
    assert!(offline.json()["offline_reason"].is_string() && offline.json()["available"].is_null());
}

#[test]
fn play_print_command_shows_the_wine_command_and_starts_nothing() {
    let fx = Fx::new("play");
    let blocked = fx.cli(&["play", "--print-command"]);
    assert_eq!(blocked.code, 3, "not installed: {}", blocked.stderr);
    fx.site.publish(CHANNEL, &Release::new("0.0.1").shared_stash());
    fx.ok(&["install"]);
    write_file(&fx.client("client/d2r-saves/A.d2s"), b"x");

    let out = fx.ok(&["play", "--print-command"]);
    let line = out.stdout.trim();
    assert_eq!(line.lines().count(), 1, "{line}");
    let client_dir = fx.client("client");
    assert!(line.starts_with(&format!("cd {} && env", client_dir.display())), "{line}");
    for needle in ["-u D2R_NO_MODS", "WINEPREFIX=", "D2R_GAME=", "D2R_STABLE_PATH=0", " /bin/true ", "--d2r --shared-stash --mods-dir", "Z:"] {
        assert!(line.contains(needle), "{needle} missing in {line}");
    }
    assert!(line.contains(&fx.inst().join("client/d2r-client.exe").display().to_string()));

    let json = fx.json(&["play", "--print-command"]);
    assert_eq!(json["program"], "/bin/true");
    assert_eq!(json["cwd"], client_dir.to_str().unwrap());
    assert!(json["args"].as_array().unwrap().iter().any(|a| a == "--shared-stash"));
    assert!(json["env_set"].as_array().unwrap().iter().any(|p| p[0] == "WINEPREFIX"));
    assert!(json["env_remove"].as_array().unwrap().iter().any(|k| k == "D2R_NO_MODS"));

    let dry = fx.json(&["play", "--dry-run"]);
    assert!(dry["pid"].is_null() && dry["log_path"].is_null());
    let human = fx.ok(&["play", "--dry-run"]);
    assert!(human.stdout.contains("Plan only, nothing was started.") && human.stdout.contains("program: /bin/true"));
    assert!(!fx.data().join("logs").exists(), "no log is allocated for a plan");
    assert!(fx.json(&["saves", "list"]).as_array().unwrap().iter().all(|c| c["kind"] != "play"));

    let started = fx.json(&["play"]);
    assert!(started["pid"].is_u64() && fx.data().join("logs").is_dir());
    assert!(fx.json(&["saves", "list"]).as_array().unwrap().iter().any(|c| c["kind"] == "play"));
}

#[test]
fn saves_list_backup_and_restore() {
    let fx = Fx::new("saves");
    fx.site.publish(CHANNEL, &Release::new("0.0.1"));
    fx.ok(&["install"]);
    assert!(fx.ok(&["saves", "list"]).stdout.contains("No save copies"));
    assert!(fx.ok(&["saves", "backup"]).stdout.contains("no saves"));
    let save = fx.client("client/d2r-saves/A.d2s");
    write_file(&save, b"one");
    let copy = fx.json(&["saves", "backup"])["backup"]["name"].as_str().unwrap().to_string();
    assert!(copy.ends_with("0.0.1 to manual"), "{copy}");
    fs::write(&save, b"two").unwrap();
    fx.ok(&["saves", "restore", &copy]);
    assert_eq!(fs::read(&save).unwrap(), b"one");
    let copies = fx.json(&["saves", "list"]);
    assert!(copies.as_array().unwrap().iter().any(|c| c["kind"] == "restore"));
    assert_eq!(fx.cli(&["saves", "restore", "20200101-000000 gone"]).code, 3);
}

#[test]
fn detect_lists_the_chosen_folder_and_runner_preflight() {
    let fx = Fx::new("detect");
    let json = fx.json(&["detect"]);
    assert_eq!(json["installs"][0]["path"], fx.d2r.to_str().unwrap());
    assert!(json["warnings"].is_array());
    let human = fx.ok(&["detect"]);
    assert!(human.stdout.contains("Diablo II: Resurrected:") && human.stdout.contains("Wine prefixes"));
}

#[test]
fn verify_data_speaks_the_serve_control_protocol_through_the_runner() {
    let fx = Fx::new("verify");
    fx.site.publish(CHANNEL, &Release::new("0.0.1"));
    let runner = fx.s.path("fake-wine");
    fs::write(
        &runner,
        "#!/bin/sh\necho 'umu-run: wrapper'\necho '{\"event\":\"ready\",\"data_build\":95032,\"load_ms\":42}'\nread l\necho '{\"event\":\"bye\"}'\n",
    )
    .unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
    let runner_arg = format!("wine={}", runner.display());
    let with_runner = |args: &[&str]| fx.cli_with(&[], &[("--runner", runner_arg.as_str())], args);
    let blocked = with_runner(&["verify-data"]);
    assert_eq!(blocked.code, 3, "{}", blocked.stderr);
    fx.ok(&["install"]);
    let json = with_runner(&["--json", "verify-data"]).json();
    assert_eq!((json["data_build"].as_u64(), json["load_ms"].as_u64()), (Some(95032), Some(42)));
    assert_eq!(json["wrapper_lines"][0], "umu-run: wrapper");
    let human = with_runner(&["verify-data"]);
    assert_eq!(human.code, 0, "{}", human.stderr);
    assert!(human.stdout.contains("build 95032") && human.stdout.contains("42 ms"), "{}", human.stdout);
    let failing = fx.cli(&["verify-data"]);
    assert_eq!(failing.code, 1, "/bin/true never says ready: {}", failing.stderr);
}

#[test]
fn prefix_bootstrap_and_battlenet_installer() {
    let fx = Fx::new("prefix");
    let new_prefix = fx.s.path("new-pfx");
    let mut command = fx.command();
    command.env("LAUNCHER_PREFIX_LAYOUT_ONLY", "1");
    let new_prefix_arg = new_prefix.to_str().unwrap();
    let out = {
        let output = command
            .args(["--json", "--brand"])
            .arg(fx.s.path("brand.json"))
            .arg("--data-dir")
            .arg(fx.data())
            .args(["--prefix", new_prefix_arg, "prefix", "bootstrap", "--existing-d2r"])
            .arg(&fx.d2r)
            .output()
            .unwrap();
        (output.status.code().unwrap(), String::from_utf8_lossy(&output.stdout).into_owned())
    };
    assert_eq!(out.0, 0, "{}", out.1);
    let json: Value = serde_json::from_str(&out.1).unwrap();
    assert_eq!(json["layout_only"], true);
    assert_eq!(json["prefix"], new_prefix_arg);
    let linked = PathBuf::from(json["d2r_dir"].as_str().unwrap());
    assert!(linked.join("D2R.exe").is_file(), "{}", linked.display());

    // the new prefix and folder are remembered
    let status = fx.cli_without_game(&["--json", "status", "--offline"]);
    assert_eq!(status.json()["d2r"]["path"], linked.to_str().unwrap());

    let installer = fx.s.path("Battle.net-Setup.exe");
    fs::write(&installer, b"stub").unwrap();
    let started = fx.json(&["prefix", "battlenet-installer", installer.to_str().unwrap()]);
    assert!(started["pid"].is_u64());
    assert_eq!(fx.cli(&["prefix", "battlenet-installer", "/nonexistent/setup.exe"]).code, 2);
}

#[test]
fn desktop_entry_is_written_below_xdg_data_home() {
    let fx = Fx::new("desktop");
    let icon = fx.s.path("icon.png");
    fs::write(&icon, b"png").unwrap();
    let out = fx.ok(&["desktop-entry", "--exe", "/bin/true", "--icon", icon.to_str().unwrap()]);
    let path = fx.s.path("xdg/applications/example-mod-launcher.desktop");
    assert!(out.stdout.contains(path.to_str().unwrap()), "{}", out.stdout);
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains("Name=Example Mod Launcher") && text.contains("Exec=/bin/true"), "{text}");
    assert!(text.contains(&format!("Icon={}", icon.display())), "{text}");
}

#[test]
fn run_with_captures_output_and_returns_the_exit_code() {
    let fx = Fx::new("run-with");
    let argv = |extra: &[&str]| {
        let mut all = vec!["d2r-mod-launcher-cli".to_string(), "--brand".to_string(), fx.s.path("brand.json").display().to_string()];
        all.extend(extra.iter().map(|s| s.to_string()));
        all
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(launcher_cli::run_with(&argv(&["--json", "version"]), &mut out, &mut err), 0);
    let json: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["display_name"], "Example Mod");
    assert!(err.is_empty());

    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(launcher_cli::run_with(&argv(&["nonsense"]), &mut out, &mut err), 2);
    assert!(out.is_empty() && !err.is_empty());
}

impl Fx {
    /// `cli` with some global options removed and others replaced, so a test can override one default.
    fn cli_with(&self, drop: &[&str], replace: &[(&str, &str)], args: &[&str]) -> Out {
        let globals = self.globals();
        let mut keep: Vec<String> = Vec::new();
        for pair in globals.chunks(2) {
            if !drop.contains(&pair[0].as_str()) && !replace.iter().any(|(k, _)| *k == pair[0]) {
                keep.extend(pair.iter().cloned());
            }
        }
        for (key, value) in replace {
            keep.push((*key).to_string());
            keep.push((*value).to_string());
        }
        let output = self.command().args(keep).args(args).output().unwrap();
        Out {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn cli_without_game(&self, args: &[&str]) -> Out {
        self.cli_with(&["--game-dir", "--prefix"], &[], args)
    }
}
