use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=LAUNCHER_BRAND");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let source = match env::var_os("LAUNCHER_BRAND") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => manifest_dir.join("../../brand.example.json"),
    };
    println!("cargo:rerun-if-changed={}", source.display());
    let text = fs::read_to_string(&source)
        .unwrap_or_else(|e| panic!("cannot read brand file {}: {e}", source.display()));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("embedded_brand.json");
    fs::write(&out, text).unwrap_or_else(|e| panic!("cannot write {}: {e}", out.display()));
}
