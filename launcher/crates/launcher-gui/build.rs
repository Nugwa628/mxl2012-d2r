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

    let mut icon_bytes: Option<Vec<u8>> = None;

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
                if json_key == "iconIco" {
                    icon_bytes = Some(bytes);
                }
                fields.push_str(&format!(
                    "    {rust_field}: Some(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/brand_assets/{slot_filename}\"))),\n"
                ));
            }
            Some(other) => {
                panic!("assets.{json_key} must be a string or null, got {other}");
            }
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Some(ico) = icon_bytes.as_deref() {
            let res_bytes = build_win32_icon_res(ico)
                .unwrap_or_else(|e| panic!("invalid assets.iconIco for Windows PE resource: {e}"));
            let res_path = out_dir.join("launcher_icon.res");
            fs::write(&res_path, &res_bytes)
                .unwrap_or_else(|e| panic!("cannot write {}: {e}", res_path.display()));
            link_win32_res(&res_path, &out_dir);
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

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RES_HEADER_SIZE: u32 = 32;
const RES_MEM_FLAGS: u16 = 0x1030; // MOVEABLE | PURE | DISCARDABLE
const LANG_EN_US: u16 = 0x0409;

fn push_res_entry(out: &mut Vec<u8>, type_id: u16, name_id: u16, data: &[u8], flags: u16, lang: u16) {
    let data_len = u32::try_from(data.len()).expect("resource payload exceeds u32");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&RES_HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&type_id.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&name_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&lang.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

/// Convert a standard Windows `.ico` file into a 32-bit `.res` resource file containing
/// `RT_ICON` entries (`1..=N`) and an `RT_GROUP_ICON` entry (`1`).
fn build_win32_icon_res(ico: &[u8]) -> Result<Vec<u8>, String> {
    if ico.len() < 6 {
        return Err("file is shorter than 6-byte ICONDIR header".into());
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let res_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    if reserved != 0 || res_type != 1 || count == 0 {
        return Err(format!(
            "unexpected ICO header (reserved={reserved}, type={res_type}, count={count})"
        ));
    }
    let dir_end = 6usize
        .checked_add(usize::from(count) * 16)
        .ok_or_else(|| "ICO directory overflow".to_string())?;
    if ico.len() < dir_end {
        return Err("ICO file truncated inside directory entries".into());
    }

    let mut out = Vec::with_capacity(ico.len() + 256);
    // 32-byte null header identifying 32-bit .res format.
    push_res_entry(&mut out, 0, 0, &[], 0, 0);

    let mut group = Vec::with_capacity(6 + usize::from(count) * 14);
    group.extend_from_slice(&ico[0..6]);

    for idx in 0..usize::from(count) {
        let entry_off = 6 + idx * 16;
        let entry = &ico[entry_off..entry_off + 16];
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| format!("ICO entry {idx} offset/size overflow"))?;
        if size == 0 || end > ico.len() {
            return Err(format!(
                "ICO entry {idx} out of bounds (offset={offset}, size={size}, file_len={})",
                ico.len()
            ));
        }
        let icon_id = u16::try_from(idx + 1).map_err(|_| "too many icon entries".to_string())?;
        push_res_entry(&mut out, RT_ICON, icon_id, &ico[offset..end], RES_MEM_FLAGS, LANG_EN_US);
        group.extend_from_slice(&entry[0..12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_res_entry(&mut out, RT_GROUP_ICON, 1, &group, RES_MEM_FLAGS, LANG_EN_US);
    Ok(out)
}

fn link_win32_res(res_path: &Path, out_dir: &Path) {
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        // Both MSVC link.exe and lld-link natively consume .res files.
        println!("cargo:rustc-link-arg-bin=d2r-mod-launcher={}", res_path.display());
        return;
    }
    // For MinGW/GNU toolchains, convert .res -> COFF .o via windres/llvm-cvtres when available.
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let machine = match arch.as_str() {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };
    let obj_path = out_dir.join("launcher_icon.o");
    for tool in ["llvm-cvtres", "llvm-cvtres-19"] {
        let status = std::process::Command::new(tool)
            .arg(format!("/machine:{machine}"))
            .arg(format!("/out:{}", obj_path.display()))
            .arg(res_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bin=d2r-mod-launcher={}", obj_path.display());
            return;
        }
    }
    for tool in ["x86_64-w64-mingw32-windres", "windres"] {
        let status = std::process::Command::new(tool)
            .args(["-J", "res", "-O", "coff"])
            .arg(res_path)
            .arg(&obj_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bin=d2r-mod-launcher={}", obj_path.display());
            return;
        }
    }
    panic!("cannot link Windows icon resource for target env '{target_env}': neither llvm-cvtres nor windres found");
}
