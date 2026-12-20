//! The optional online realm: brand schema and validation, client argument construction and settings state.

use std::path::Path;

use launcher_core::auth::LoginAuthArgs;
use launcher_core::brand::{Brand, BrandRealm, MAX_SPKI_PINS};
use launcher_core::error::Error;
use launcher_core::launch::{
    check_realm_files, client_args_online, client_args_with_auth, client_scrub_env, ClientPaths, LaunchOptions, REALM_SCRUB_ENV,
    SCRUB_ENV,
};
use launcher_core::state::{load_state, save_state};
use launcher_core::types::{LauncherState, PlayMode};
use serde_json::{json, Value};

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");
const PIN_A: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const PIN_B: &str = "4444444444444444444444444444444444444444444444444444444444444444";

fn brand_json(edit: impl FnOnce(&mut Value)) -> Value {
    let mut value: Value = serde_json::from_str(BRAND_EXAMPLE).unwrap();
    edit(&mut value);
    value
}

fn parse(value: &Value) -> Result<Brand, Error> {
    Brand::from_str(&value.to_string())
}

fn with_realm(realm: Value) -> Value {
    brand_json(|v| v["realm"] = realm)
}

fn brand_error(value: &Value) -> String {
    match parse(value) {
        Err(Error::Brand(message)) => message,
        other => panic!("expected a brand error, got {other:?}"),
    }
}

fn paths() -> ClientPaths {
    ClientPaths {
        client_exe: "/opt/example/client/d2r-client".into(),
        server_exe: "/opt/example/client/d2-server".into(),
        mods_dir: "/opt/example/client/mods".into(),
        d2r_dir: "/opt/example/d2r".into(),
    }
}

