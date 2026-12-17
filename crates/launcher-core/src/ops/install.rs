//! The install, update and repair pipeline of `Launcher::install` (spec 10, "Install order").

use std::fs;
use std::path::Path;
use std::process;
use std::time::SystemTime;

use super::{has_content, new_marker_id, Launcher, CURRENT_VERSION, WORK_DIR};
use crate::apply;
use crate::confine;
use crate::channel::{self, compare_versions};
use crate::datadir;
use crate::download;
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::http::Http;
use crate::manifest;
use crate::plan;
use crate::platform;
use crate::saves;
use crate::sevenz;
use crate::state;
use crate::types::{
    ApplyResult, BackupReason, InstallMarker, InstallMode, InstallPlan, InstallReport, InstallRequest, ReleaseManifest,
    TransportVia,
};

impl Launcher {
    pub(super) fn install_impl(&mut self, req: InstallRequest, sink: &dyn Sink, cancel: &Cancel) -> Result<InstallReport> {
        let install_dir = self.install_dir();
        if platform::current().game_running(&install_dir) {
            return Err(Error::Refused("the game is running; close it first".to_string()));
        }
        let marker = state::read_marker(&install_dir)
            .ok()
            .flatten()
            .filter(|m| m.made_by == self.brand.product_id);
        if marker.is_none() {
            if has_content(&install_dir) && !req.replace {
                return Err(Error::Refused(format!(
                    "{} is not an install made by {}; pick another folder or replace it explicitly",
                    install_dir.display(),
                    self.brand.display_name
                )));
            }
            if req.mode != InstallMode::Install {
                return Err(Error::Refused("not installed yet; use install".to_string()));
            }
        }

        sink.emit(Event::Stage("Checking the release".to_string()));
        let http = Http::new(&self.brand.user_agent)?;
        let site = self.site();
        let channel_name = self.channel();
        let (_, release) = channel::fetch_release(&http, &site, &channel_name, &self.brand, cancel)?;
        if !manifest::installable_from_channel(&release, &channel_name) {
            return Err(Error::Refused(format!(
                "release {} is a test package (complete: false) and cannot be installed from the '{channel_name}' channel",
                release.version
            )));
        }
        if let Some(min) = &release.launcher_min {
            if compare_versions(CURRENT_VERSION, min).is_lt() {
                return Err(Error::Refused(format!(
                    "release {} needs launcher {min} or newer (this is {CURRENT_VERSION}); run self-update",
                    release.version
                )));
            }
        }

        let record = self
            .state
            .installed
            .clone()
            .filter(|r| marker.as_ref().is_some_and(|m| m.id == r.marker_id));
        let from_version = marker.as_ref().map(|m| m.version.clone());
        let plan = plan::make_plan(&release, record.as_ref(), &install_dir, &self.brand, req.mode, sink, cancel)?;

        let unchanged = plan.fetch.is_empty() && plan.remove.is_empty() && plan.empty_dirs.is_empty();
        let current = record.as_ref().is_some_and(|r| r.version == release.version)
            && from_version.as_deref() == Some(release.version.as_str());
        if unchanged && current && req.mode != InstallMode::Install {
            sink.emit(Event::Log(format!("version {} is already installed and complete", release.version)));
            return Ok(InstallReport {
                mode: req.mode,
                from_version,
                to_version: release.version,
                via_used: req.via,
                bytes_fetched: 0,
                applied: ApplyResult { kept: plan.keep.len() as u64, foreign: plan.foreign, ..ApplyResult::default() },
                backup: None,
                backup_error: None,
                up_to_date: true,
            });
        }

        let reason = BackupReason::Update {
            from: from_version.clone().unwrap_or_else(|| "none".to_string()),
            to: release.version.clone(),
        };
        let (backup, backup_error) =
            match saves::backup(&install_dir, &self.data_dir, &self.brand, &reason, SystemTime::now()) {
                Ok(copy) => (copy, None),
                Err(e) => {
                    let message = format!("saves could not be backed up: {e}");
                    sink.emit(Event::Warning(message.clone()));
                    (None, Some(message))
                }
            };

        let stage_rel = format!("{WORK_DIR}/stage");
        confine::remove_tree(&install_dir, &stage_rel)?;
        let stage_name = format!("{}-{}", datadir::format_stamp(SystemTime::now()), process::id());
        let stage_dir = confine::ensure_dir(&install_dir, &format!("{stage_rel}/{stage_name}"))?;
        let outcome = self.stage_and_apply(&http, &site, &release, &plan, &req, &install_dir, &stage_dir, marker, sink, cancel);
        if outcome.is_err() {
            let _ = confine::remove_tree(&install_dir, &stage_rel);
        }
        let (via_used, bytes_fetched, applied, record) = outcome?;

        self.state.installed = Some(record);
        state::save_state(&self.data_dir, &self.state)?;
        self.log(
            sink,
            &format!(
                "{:?} {} -> {} via {via_used}: fetched {bytes_fetched} bytes, wrote {}, removed {}",
                req.mode,
                from_version.as_deref().unwrap_or("none"),
                release.version,
                applied.written,
                applied.removed
            ),
        );
        Ok(InstallReport {
            mode: req.mode,
            from_version,
            to_version: release.version,
            via_used,
            bytes_fetched,
            applied,
            backup,
            backup_error,
            up_to_date: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_and_apply(
        &self,
        http: &Http,
        site: &str,
        release: &ReleaseManifest,
        plan: &InstallPlan,
        req: &InstallRequest,
        install_dir: &Path,
        stage_dir: &Path,
        marker: Option<InstallMarker>,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<(TransportVia, u64, ApplyResult, crate::types::InstalledRecord)> {
        let root = channel::site_root(site)?;
        let (via_used, bytes) = self.fetch_into_stage(http, &root, release, plan, req.via, install_dir, stage_dir, sink, cancel)?;
        let marker = InstallMarker {
            made_by: self.brand.product_id.clone(),
            id: marker.map_or_else(|| new_marker_id(install_dir), |m| m.id),
            version: release.version.clone(),
        };
        let (applied, record) = apply::apply(install_dir, stage_dir, plan, release, &self.brand, &marker, sink, cancel)?;
        Ok((via_used, bytes, applied, record))
    }

    /// Puts every file of `plan.fetch` into `stage_dir`; returns the transport used and the bytes downloaded.
    #[allow(clippy::too_many_arguments)]
    fn fetch_into_stage(
        &self,
        http: &Http,
        root: &str,
        release: &ReleaseManifest,
        plan: &InstallPlan,
        via: TransportVia,
        install_dir: &Path,
        stage_dir: &Path,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<(TransportVia, u64)> {
        if plan.fetch.is_empty() {
            return Ok((via, 0));
        }
        let objects = |sink: &dyn Sink| fetch_objects(http, root, release, plan, install_dir, stage_dir, sink, cancel);
        let archive = |sink: &dyn Sink| self.fetch_archive(http, root, release, plan, stage_dir, sink, cancel);
        match via {
            TransportVia::Objects => Ok((TransportVia::Objects, objects(sink)?)),
            TransportVia::SevenZ => Ok((TransportVia::SevenZ, archive(sink)?)),
            TransportVia::Auto => {
                let worth_it = release.archive.as_ref().is_some_and(|a| plan.bytes_to_fetch > a.size);
                if !worth_it {
                    return Ok((TransportVia::Objects, objects(sink)?));
                }
                match archive(sink) {
                    Ok(bytes) => Ok((TransportVia::SevenZ, bytes)),
                    Err(Error::Cancelled) => Err(Error::Cancelled),
                    Err(error) => {
                        sink.emit(Event::Log(format!("the 7z archive could not be used ({error}); falling back to objects")));
                        reset_stage(stage_dir)?;
                        Ok((TransportVia::Objects, objects(sink)?))
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_archive(
        &self,
        http: &Http,
        root: &str,
        release: &ReleaseManifest,
        plan: &InstallPlan,
        stage_dir: &Path,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<u64> {
        let info = release
            .archive
            .as_ref()
            .ok_or_else(|| Error::Unsupported("this release has no 7z archive; use --via objects".to_string()))?;
        let path = download::download_archive(http, root, info, &datadir::download_dir(&self.data_dir), sink, cancel)?;
        sevenz::extract_selected(&path, stage_dir, &plan.fetch, sink, cancel)?;
        Ok(info.size)
    }
}

/// Empties a stage folder this run created inside the validated work folder.
fn reset_stage(stage_dir: &Path) -> Result<()> {
    let (Some(parent), Some(name)) = (stage_dir.parent(), stage_dir.file_name().and_then(|n| n.to_str())) else {
        return Err(Error::UnsafePath(stage_dir.display().to_string()));
    };
    confine::remove_tree(parent, name)?;
    confine::ensure_dir(parent, name)?;
    Ok(())
}

/// Downloads the distinct objects below `<install>/.download/objects`, then copies each into the stage folder.
#[allow(clippy::too_many_arguments)]
fn fetch_objects(
    http: &Http,
    root: &str,
    release: &ReleaseManifest,
    plan: &InstallPlan,
    install_dir: &Path,
    stage_dir: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<u64> {
    let objects_rel = format!("{WORK_DIR}/objects");
    let objects_dir = confine::ensure_dir(install_dir, &objects_rel)?;
    for file in &plan.fetch {
        confine::ensure_dir(install_dir, &format!("{objects_rel}/{}", file.sha256.get(..2).unwrap_or("xx").to_ascii_lowercase()))?;
    }
    let bytes = download::download_objects(http, root, &release.objects_base, &plan.fetch, &objects_dir, sink, cancel)?;
    sink.emit(Event::Stage("Staging files".to_string()));
    for file in &plan.fetch {
        cancel.check()?;
        let source = objects_dir.join(&file.sha256[..2]).join(&file.sha256);
        let target = stage_dir.join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // A copy, never a link: installed files must not share an inode with each other or the cache.
        fs::copy(&source, &target)?;
    }
    Ok(bytes)
}
