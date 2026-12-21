use std::fmt;
use std::path::{Path, PathBuf};

use launcher_core::brand::{Brand, BrandRealm};
use launcher_core::datadir;
use launcher_core::detect;
use launcher_core::state;
use launcher_core::types::{D2rBuildInfo, HostNodeSettings, LauncherState};

use crate::error::Result;
use crate::staging::STAGED_SERVER_FILENAME;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryOverrides {
    pub data_dir: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub d2r_dir: Option<PathBuf>,
    pub mods_dir: Option<PathBuf>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveredPaths {
    pub brand_product_id: String,
    pub brand_display_name: String,
    pub realm_host: Option<String>,
    pub realm: Option<BrandRealm>,
    pub data_dir: PathBuf,
    pub node_dir: PathBuf,
    pub identity_dir: PathBuf,
    pub d2r_dir: Option<PathBuf>,
    pub d2r_build: Option<String>,
    pub install_dir: Option<PathBuf>,
    pub install_version: Option<String>,
    pub mods_dir: Option<PathBuf>,
    pub source_server_exe: Option<PathBuf>,
    pub saved_host_settings: HostNodeSettings,
    pub cookie_path: Option<PathBuf>,
    pub machine_guid: Option<String>,
    pub volume_serial: Option<String>,
    pub wine_prefix: Option<PathBuf>,
}

impl fmt::Debug for DiscoveredPaths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredPaths")
            .field("brand_product_id", &self.brand_product_id)
            .field("brand_display_name", &self.brand_display_name)
            .field("realm_host", &self.realm_host)
            .field("realm", &self.realm)
            .field("data_dir", &self.data_dir)
            .field("node_dir", &self.node_dir)
            .field("identity_dir", &self.identity_dir)
            .field("d2r_dir", &self.d2r_dir)
            .field("d2r_build", &self.d2r_build)
            .field("install_dir", &self.install_dir)
            .field("install_version", &self.install_version)
            .field("mods_dir", &self.mods_dir)
            .field("source_server_exe", &self.source_server_exe)
            .field("saved_host_settings", &self.saved_host_settings)
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &self.machine_guid.as_ref().map(|_| "<redacted>"))
            .field("volume_serial", &self.volume_serial.as_ref().map(|_| "<redacted>"))
            .field("wine_prefix", &self.wine_prefix)
            .finish()
    }
}

fn build_label(info: Option<D2rBuildInfo>) -> Option<String> {
    let info = info?;
    if !info.build.is_empty() {
        Some(info.build)
    } else if !info.version.is_empty() {
        Some(info.version)
    } else {
        None
    }
}

fn validate_d2r_candidate(dir: &Path, brand: &Brand) -> Option<(PathBuf, Option<String>)> {
    let info = detect::validate_d2r_dir_for_brand(dir, brand).ok()?;
    Some((dir.to_path_buf(), build_label(info)))
}

fn detect_platform_d2r(brand: &Brand) -> Option<(PathBuf, Option<String>)> {
    #[cfg(windows)]
    let installs = launcher_core::platform_win::registry_installs(brand);
    #[cfg(not(windows))]
    let installs = launcher_core::platform::current().detect_installs(brand);
    installs
        .into_iter()
        .next()
        .map(|install| (install.path, build_label(install.build_info)))
}

fn resolve_d2r(brand: &Brand, overrides: &DiscoveryOverrides, state: &LauncherState) -> (Option<PathBuf>, Option<String>) {
    if let Some(dir) = overrides.d2r_dir.as_deref() {
        return match validate_d2r_candidate(dir, brand) {
            Some((path, build)) => (Some(path), build),
            None => (None, None),
        };
    }
    if let Some(dir) = state.settings.game_dir.as_deref() {
        if let Some((path, build)) = validate_d2r_candidate(dir, brand) {
            return (Some(path), build);
        }
    }
    match detect_platform_d2r(brand) {
        Some((path, build)) => (Some(path), build),
        None => (None, None),
    }
}