fn realm(edit: impl FnOnce(&mut Value)) -> BrandRealm {
    let mut value = json!({ "host": "realm.example.invalid" });
    edit(&mut value);
    serde_json::from_value(value).unwrap()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

// ---------------------------------------------------------------- brand schema

#[test]
fn the_example_brand_declares_an_offline_default_realm() {
    let brand = Brand::from_str(BRAND_EXAMPLE).unwrap();
    let realm = brand.realm.as_ref().unwrap();
    assert_eq!(realm.display_name(), "Example Realm");
    assert_eq!(realm.server(), "realm.example.invalid:6112");
    assert!(realm.rust_gateway && realm.d2r && realm.quic_only);
    assert_eq!(realm.ca_cert.as_deref(), Some("client/realm/realm-ca.pem"));
    assert_eq!(realm.spki_pins, [PIN_A]);
    assert_eq!(realm.default_mode, PlayMode::Offline);
    assert_eq!(brand.play_mode(None), PlayMode::Offline);
}

#[test]
fn a_brand_without_realm_parses_unchanged_and_stays_offline() {
    let value = brand_json(|v| {
        v.as_object_mut().unwrap().remove("realm");
    });
    let brand = parse(&value).unwrap();
    assert_eq!(brand.realm, None);
    assert_eq!(brand.play_mode(None), PlayMode::Offline);
    assert_eq!(brand.play_mode(Some(PlayMode::Online)), PlayMode::Offline, "a saved online choice is ignored without a realm");
    assert!(serde_json::to_value(&brand).unwrap().get("realm").is_none(), "no realm key is written for a brand without one");
}

#[test]
fn a_minimal_realm_takes_safe_defaults() {
    let brand = parse(&with_realm(json!({ "host": "realm.example.invalid" }))).unwrap();
    let realm = brand.realm.unwrap();
    assert_eq!(realm.display_name(), "realm.example.invalid");
    assert_eq!(realm.server(), "realm.example.invalid");
    assert!(realm.rust_gateway && realm.d2r && !realm.quic_only);
    assert_eq!((realm.ca_cert, realm.spki_pins, realm.default_mode), (None, vec![], PlayMode::Offline));
}

#[test]
fn the_brand_realm_round_trips() {
    let brand = Brand::from_str(BRAND_EXAMPLE).unwrap();
    let again = Brand::from_str(&serde_json::to_string(&brand).unwrap()).unwrap();
    assert_eq!(brand, again);
}

#[test]
fn the_saved_choice_beats_the_realm_default() {
    let online = parse(&with_realm(json!({ "host": "realm.example.invalid", "defaultMode": "online" }))).unwrap();
    assert_eq!(online.play_mode(None), PlayMode::Online);
    assert_eq!(online.play_mode(Some(PlayMode::Offline)), PlayMode::Offline);
    let offline = Brand::from_str(BRAND_EXAMPLE).unwrap();
    assert_eq!(offline.play_mode(Some(PlayMode::Online)), PlayMode::Online);
}

#[test]
fn realm_hosts_must_be_bare_dns_names_or_ipv4() {
    for host in ["realm.example.invalid", "a", "Realm-1.Example.invalid", "203.0.113.7", "xn--bcher-kva.example"] {
        parse(&with_realm(json!({ "host": host }))).unwrap_or_else(|e| panic!("{host}: {e}"));
    }
    let too_long_label = "a".repeat(64);
    let too_long_host = format!("{}.invalid", vec!["a".repeat(60); 5].join("."));
    for host in [
        "",
        " ",
        "realm.example.invalid:6112",
        "https://realm.example.invalid",
        "realm.example.invalid/path",
        "realm_example.invalid",
        "-realm.invalid",
        "realm-.invalid",
        "realm..invalid",
        ".realm.invalid",
        "realm.invalid.",
        "realm example",
        "[::1]",
        "::1",
        "999.1.1.1",
        "1.2.3",
        "--server",
        &too_long_label,
        &too_long_host,
    ] {
        let message = brand_error(&with_realm(json!({ "host": host })));
        assert!(message.contains("realm.host"), "{host:?}: {message}");
    }
}

#[test]
fn realm_ports_must_fit_u16_and_not_be_zero() {
    for port in [1, 6112, 65535] {
        assert!(parse(&with_realm(json!({ "host": "realm.example.invalid", "port": port }))).is_ok());
    }
    assert!(brand_error(&with_realm(json!({ "host": "realm.example.invalid", "port": 0 }))).contains("realm.port"));
    for bad in [json!(65536), json!(-1), json!("6112"), json!(1.5)] {
        assert!(matches!(parse(&with_realm(json!({ "host": "realm.example.invalid", "port": bad }))), Err(Error::Brand(_))), "{bad}");
    }
}

#[test]
fn realm_ca_cert_is_a_confined_relative_certificate_path() {
    let quic = |ca: &str| json!({ "host": "realm.example.invalid", "quicOnly": true, "caCert": ca });
    for good in ["realm-ca.pem", "client/realm/realm-ca.pem", "client/CA.CRT"] {
        parse(&with_realm(quic(good))).unwrap_or_else(|e| panic!("{good}: {e}"));
    }
    for bad in [
        "",
        "/etc/realm-ca.pem",
        "../realm-ca.pem",
        "client/../../realm-ca.pem",
        "client/./realm-ca.pem",
        "client//realm-ca.pem",
        r"client\realm-ca.pem",
        "C:/realm-ca.pem",
        "c:realm-ca.pem",
        "client/",
        "client/realm-ca.txt",
        "client/realm-ca",
        "client/con.pem",
        "client/realm ca.pem ",
        "client/realm-ca.pem.",
    ] {
        let message = brand_error(&with_realm(quic(bad)));
        assert!(message.contains("realm.caCert"), "{bad:?}: {message}");
    }
}

#[test]
fn realm_spki_pins_are_unique_lower_case_sha256_hex() {
    let pins = |list: Value| json!({ "host": "realm.example.invalid", "quicOnly": true, "caCert": "ca.pem", "spkiPins": list });
    parse(&with_realm(pins(json!([PIN_A, PIN_B])))).unwrap();
    for bad in [
        json!([""]),
        json!(["abcd"]),
        json!([PIN_A.to_uppercase().replace('3', "A")]),
        json!([format!("{PIN_A}0")]),
        json!([&PIN_A[..63]]),
        json!(["z".repeat(64)]),
        json!([format!("sha256/{PIN_A}")]),
        json!([PIN_A, PIN_A]),
        json!([1, 2]),
    ] {
        assert!(matches!(parse(&with_realm(pins(bad.clone()))), Err(Error::Brand(_))), "{bad}");
    }
    let many: Vec<String> = (0..=MAX_SPKI_PINS).map(|i| format!("{i:064x}")).collect();
    assert!(brand_error(&with_realm(pins(json!(many)))).contains("at most"));
    let max: Vec<String> = (0..MAX_SPKI_PINS).map(|i| format!("{i:064x}")).collect();
    parse(&with_realm(pins(json!(max)))).unwrap();
}

#[test]
fn quic_only_needs_a_ca_and_trust_needs_quic_only() {
    let message = brand_error(&with_realm(json!({ "host": "realm.example.invalid", "quicOnly": true })));
    assert!(message.contains("quicOnly requires realm.caCert"), "{message}");
    let message = brand_error(&with_realm(json!({ "host": "realm.example.invalid", "quicOnly": true, "spkiPins": [PIN_A] })));
    assert!(message.contains("quicOnly requires realm.caCert"), "pins alone are no trust root: {message}");
    for trust in [json!({ "caCert": "ca.pem" }), json!({ "spkiPins": [PIN_A] })] {
        let mut realm = json!({ "host": "realm.example.invalid" });
        realm.as_object_mut().unwrap().extend(trust.as_object().unwrap().clone());
        let message = brand_error(&with_realm(realm));
        assert!(message.contains("only apply with realm.quicOnly"), "{message}");
    }
}

#[test]
fn d2r_rules_need_the_rust_gateway() {
    let message = brand_error(&with_realm(json!({ "host": "realm.example.invalid", "d2r": true, "rustGateway": false })));
    assert!(message.contains("realm.d2r requires realm.rustGateway"), "{message}");
    parse(&with_realm(json!({ "host": "realm.example.invalid", "d2r": false, "rustGateway": false }))).unwrap();
    parse(&with_realm(json!({ "host": "realm.example.invalid", "d2r": false, "rustGateway": true }))).unwrap();
}

#[test]
fn realm_rejects_unknown_fields_missing_host_and_bad_values() {
    for realm in [
        json!({ "host": "realm.example.invalid", "token": "x" }),
        json!({ "name": "No Host" }),
        json!({ "host": "realm.example.invalid", "defaultMode": "auto" }),
        json!({ "host": "realm.example.invalid", "name": "bad\nname" }),
        json!({ "host": "realm.example.invalid", "quicOnly": "yes" }),
        json!("realm.example.invalid"),
    ] {
        assert!(matches!(parse(&with_realm(realm.clone())), Err(Error::Brand(_))), "{realm}");
    }
}

// ---------------------------------------------------------------- client arguments

#[test]
fn offline_args_are_unchanged_by_the_realm_support() {
    let args = client_args_with_auth(&paths(), &LaunchOptions { shared_stash: true }, &LoginAuthArgs::default());
    assert_eq!(
        args,
        strings(&[
            "--d2r",
            "--shared-stash",
            "--mods-dir",
            "/opt/example/client/mods",
            "realm",
            "--server-exe",
            "/opt/example/client/d2-server",
            "--server-data",
            "d2r",
            "--server-data-dir",
            "/opt/example/d2r",
        ])
    );
}

#[test]
fn online_quic_args_match_the_client_contract() {
    let realm = Brand::from_str(BRAND_EXAMPLE).unwrap().realm.unwrap();
    let auth = LoginAuthArgs {
        cookie_path: Some("/opt/example/cookie.bin".into()),
        machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
        volume_serial: Some("1234ABCD".into()),
    };
    let args = client_args_online(&paths(), &LaunchOptions { shared_stash: true }, &auth, &realm, Some("/opt/example/client/realm/realm-ca.pem")).unwrap();
    assert_eq!(
        args,
        strings(&[
            "--rust-gateway",
            "--d2r",
            "--shared-stash",
            "--cookie-path",
            "/opt/example/cookie.bin",
            "--machine-guid",
            "00112233-4455-6677-8899-aabbccddeeff",
            "--volume-serial",
            "1234ABCD",
            "--quic-only",
            "--realm-ca-cert",
            "/opt/example/client/realm/realm-ca.pem",
            "--realm-spki-pin",
            PIN_A,
            "--mods-dir",
            "/opt/example/client/mods",
            "realm",
            "--server",
            "realm.example.invalid:6112",
        ])
    );
    for local in ["--server-exe", "--server-data", "--server-data-dir"] {
        assert!(!args.iter().any(|a| a == local), "{local} must not reach an online start");
    }
}

#[test]
fn online_tcp_args_carry_no_trust_flags() {
    let realm = realm(|_| {});
    let args = client_args_online(&paths(), &LaunchOptions::default(), &LoginAuthArgs::default(), &realm, None).unwrap();
    assert_eq!(
        args,
        strings(&["--rust-gateway", "--d2r", "--mods-dir", "/opt/example/client/mods", "realm", "--server", "realm.example.invalid"])
    );
}

#[test]
fn online_args_follow_the_rules_flags_of_the_realm() {
    let classic = realm(|v| {
        v["rustGateway"] = json!(false);
        v["d2r"] = json!(false);
        v["port"] = json!(6112);
    });
    let args = client_args_online(&paths(), &LaunchOptions { shared_stash: true }, &LoginAuthArgs::default(), &classic, None).unwrap();
    assert_eq!(args, strings(&["--mods-dir", "/opt/example/client/mods", "realm", "--server", "realm.example.invalid:6112"]));
    let gateway_only = realm(|v| v["d2r"] = json!(false));
    let args = client_args_online(&paths(), &LaunchOptions { shared_stash: true }, &LoginAuthArgs::default(), &gateway_only, None).unwrap();
    assert_eq!(args[0], "--rust-gateway");
    assert!(!args.iter().any(|a| a == "--d2r" || a == "--shared-stash"), "--shared-stash needs --d2r: {args:?}");
}

#[test]
fn several_pins_are_emitted_in_brand_order() {
    let realm = realm(|v| {
        v["quicOnly"] = json!(true);
        v["caCert"] = json!("ca.pem");
        v["spkiPins"] = json!([PIN_B, PIN_A]);
    });
    let args = client_args_online(&paths(), &LaunchOptions::default(), &LoginAuthArgs::default(), &realm, Some("/ca/ca.pem")).unwrap();
    let pins: Vec<&str> = args.windows(2).filter(|w| w[0] == "--realm-spki-pin").map(|w| w[1].as_str()).collect();
    assert_eq!(pins, [PIN_B, PIN_A]);
    assert_eq!(args.iter().filter(|a| *a == "--quic-only").count(), 1);
}

#[test]
fn a_resolved_ca_path_that_looks_like_a_flag_is_refused() {
    let realm = realm(|v| {
        v["quicOnly"] = json!(true);
        v["caCert"] = json!("ca.pem");
    });
    for bad in ["", "--server", "-x", "a\nb", "a\0b"] {
        let result = client_args_online(&paths(), &LaunchOptions::default(), &LoginAuthArgs::default(), &realm, Some(bad));
        assert!(matches!(result, Err(Error::Launch(_))), "{bad:?}");
    }
}

#[test]
fn online_starts_scrub_the_client_transport_environment() {
    assert_eq!(client_scrub_env(None), SCRUB_ENV);
    let online = client_scrub_env(Some(&realm(|_| {})));
    assert_eq!(online[..SCRUB_ENV.len()], *SCRUB_ENV);
    assert_eq!(online[SCRUB_ENV.len()..], *REALM_SCRUB_ENV);
    assert!(REALM_SCRUB_ENV.contains(&"D2R_REALM_TRANSPORT") && REALM_SCRUB_ENV.contains(&"D2R_REALM_CA_CERT"));
}

// ---------------------------------------------------------------- install files

#[test]
fn the_realm_ca_must_be_a_plain_file_inside_the_install() {
    let tmp = tempfile::tempdir().unwrap();
    let realm = Brand::from_str(BRAND_EXAMPLE).unwrap().realm.unwrap();
    let ca = tmp.path().join("client/realm/realm-ca.pem");
    let missing = check_realm_files(tmp.path(), &realm).unwrap_err();
    assert!(matches!(&missing, Error::Refused(m) if m.contains("client/realm/realm-ca.pem") && m.contains("Repair")), "{missing:?}");

    std::fs::create_dir_all(ca.parent().unwrap()).unwrap();
    std::fs::create_dir(&ca).unwrap();
    assert!(matches!(check_realm_files(tmp.path(), &realm), Err(Error::Refused(_))), "a folder is no certificate");
    std::fs::remove_dir(&ca).unwrap();

    std::fs::write(&ca, b"x").unwrap();
    check_realm_files(tmp.path(), &realm).unwrap();
    assert!(check_realm_files(tmp.path(), &self::realm(|_| {})).is_ok(), "no caCert, nothing to check");
}

#[cfg(unix)]
#[test]
fn a_linked_realm_ca_is_never_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let realm = Brand::from_str(BRAND_EXAMPLE).unwrap().realm.unwrap();
    let outside = tmp.path().join("outside.crt");
    std::fs::write(&outside, b"x").unwrap();
    let install = tmp.path().join("install");
    std::fs::create_dir_all(install.join("client/realm")).unwrap();
    symlink(&outside, install.join("client/realm/realm-ca.pem")).unwrap();
    assert!(matches!(check_realm_files(&install, &realm), Err(Error::Refused(m)) if m.contains("link")));

    std::fs::remove_file(install.join("client/realm/realm-ca.pem")).unwrap();
    std::fs::remove_dir(install.join("client/realm")).unwrap();
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("realm-ca.pem"), b"x").unwrap();
    symlink(&other, install.join("client/realm")).unwrap();
    assert!(matches!(check_realm_files(&install, &realm), Err(Error::Refused(m)) if m.contains("link")), "a linked folder is refused too");
}

