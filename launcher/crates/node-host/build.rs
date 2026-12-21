use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RES_HEADER_SIZE: u32 = 32;
const RES_MEM_FLAGS: u16 = 0x1030;
const LANG_EN_US: u16 = 0x0409;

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

    let icon_rel = match root.get("assets").and_then(|v| v.as_object()).and_then(|obj| obj.get("iconIco")) {
        None | Some(serde_json::Value::Null) => return,
        Some(serde_json::Value::String(rel)) => {
            assert!(
                is_safe_rel_path(rel),
                "invalid relative asset path for assets.iconIco: {rel:?}"
            );
            rel.as_str()
        }
        Some(other) => panic!("assets.iconIco must be a string or null, got {other}"),
    };

    let brand_dir = brand_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let icon_path = brand_dir.join(icon_rel);
    println!("cargo:rerun-if-changed={}", icon_path.display());

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico = fs::read(&icon_path)
        .unwrap_or_else(|e| panic!("cannot read assets.iconIco at {}: {e}", icon_path.display()));
    let res_bytes = build_win32_icon_res(&ico)
        .unwrap_or_else(|e| panic!("invalid assets.iconIco for Windows PE resource: {e}"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("node_host_icon.res");
    fs::write(&res_path, &res_bytes)
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", res_path.display()));
    link_win32_res(&res_path, &out_dir);
}

fn push_res_entry(out: &mut Vec<u8>, type_id: u16, name_id: u16, data: &[u8], flags: u16, lang: u16) {
    let data_len = u32::try_from(data.len()).expect("resource payload exceeds u32");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&RES_HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&type_id.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&name_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&lang.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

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
    // 32-byte null header marks the 32-bit .res format.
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
        println!("cargo:rustc-link-arg-bin=node-host={}", res_path.display());
        return;
    }
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let machine = match arch.as_str() {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };
    let obj_path = out_dir.join("node_host_icon.o");
    for tool in ["llvm-cvtres", "llvm-cvtres-19"] {
        let status = std::process::Command::new(tool)
            .arg(format!("/machine:{machine}"))
            .arg(format!("/out:{}", obj_path.display()))
            .arg(res_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bin=node-host={}", obj_path.display());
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
            println!("cargo:rustc-link-arg-bin=node-host={}", obj_path.display());
            return;
        }
    }
    panic!("cannot link Windows icon resource for target env '{target_env}': neither llvm-cvtres nor windres found");
}
