use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const SLOTS: [(&str, &str, &str); 5] = [
    ("backgroundPng", "background_png", "background.png"),
    ("panelPng", "panel_png", "panel.png"),
    ("titleFont", "title_font", "title_font.bin"),
    ("bodyFont", "body_font", "body_font.bin"),
    ("iconIco", "icon_ico", "icon.ico"),
];

const DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn is_safe_segment(s: &str) -> bool {
    if s.is_empty() || s == "." || s == ".." || s.ends_with('.') || s.ends_with(' ') {
        return false;
    }
    if s.chars().any(|c| c.is_control() || "/\\<>:\"|?*".contains(c)) {
        return false;
    }
    let stem = s.split('.').next().unwrap_or(s).to_ascii_lowercase();
    !DEVICE_NAMES.contains(&stem.as_str())
}

fn is_safe_rel_path(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('/') && !s.contains('\\') && s.split('/').all(is_safe_segment)
}

fn validate_rel_path(key: &str, rel: &str) {
    assert!(
        is_safe_rel_path(rel),
        "invalid relative asset path for assets.{key}: {rel:?}"
    );
}

fn main() {
    println!("cargo:rerun-if-env-changed=LAUNCHER_BRAND");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let brand_path = match env::var_os("LAUNCHER_BRAND") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => manifest_dir.join("../../brand.example.json"),
    };
    println!("cargo:rerun-if-changed={}", brand_path.display());

    let text = fs::read_to_string(&brand_path)
        .unwrap_or_else(|e| panic!("cannot read brand file {}: {e}", brand_path.display()));
    let root: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("cannot parse brand JSON {}: {e}", brand_path.display()));

    let product_id = root
        .get("productId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let assets_obj = match root.get("assets") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Object(obj)) => {
            for key in obj.keys() {
                if !SLOTS.iter().any(|(known, _, _)| known == key) {
                    panic!("unknown key in brand assets: assets.{key}");
                }
            }
            Some(obj)
        }
        Some(other) => {
            panic!("brand assets must be a JSON object or null, got {other}");
        }
    };
    let brand_dir = brand_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let assets_out_dir = out_dir.join("brand_assets");

    let mut fields = String::new();
    fields.push_str(&format!("    product_id: {product_id:?},\n"));

    for (json_key, rust_field, slot_filename) in SLOTS {
        let value = assets_obj.and_then(|obj| obj.get(json_key));
        match value {
            None | Some(serde_json::Value::Null) => {
                fields.push_str(&format!("    {rust_field}: None,\n"));
            }
            Some(serde_json::Value::String(rel)) => {
                validate_rel_path(json_key, rel);
                let resolved = brand_dir.join(rel);
                println!("cargo:rerun-if-changed={}", resolved.display());
                let bytes = fs::read(&resolved).unwrap_or_else(|e| {
                    panic!(
                        "cannot read assets.{json_key} at {}: {e}",
                        resolved.display()
                    )
                });
                fs::create_dir_all(&assets_out_dir).unwrap_or_else(|e| {
                    panic!("cannot create {}: {e}", assets_out_dir.display())
                });
                let dest = assets_out_dir.join(slot_filename);
                fs::write(&dest, &bytes)
                    .unwrap_or_else(|e| panic!("cannot write {}: {e}", dest.display()));
                fields.push_str(&format!(
                    "    {rust_field}: Some(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/brand_assets/{slot_filename}\"))),\n"
                ));
            }
            Some(other) => {
                panic!("assets.{json_key} must be a string or null, got {other}");
            }
        }
    }

    let generated = format!(
        "#[derive(Debug, Clone, Copy, Default)]\n\
         pub struct EmbeddedBrandAssets {{\n\
             pub product_id: &'static str,\n\
             pub background_png: Option<&'static [u8]>,\n\
             pub panel_png: Option<&'static [u8]>,\n\
             pub title_font: Option<&'static [u8]>,\n\
             pub body_font: Option<&'static [u8]>,\n\
             pub icon_ico: Option<&'static [u8]>,\n\
         }}\n\n\
         pub const EMBEDDED_BRAND_ASSETS: EmbeddedBrandAssets = EmbeddedBrandAssets {{\n\
         {fields}\
         }};\n"
    );

    let out_rs = out_dir.join("embedded_brand_assets.rs");
    fs::write(&out_rs, generated)
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", out_rs.display()));
}