// ---------------------------------------------------------------- persisted choice

#[test]
fn the_play_mode_is_saved_and_old_state_files_load_without_it() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(load_state(tmp.path()).unwrap().settings.play_mode, None);

    std::fs::write(tmp.path().join("launcher.json"), r#"{"settings":{"channel":"stable","futureKey":1},"keep":true}"#).unwrap();
    let state = load_state(tmp.path()).unwrap();
    assert_eq!(state.settings.play_mode, None);

    let mut state = LauncherState::default();
    save_state(tmp.path(), &state).unwrap();
    let text = std::fs::read_to_string(tmp.path().join("launcher.json")).unwrap();
    assert!(!text.contains("playMode"), "an unset choice is not written: {text}");

    state.settings.play_mode = Some(PlayMode::Online);
    save_state(tmp.path(), &state).unwrap();
    let text = std::fs::read_to_string(tmp.path().join("launcher.json")).unwrap();
    assert!(text.contains(r#""playMode": "online""#), "{text}");
    assert_eq!(load_state(tmp.path()).unwrap().settings.play_mode, Some(PlayMode::Online));
    assert!(Path::new(tmp.path()).join("launcher.json").is_file());
}

#[test]
fn play_modes_parse_and_print_lower_case() {
    assert_eq!("online".parse::<PlayMode>().unwrap(), PlayMode::Online);
    assert_eq!("offline".parse::<PlayMode>().unwrap(), PlayMode::Offline);
    for bad in ["", "Online", "auto", "on"] {
        assert!(matches!(bad.parse::<PlayMode>(), Err(Error::InvalidArgs(_))), "{bad:?}");
    }
    assert_eq!((PlayMode::Online.to_string(), PlayMode::default().to_string()), ("online".to_string(), "offline".to_string()));
}