pub fn discover(brand: &Brand, overrides: &DiscoveryOverrides) -> Result<DiscoveredPaths> {
    let data_dir = datadir::resolve_data_dir(brand, overrides.data_dir.as_deref())?;
    let node_dir = datadir::node_dir(&data_dir);
    let identity_dir = node_dir.join("identity");
    // Read launcher.json without acquiring launcher.lock so the node never contends with the GUI.
    let state = state::load_state(&data_dir).unwrap_or_default();

    let install_dir = overrides
        .install_dir
        .clone()
        .or_else(|| state.settings.install_dir.clone())
        .or_else(|| datadir::default_install_dir(brand).ok());

    let install_version = install_dir
        .as_deref()
        .and_then(|dir| state::read_marker(dir).ok().flatten())
        .and_then(|marker| state::validate_marker(&marker, brand).ok().map(|()| marker.version));

    let mods_dir = overrides
        .mods_dir
        .clone()
        .filter(|dir| dir.is_dir())
        .or_else(|| {
            install_dir
                .as_deref()
                .map(|dir| dir.join("client").join("mods"))
                .filter(|dir| dir.is_dir())
        });

    let source_server_exe = install_dir
        .as_deref()
        .map(|dir| dir.join("client").join(STAGED_SERVER_FILENAME))
        .filter(|path| path.is_file());

    let (d2r_dir, d2r_build) = resolve_d2r(brand, overrides, &state);

    Ok(DiscoveredPaths {
        brand_product_id: brand.product_id.clone(),
        brand_display_name: brand.display_name.clone(),
        realm_host: brand.realm.as_ref().map(|r| r.host.clone()),
        realm: brand.realm.clone(),
        data_dir,
        node_dir,
        identity_dir,
        d2r_dir,
        d2r_build,
        install_dir,
        install_version,
        mods_dir,
        source_server_exe,
        saved_host_settings: state.settings.host_node,
        cookie_path: state.settings.cookie_path,
        machine_guid: state.settings.machine_guid,
        volume_serial: state.settings.volume_serial,
        wine_prefix: state.settings.prefix,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use launcher_core::datadir::DataLock;
    use launcher_core::types::InstallMarker;

    use super::*;

    fn make_fake_d2r(root: &Path) {
        fs::create_dir_all(root.join("Data")).unwrap();
        fs::write(root.join("D2R.exe"), b"fake").unwrap();
        fs::write(
            root.join(".build.info"),
            "Branch!STRING:0|Active!DEC:1|Version!STRING:0\nossi|1|1.6.95032\n",
        )
        .unwrap();
    }

    #[test]
    fn discover_succeeds_while_data_lock_is_held() {
        let brand = Brand::embedded().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let install_dir = tmp.path().join("install");
        let d2r_dir = tmp.path().join("d2r");
        make_fake_d2r(&d2r_dir);
        fs::create_dir_all(install_dir.join("client").join("mods")).unwrap();
        fs::write(install_dir.join("client").join(STAGED_SERVER_FILENAME), b"server-bin").unwrap();

        let marker = InstallMarker {
            made_by: brand.product_id.clone(),
            id: "test-marker".into(),
            version: "2.3.4".into(),
        };
        state::write_marker(&install_dir, &marker).unwrap();

        let mut st = LauncherState::default();
        st.settings.install_dir = Some(install_dir.clone());
        st.settings.game_dir = Some(d2r_dir.clone());
        st.settings.host_node.region = "us-east".into();
        st.settings.host_node.max_seats = 40;
        state::save_state(&data_dir, &st).unwrap();

        let _held_lock = DataLock::acquire(&data_dir).unwrap();

        let overrides = DiscoveryOverrides {
            data_dir: Some(data_dir.clone()),
            ..DiscoveryOverrides::default()
        };
        let found = discover(&brand, &overrides).unwrap();
        assert_eq!(found.brand_product_id, brand.product_id);
        assert_eq!(found.brand_display_name, brand.display_name);
        assert_eq!(found.data_dir, std::path::absolute(&data_dir).unwrap());
        assert_eq!(found.node_dir, found.data_dir.join("node"));
        assert_eq!(found.identity_dir, found.node_dir.join("identity"));
        assert_eq!(found.install_dir, Some(install_dir.clone()));
        assert_eq!(found.install_version.as_deref(), Some("2.3.4"));
        assert_eq!(found.mods_dir, Some(install_dir.join("client").join("mods")));
        assert_eq!(
            found.source_server_exe,
            Some(install_dir.join("client").join(STAGED_SERVER_FILENAME))
        );
        assert_eq!(found.d2r_dir, Some(d2r_dir));
        assert_eq!(found.d2r_build.as_deref(), Some("95032"));
        assert_eq!(found.saved_host_settings.region, "us-east");
        assert_eq!(found.saved_host_settings.max_seats, 40);
    }

    #[test]
    fn discover_respects_override_precedence_and_rejects_foreign_marker() {
        let brand = Brand::embedded().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let saved_install = tmp.path().join("saved-install");
        let override_install = tmp.path().join("override-install");
        let override_mods = tmp.path().join("custom-mods");
        let override_d2r = tmp.path().join("override-d2r");
        make_fake_d2r(&override_d2r);
        fs::create_dir_all(&override_mods).unwrap();
        fs::create_dir_all(override_install.join("client")).unwrap();
        fs::write(override_install.join("client").join(STAGED_SERVER_FILENAME), b"bin").unwrap();

        let foreign_marker = InstallMarker {
            made_by: "other-product".into(),
            id: "foreign".into(),
            version: "9.9.9".into(),
        };
        state::write_marker(&override_install, &foreign_marker).unwrap();

        let mut st = LauncherState::default();
        st.settings.install_dir = Some(saved_install);
        state::save_state(&data_dir, &st).unwrap();

        let found = discover(
            &brand,
            &DiscoveryOverrides {
                data_dir: Some(data_dir),
                install_dir: Some(override_install.clone()),
                d2r_dir: Some(override_d2r.clone()),
                mods_dir: Some(override_mods.clone()),
            },
        )
        .unwrap();
        assert_eq!(found.install_dir, Some(override_install));
        assert_eq!(found.install_version, None);
        assert_eq!(found.mods_dir, Some(override_mods));
        assert_eq!(found.d2r_dir, Some(override_d2r));
    }

    #[test]
    fn discover_invalid_explicit_d2r_override_does_not_fall_back() {
        let brand = Brand::embedded().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let saved_d2r = tmp.path().join("saved-d2r");
        let invalid_d2r = tmp.path().join("not-a-d2r-dir");
        make_fake_d2r(&saved_d2r);
        fs::create_dir_all(&invalid_d2r).unwrap();

        let mut st = LauncherState::default();
        st.settings.game_dir = Some(saved_d2r);
        state::save_state(&data_dir, &st).unwrap();

        let found = discover(
            &brand,
            &DiscoveryOverrides {
                data_dir: Some(data_dir),
                d2r_dir: Some(invalid_d2r),
                ..DiscoveryOverrides::default()
            },
        )
        .unwrap();
        assert_eq!(found.d2r_dir, None);
        assert_eq!(found.d2r_build, None);
    }

    #[test]
    fn discover_populates_auth_fields_and_redacts_debug() {
        let brand = Brand::embedded().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let cookie_path = tmp.path().join("cookie.bin");
        let wine_prefix = tmp.path().join("prefix");

        let mut st = LauncherState::default();
        st.settings.cookie_path = Some(cookie_path.clone());
        st.settings.machine_guid = Some("00112233-4455-6677-8899-aabbccddeeff".into());
        st.settings.volume_serial = Some("DEADBEEF".into());
        st.settings.prefix = Some(wine_prefix.clone());
        state::save_state(&data_dir, &st).unwrap();

        let found = discover(
            &brand,
            &DiscoveryOverrides {
                data_dir: Some(data_dir),
                ..DiscoveryOverrides::default()
            },
        )
        .unwrap();
        assert_eq!(found.realm, brand.realm);
        assert_eq!(found.cookie_path, Some(cookie_path));
        assert_eq!(found.machine_guid.as_deref(), Some("00112233-4455-6677-8899-aabbccddeeff"));
        assert_eq!(found.volume_serial.as_deref(), Some("DEADBEEF"));
        assert_eq!(found.wine_prefix, Some(wine_prefix));

        let dbg = format!("{found:?}");
        assert!(dbg.contains("<redacted>"), "{dbg}");
        assert!(!dbg.contains("00112233-4455-6677-8899-aabbccddeeff"), "{dbg}");
        assert!(!dbg.contains("DEADBEEF"), "{dbg}");
    }
}
