//! The install, update and repair pipeline of `Launcher::install` (spec 10, "Install order").

use std::io;
use std::path::Path;
use std::process;
use std::time::SystemTime;

use super::{has_content, new_marker_id, Launcher, CURRENT_VERSION, WORK_DIR};
use crate::apply;
use crate::confine::{self, Dir};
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
    ApplyResult, BackupReason, InstallMarker, InstallMode, InstallPlan, InstallReport, InstallRequest, ManifestFile,
    ReleaseManifest, TransportVia,
};

const STAGE_DIR: &str = "stage";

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

        let stage_name = format!("{}-{}", datadir::format_stamp(SystemTime::now()), process::id());
        let outcome = self.stage_and_apply(&http, &site, &release, &plan, &req, &install_dir, &stage_name, marker, sink, cancel);
        if outcome.is_err() {
            let _ = confine::remove_tree(&install_dir, &format!("{WORK_DIR}/{STAGE_DIR}"));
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
        stage_name: &str,
        marker: Option<InstallMarker>,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<(TransportVia, u64, ApplyResult, crate::types::InstalledRecord)> {
        let root = channel::site_root(site)?;
        let (stage_dir, via_used, bytes) = {
            // The work folder handle stays open through staging and is released before `apply` removes it.
            let work = Dir::open_root(install_dir)?.ensure(WORK_DIR)?;
            work.remove_tree(STAGE_DIR)?;
            let stage_rel = format!("{STAGE_DIR}/{stage_name}");
            let stage_dir = work.ensure(&stage_rel)?.path().to_path_buf();
            let (via_used, bytes) = self.fetch_into_stage(http, &root, release, plan, req.via, &work, &stage_rel, sink, cancel)?;
            (stage_dir, via_used, bytes)
        };
        let marker = InstallMarker {
            made_by: self.brand.product_id.clone(),
            id: marker.map_or_else(|| new_marker_id(install_dir), |m| m.id),
            version: release.version.clone(),
        };
        let (applied, record) = apply::apply(install_dir, &stage_dir, plan, release, &self.brand, &marker, sink, cancel)?;
        Ok((via_used, bytes, applied, record))
    }

    /// Puts every file of `plan.fetch` into `<work>/<stage_rel>`; returns the transport used and the bytes downloaded.
    #[allow(clippy::too_many_arguments)]
    fn fetch_into_stage(
        &self,
        http: &Http,
        root: &str,
        release: &ReleaseManifest,
        plan: &InstallPlan,
        via: TransportVia,
        work: &Dir,
        stage_rel: &str,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<(TransportVia, u64)> {
        if plan.fetch.is_empty() {
            return Ok((via, 0));
        }
        let objects = |sink: &dyn Sink| {
            let stage = work.ensure(stage_rel)?;
            fetch_objects(http, root, release, plan, work, &stage, sink, cancel)
        };
        let archive = |sink: &dyn Sink| {
            let stage = work.ensure(stage_rel)?;
            self.fetch_archive(http, root, release, plan, &stage, sink, cancel)
        };
        match via {
            TransportVia::Objects => Ok((TransportVia::Objects, objects(sink)?)),
            TransportVia::SevenZ => Ok((TransportVia::SevenZ, archive(sink)?)),
            TransportVia::Auto => {
                let archive_first = release.archive.as_ref().is_some_and(|a| plan.bytes_to_fetch > a.size);
                let (first, second) = if archive_first {
                    (TransportVia::SevenZ, TransportVia::Objects)
                } else {
                    (TransportVia::Objects, TransportVia::SevenZ)
                };
                let fetch = |via: TransportVia| if via == TransportVia::SevenZ { archive(sink) } else { objects(sink) };
                let first_error = match fetch(first) {
                    Ok(bytes) => return Ok((first, bytes)),
                    Err(error) => error,
                };
                cancel.check()?;
                // The archive downloads to the data folder, so objects can still work when that disk is the problem.
                if first == TransportVia::Objects && is_local_failure(&first_error) {
                    return Err(first_error);
                }
                if second == TransportVia::SevenZ && release.archive.is_none() {
                    return Err(Error::DownloadFailed(format!("{}: {first_error}", via_name(first))));
                }
                sink.emit(Event::Log(format!(
                    "the {} could not be used ({first_error}); falling back to {}",
                    via_name(first),
                    via_name(second)
                )));
                reset_stage(work, stage_rel)?;
                let second_error = match fetch(second) {
                    Ok(bytes) => return Ok((second, bytes)),
                    Err(error) => error,
                };
                cancel.check()?;
                if is_local_failure(&second_error) {
                    return Err(second_error);
                }
                Err(Error::DownloadFailed(format!(
                    "{}: {first_error}; {}: {second_error}",
                    via_name(first),
                    via_name(second)
                )))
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
        stage_dir: &Dir,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<u64> {
        let info = release
            .archive
            .as_ref()
            .ok_or_else(|| Error::Unsupported("this release has no 7z archive; use --via objects".to_string()))?;
        let downloads = Dir::open_root(&self.data_dir)?.ensure(datadir::DOWNLOAD_DIR)?;
        let path = download::download_archive(http, root, info, &downloads, sink, cancel)?;
        sevenz::extract_selected(&path, stage_dir, &plan.fetch, sink, cancel)?;
        Ok(info.size)
    }
}

fn via_name(via: TransportVia) -> &'static str {
    match via {
        TransportVia::SevenZ => "7z archive",
        _ => "single files",
    }
}

/// True for a problem on this PC (full disk, unsafe folder) that another transport cannot fix; bad 7z data is `InvalidData`.
fn is_local_failure(error: &Error) -> bool {
    match error {
        Error::Cancelled | Error::Refused(_) => true,
        Error::Io(e) => e.kind() != io::ErrorKind::InvalidData,
        _ => false,
    }
}

/// Empties and recreates the stage folder through the work folder handle held since the stage was made.
fn reset_stage(work: &Dir, stage_rel: &str) -> Result<()> {
    work.remove_tree(STAGE_DIR)?;
    work.ensure(stage_rel)?;
    Ok(())
}

/// Downloads the distinct objects below `<work>/objects`, then copies each into the stage folder.
#[allow(clippy::too_many_arguments)]
fn fetch_objects(
    http: &Http,
    root: &str,
    release: &ReleaseManifest,
    plan: &InstallPlan,
    work: &Dir,
    stage_dir: &Dir,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<u64> {
    let objects = work.ensure("objects")?;
    let bytes = download::download_objects(http, root, &release.objects_base, &plan.fetch, &objects, sink, cancel)?;
    sink.emit(Event::Stage("Staging files".to_string()));
    stage_objects(&objects, stage_dir, &plan.fetch, cancel)?;
    Ok(bytes)
}

/// Copies each downloaded object into the stage folder, every write anchored to the held `stage_dir`.
fn stage_objects(objects: &Dir, stage_dir: &Dir, files: &[ManifestFile], cancel: &Cancel) -> Result<()> {
    for file in files {
        cancel.check()?;
        let sha = file.sha256.to_ascii_lowercase();
        let mut source = objects.ensure(&sha[..2])?.open_read(&sha)?;
        // A copy, never a link: installed files must not share an inode with each other or the cache.
        io::copy(&mut source, &mut stage_dir.create_file_confined(&file.path)?)?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use sha2::{Digest, Sha256};

    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        install: std::path::PathBuf,
        outside: std::path::PathBuf,
        files: Vec<ManifestFile>,
    }

    fn fixture(paths: &[&str]) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let objects = Dir::open_root(&install).unwrap().ensure(".download/objects").unwrap();
        let mut files = Vec::new();
        for path in paths {
            let body = format!("object for {path}").into_bytes();
            let sha = hex::encode(Sha256::digest(&body));
            objects.ensure(&sha[..2]).unwrap().write_atomic(&sha, &body).unwrap();
            files.push(ManifestFile { path: (*path).to_string(), size: body.len() as u64, sha256: sha, executable: false });
        }
        Fixture { _tmp: tmp, install, outside, files }
    }

    fn outside_is_empty(fx: &Fixture) -> bool {
        fs::read_dir(&fx.outside).unwrap().next().is_none()
    }

    #[test]
    fn staging_writes_stay_in_the_held_stage_when_its_ancestor_is_swapped_for_a_link() {
        let fx = fixture(&["client/a.bin", "client/deep/b.bin"]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        let objects = work.ensure("objects").unwrap();
        let stage = work.ensure("stage/run").unwrap();

        let moved = fx.install.join("moved-download");
        fs::rename(fx.install.join(WORK_DIR), &moved).unwrap();
        symlink(&fx.outside, fx.install.join(WORK_DIR)).unwrap();

        stage_objects(&objects, &stage, &fx.files, &Cancel::new()).unwrap();
        assert!(outside_is_empty(&fx), "a write followed the swapped link");
        assert!(moved.join("stage/run/client/deep/b.bin").is_file());
    }

    #[test]
    fn staging_refuses_a_link_inside_the_stage() {
        let fx = fixture(&["client/a.bin"]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        let objects = work.ensure("objects").unwrap();
        let stage = work.ensure("stage/run").unwrap();
        symlink(&fx.outside, stage.path().join("client")).unwrap();

        let result = stage_objects(&objects, &stage, &fx.files, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
        assert!(outside_is_empty(&fx));
    }

    #[test]
    fn staging_refuses_a_link_in_place_of_the_destination_file() {
        let fx = fixture(&["client/a.bin"]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        let objects = work.ensure("objects").unwrap();
        let stage = work.ensure("stage/run").unwrap();
        fs::create_dir_all(stage.path().join("client")).unwrap();
        let target = fx.outside.join("victim.txt");
        fs::write(&target, "keep").unwrap();
        symlink(&target, stage.path().join("client/a.bin")).unwrap();

        let result = stage_objects(&objects, &stage, &fx.files, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn staging_refuses_a_hard_link_in_place_of_the_destination_file() {
        let fx = fixture(&["client/a.bin"]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        let objects = work.ensure("objects").unwrap();
        let stage = work.ensure("stage/run").unwrap();
        fs::create_dir_all(stage.path().join("client")).unwrap();
        let target = fx.outside.join("victim.txt");
        fs::write(&target, "keep").unwrap();
        fs::hard_link(&target, stage.path().join("client/a.bin")).unwrap();

        let result = stage_objects(&objects, &stage, &fx.files, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn archive_fallback_reset_works_on_the_held_work_folder_not_the_path() {
        let fx = fixture(&[]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        let stage = work.ensure("stage/run").unwrap();
        fs::write(stage.path().join("partial.bin"), "half").unwrap();
        drop(stage);

        let victim = fx.outside.join("stage/run");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("precious.txt"), "keep").unwrap();
        let moved = fx.install.join("moved-download");
        fs::rename(fx.install.join(WORK_DIR), &moved).unwrap();
        symlink(&fx.outside, fx.install.join(WORK_DIR)).unwrap();

        reset_stage(&work, "stage/run").unwrap();
        assert_eq!(fs::read_to_string(victim.join("precious.txt")).unwrap(), "keep");
        assert!(moved.join("stage/run").is_dir());
        assert!(!moved.join("stage/run/partial.bin").exists());
    }

    #[test]
    fn a_swapped_stage_folder_is_refused_when_the_stage_is_reopened() {
        let fx = fixture(&["client/a.bin"]);
        let work = Dir::open_root(&fx.install).unwrap().ensure(WORK_DIR).unwrap();
        work.ensure("stage/run").unwrap();
        fs::remove_dir_all(fx.install.join(WORK_DIR).join("stage/run")).unwrap();
        symlink(&fx.outside, fx.install.join(WORK_DIR).join("stage/run")).unwrap();

        let reopened = work.ensure("stage/run");
        assert!(matches!(reopened, Err(Error::Refused(_))));
        assert!(outside_is_empty(&fx));
    }
}
