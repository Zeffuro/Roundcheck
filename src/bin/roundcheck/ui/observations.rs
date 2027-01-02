use super::*;
use std::collections::HashMap;
use std::path::Path;

pub(super) type Index = HashMap<String, Vec<PathBuf>>;

pub(super) fn index(roots: Vec<PathBuf>) -> (Index, filters::Facts) {
    let mut index = Index::new();
    for root in roots.into_iter().flat_map(|r| [r.join("automatic"), r]) {
        if !storage::local_directory(&root) {
            continue;
        }
        for (id, paths) in scan(&root.join("observations")) {
            index.entry(id).or_default().extend(paths);
        }
    }
    let mut facts = filters::Facts::default();
    index.retain(|id, paths| {
        rank(id, paths);
        let Some((csv, log)) = find(id, paths) else {
            return false;
        };
        let video = find_recording(id, &csv, paths).is_some();
        facts.insert(id.clone(), filters::Fact::new(&log, video));
        true
    });
    (index, facts)
}

fn receipt(path: &Path) -> Option<serde_json::Value> {
    let bytes = read(&path.with_file_name("verified-inputs.json"), 16384).ok()?;
    let meta: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let id = meta["requestedSha256"].as_str()?;
    (meta["version"] == 1
        && meta["bothInputStreamsMatched"] == true
        && meta["observationFinished"] != false
        && id.len() == 64
        && id.bytes().all(|v| v.is_ascii_hexdigit()))
    .then_some(meta)
}

pub(super) fn read_log(path: &Path) -> Outcome<log::Log> {
    load_log(path, receipt(path))
}

fn load_log(path: &Path, meta: Option<serde_json::Value>) -> Outcome<log::Log> {
    use sha2::{Digest, Sha256};
    let csv = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    let bytes = read(path, 64 << 20)?;
    let mut log = log::parse(&bytes, csv)?;
    if csv
        && log.samples.first().is_some_and(|s| s.observed.is_some())
        && let Some(meta) = meta
        && let Some(id) = meta["requestedSha256"].as_str()
        && let digest = Sha256::digest(&bytes)
        && meta["observedSha256"] == format!("{digest:x}")
    {
        log.capture = Some(
            Sha256::new()
                .chain_update(id)
                .chain_update(digest)
                .finalize()
                .into(),
        );
        log.replay_id = Some(id.to_owned());
        log.characters = serde_json::from_value(meta["characters"].clone()).ok();
        log.coverage = serde_json::from_value(meta["clockComparison"].clone()).ok();
    }
    Ok(log)
}

fn scan(root: &Path) -> Index {
    let mut files = Vec::new();
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if !dir.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let csv = dir.path().join("observed.csv");
        let Some(meta) = receipt(&csv) else {
            continue;
        };
        let Some(id) = meta["requestedSha256"].as_str() else {
            continue;
        };
        if let Ok(changed) = csv.symlink_metadata().and_then(|m| m.modified()) {
            let missing = meta["clockComparison"]
                .as_array()
                .and_then(|seats| {
                    seats
                        .iter()
                        .try_fold(0u64, |sum, seat| sum.checked_add(seat["missing"].as_u64()?))
                })
                .unwrap_or(u64::MAX);
            files.push((std::cmp::Reverse(missing), changed, id.to_owned(), csv));
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut index = Index::new();
    for (_, _, id, path) in files {
        index.entry(id).or_default().push(path);
    }
    index
}

fn timing_rank(log: &log::Log, meta: &serde_json::Value) -> u8 {
    let Some(timing) = log
        .samples
        .first()
        .and_then(|s| s.observed.as_ref()?.timing)
    else {
        return 0;
    };
    let Some(coverage) = &log.coverage else {
        return 0;
    };
    if meta["observationFinished"] != true
        || log.characters.is_none()
        || !meta["battleVersion"].is_number()
    {
        return 0;
    }
    for (i, seat) in coverage.iter().enumerate() {
        let frames = meta["frames"][i].as_u64().unwrap_or_default();
        let uncertain = u64::from(seat.missing) + u64::from(seat.conflicts);
        if frames == 0 || seat.different != 0 || uncertain * 1000 > frames {
            return 0;
        }
    }
    1 + u8::from(timing.iter().all(|t| t.cancel.is_some()))
}

fn rank(id: &str, paths: &mut Vec<PathBuf>) {
    let mut ranked = Vec::new();
    for path in paths.drain(..) {
        let Some(meta) = receipt(&path) else { continue };
        let Ok(log) = load_log(&path, Some(meta.clone())) else {
            continue;
        };
        if log.replay_id.as_deref() != Some(id) {
            continue;
        }
        let missing = log.coverage.as_ref().map_or(u64::MAX, |seats| {
            seats
                .iter()
                .map(|s| u64::from(s.different) + u64::from(s.missing))
                .sum()
        });
        let complete = missing == 0
            && meta["observationFinished"] == true
            && meta["frames"].is_array()
            && meta["battleVersion"].is_number()
            && meta["characters"].is_array();
        let time = path.metadata().and_then(|m| m.modified()).ok();
        ranked.push((
            timing_rank(&log, &meta),
            complete,
            std::cmp::Reverse(missing),
            time,
            path,
        ));
    }
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    paths.extend(ranked.into_iter().map(|(_, _, _, _, path)| path));
}

fn find(id: &str, paths: &[PathBuf]) -> Option<(PathBuf, log::Log)> {
    paths.iter().find_map(|path| {
        let log = read_log(path).ok()?;
        (log.replay_id.as_deref() == Some(id)).then(|| (path.clone(), log))
    })
}

pub(super) fn recording_folder(csv: &Path, id: &str) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    let csv = std::path::absolute(csv).ok()?;
    let dir = csv.parent()?;
    let Component::Prefix(prefix) = dir.components().next()? else {
        return None;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_))
        || !dir.is_absolute()
        || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return None;
    }
    let video = dir.join("replay.mp4").symlink_metadata().ok()?;
    if !video.is_file() || video.len() == 0 {
        return None;
    }
    let meta = receipt(&csv)?;
    if meta["requestedSha256"] != id
        || meta["observationFinished"] != true
        || meta["recordingFinished"] != true
        || load_log(&csv, Some(meta)).ok()?.replay_id.as_deref() != Some(id)
    {
        return None;
    }
    Some(dir.to_owned())
}

fn find_recording(id: &str, current: &Path, paths: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates: Vec<_> = std::iter::once(current)
        .chain(paths.iter().map(PathBuf::as_path).filter(|p| *p != current))
        .filter_map(|path| {
            let mp4 = path.with_file_name("replay.mp4");
            let modified = mp4.symlink_metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    candidates.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    candidates
        .into_iter()
        .map(|(_, path)| path)
        .find(|path| recording_folder(path, id).is_some())
        .map(Path::to_owned)
}

impl App {
    pub(super) fn open_log(&mut self, path: PathBuf) -> Outcome<()> {
        let log = read_log(&path)?;
        self.status = if log.replay_id.is_some() {
            "Opened replay observations. Matched frames can narrow move candidates.".into()
        } else {
            "Opened observations. Match and slot are unconfirmed.".into()
        };
        self.set_log(path, log);
        Ok(())
    }

    pub(super) fn set_log(&mut self, path: PathBuf, log: log::Log) {
        self.close_player();
        let seat = self
            .slots
            .get(self.selected)
            .filter(|s| log.replay_id.as_ref() == Some(&s.id))
            .map_or(0, |s| s.review.side);
        self.review.reset(seat);
        self.reference.reset_motions();
        self.meter = usage::Meter::new(&log);
        self.landmarks = landmarks::Cache::new(&log);
        self.player.reset_hidden();
        self.log_path = Some(path);
        self.log = Some(log);
        self.refresh_recording();
        if let Some(log) = &self.log
            && let Some(id) = &log.replay_id
        {
            self.facts.insert(
                id.clone(),
                filters::Fact::with_usage(log, self.recording_csv.is_some(), &self.meter.data),
            );
        }
        self.sample = 0;
    }

    pub(super) fn refresh_recording(&mut self) {
        self.review.offset = self.linked_log().and_then(|l| l.capture).map_or(0, |key| {
            video_offset(&self.slots[self.selected].review.video_offsets, key)
        });
        self.recording_csv = self.log.as_ref().and_then(|log| {
            let id = log.replay_id.as_ref()?;
            let paths = self.observations.get(id).map_or(&[][..], Vec::as_slice);
            find_recording(id, self.log_path.as_deref()?, paths)
        });
    }

    pub(super) fn open_recording_folder(&self, hwnd: HWND) -> Outcome<()> {
        let error = "Recording unavailable. Reopen the verified frame log.";
        let csv = self.recording_csv.as_deref().ok_or(error)?;
        let id = self
            .linked_log()
            .and_then(|log| log.replay_id.as_deref())
            .ok_or(error)?;
        let folder = recording_folder(csv, id).ok_or(error)?;
        Self::open_media(hwnd, &folder, false)
    }

    pub(super) fn open_media(hwnd: HWND, folder: &Path, play: bool) -> Outcome<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let path: Vec<_> = folder.as_os_str().encode_wide().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(
                hwnd,
                if play { w!("open") } else { w!("explore") },
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err("Could not open the selected file or folder.".into());
        }
        Ok(())
    }

    pub(super) fn linked_log(&self) -> Option<&log::Log> {
        let id = &self.slots.get(self.selected)?.id;
        self.log
            .as_ref()
            .filter(|log| log.replay_id.as_ref() == Some(id))
    }
    pub(super) fn link_observation(&mut self) {
        self.close_player();
        self.recording_csv = None;
        if self.input_error.is_some() {
            self.log_path = None;
            self.log = None;
            self.meter = Default::default();
            self.sample = 0;
            return;
        }
        if self.linked_log().is_some() {
            self.refresh_recording();
            return;
        }
        let id = &self.slots[self.selected].id;
        if let Some(paths) = self.observations.get(id) {
            if let Some((path, log)) = find(id, paths) {
                self.set_log(path, log);
                self.status = "Verified log loaded. Enter opens Review.".into();
                return;
            }
            self.observations.remove(id);
            self.facts.remove(id);
            self.status = "Saved frame log could not be verified. Showing replay inputs.".into();
        }
        if self.log.is_some() {
            self.log_path = None;
            self.log = None;
            self.sample = 0;
            self.meter = Default::default();
        }
    }

    pub(super) fn completed_log(&mut self, path: PathBuf) -> Outcome<()> {
        let log = read_log(&path)?;
        let id = log
            .replay_id
            .as_ref()
            .ok_or("Check finished without a verified replay link.")?;
        if let Some(expected) = self.batch.current().or(self.auto.offline()) {
            if expected.id != *id {
                return Err("The finished log belongs to another replay.".into());
            }
            if (self.batch.recording() || self.auto.offline().is_some())
                && recording_folder(&path, id).is_none()
            {
                return Err("The recording did not finish. Check the output folder.".into());
            }
        }
        let video =
            self.facts.get(id).is_some_and(|f| f.video) || recording_folder(&path, id).is_some();
        let paths = self.observations.entry(id.clone()).or_default();
        paths.retain(|p| p != &path);
        paths.insert(0, path.clone());
        rank(id, paths);
        if self.slots.get(self.selected).is_some_and(|s| &s.id == id) {
            self.set_log(path, log);
        } else {
            self.facts
                .insert(id.clone(), filters::Fact::new(&log, video));
        }
        self.identify_clips();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    const CSV: &str = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw\n1,1,1,1,16,5,0,0,0,0,4,0,0,1,0,0,0,0\n";

    #[test]
    fn cross_folder_order_prefers_a_complete_verified_capture() {
        let base = std::env::temp_dir().join(format!("roundcheck-roots-{}", std::process::id()));
        let id = "d".repeat(64);
        let mut roots = Vec::new();
        for (dir, missing) in [("incomplete", 1), ("stale", 0), ("complete", 0)] {
            let root = base.join(dir);
            let folder = root.join("observations").join(dir);
            std::fs::create_dir_all(&folder).unwrap();
            let meta = serde_json::json!({"version":1,"requestedSha256":id,"bothInputStreamsMatched":true,
               "observationFinished":true,"recordingFinished":dir=="incomplete",
               "clockComparison":[{"missing":missing,"conflicts":0,"different":0},{"missing":0,"conflicts":0,"different":0}],
               "characters":[1,2],"frames":[1,1],"battleVersion":41,"observedSha256":format!("{:x}",Sha256::digest(CSV))});
            std::fs::write(folder.join("verified-inputs.json"), meta.to_string()).unwrap();
            std::fs::write(
                folder.join("observed.csv"),
                if dir == "stale" {
                    CSV.replace(",16,", ",32,")
                } else {
                    CSV.into()
                },
            )
            .unwrap();
            if dir == "incomplete" {
                std::fs::write(folder.join("replay.mp4"), b"fixture").unwrap();
            }
            roots.push(root);
        }
        let (paths, facts) = index(roots);
        assert!(facts[&id].video);
        assert_eq!(paths[&id].len(), 2);
        assert!(paths[&id][0].ends_with("complete/observed.csv"));
        std::fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn prefer_verified_timing_over_legacy_only_with_reliable_coverage() {
        use roundcheck::strive::{CANCEL_COLUMNS, TIMING_COLUMNS};
        let (header, row) = CSV.trim_end().split_once('\n').unwrap();
        let csv = format!(
            "{header},p1_hp,p2_hp,p1_bbs,p2_bbs{TIMING_COLUMNS}{CANCEL_COLUMNS}\n{row},400,400,NmlAtk5A,CmnActStand,1,0,0,0,0,1,0,0,0,0,0,0,0,0,0,0\n"
        );
        let mut timed = log::parse(csv.as_bytes(), true).unwrap();
        let meta =
            serde_json::json!({"frames":[5616,5616],"observationFinished":true,"battleVersion":41});
        timed.characters = Some([5, 1]);
        timed.coverage = Some([0, 1].map(|_| log::Coverage {
            different: 0,
            missing: 3,
            conflicts: 2,
        }));
        assert_eq!(timing_rank(&timed, &meta), 2);
        assert_eq!(timing_rank(&timed, &serde_json::json!({})), 0);
        timed.coverage.as_mut().unwrap()[0].different = 1;
        assert_eq!(timing_rank(&timed, &meta), 0);
        timed.coverage.as_mut().unwrap()[0].different = 0;
        timed.coverage.as_mut().unwrap()[1].missing += 1;
        assert_eq!(timing_rank(&timed, &meta), 0);
    }

    #[test]
    fn modified_csv_and_reused_slots_do_not_pair() {
        let root = std::env::temp_dir().join(format!("roundcheck-pair-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let id = "a".repeat(64);
        for folder in ["good", "stale", "cancelled"] {
            let dir = root.join(folder);
            std::fs::create_dir(&dir).unwrap();
            let receipt = serde_json::json!({
                "version":1, "requestedSha256":id, "bothInputStreamsMatched":true,
                "observationFinished":folder!="cancelled", "recordingFinished":true,
                "observedSha256":format!("{:x}",Sha256::digest(CSV))
            });
            std::fs::write(dir.join("verified-inputs.json"), receipt.to_string()).unwrap();
            std::fs::write(
                dir.join("observed.csv"),
                if folder == "good" {
                    CSV.to_owned()
                } else {
                    CSV.replace(",16,", ",32,")
                },
            )
            .unwrap();
        }
        let paths = scan(&root).remove(&id).unwrap();
        assert_eq!(paths.len(), 2);
        let (csv, log) = find(&id, &paths).unwrap();
        assert!(log.capture.is_some());
        assert_eq!(log.capture, read_log(&csv).unwrap().capture);
        assert!(
            read_log(&root.join("stale/observed.csv"))
                .unwrap()
                .capture
                .is_none()
        );
        assert!(serde_json::to_value(log).unwrap().get("capture").is_none());
        assert_eq!(csv, root.join("good/observed.csv"));
        std::fs::write(root.join("stale/replay.mp4"), b"stub").unwrap();
        assert!(find_recording(&id, &csv, &paths).is_none());
        let mp4 = csv.with_file_name("replay.mp4");
        std::fs::create_dir(&mp4).unwrap();
        assert!(recording_folder(&csv, &id).is_none());
        std::fs::remove_dir(&mp4).unwrap();
        std::fs::write(&mp4, []).unwrap();
        assert!(recording_folder(&csv, &id).is_none());
        std::fs::write(&mp4, b"stub").unwrap();
        assert_eq!(recording_folder(&csv, &id), Some(root.join("good")));
        assert!(recording_folder(&csv, &"b".repeat(64)).is_none());
        assert!(find(&"b".repeat(64), &paths).is_none());
        assert!(find(&id, &[root.join("stale/observed.csv")]).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn video_can_belong_to_another_verified_log_and_is_rechecked_before_opening() {
        let root = std::env::temp_dir().join(format!("roundcheck-video-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let id = "c".repeat(64);
        let current = root.join("latest/observed.csv");
        let recorded = root.join("recorded/observed.csv");
        let receipt = recorded.with_file_name("verified-inputs.json");
        let video = recorded.with_file_name("replay.mp4");
        let mut meta = serde_json::json!({
            "version":1, "requestedSha256":id, "bothInputStreamsMatched":true,
            "observationFinished":true, "recordingFinished":true,
            "observedSha256":format!("{:x}",Sha256::digest(CSV))
        });
        for path in [&current, &recorded] {
            std::fs::create_dir(path.parent().unwrap()).unwrap();
            std::fs::write(path, CSV).unwrap();
            std::fs::write(
                path.with_file_name("verified-inputs.json"),
                meta.to_string(),
            )
            .unwrap();
        }
        std::fs::write(&video, b"stub").unwrap();
        let paths = scan(&root).remove(&id).unwrap();
        let selected = find_recording(&id, &current, &paths).unwrap();
        assert_eq!(selected, recorded);
        let older = current.with_file_name("replay.mp4");
        let file = std::fs::File::create_new(&older).unwrap();
        file.set_len(1).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))
            .unwrap();
        drop(file);
        assert_eq!(find_recording(&id, &current, &paths).unwrap(), recorded);
        std::fs::remove_file(older).unwrap();
        for field in [
            "observationFinished",
            "recordingFinished",
            "bothInputStreamsMatched",
        ] {
            for value in [
                serde_json::json!(false),
                serde_json::json!("true"),
                serde_json::Value::Null,
            ] {
                if value.is_null() {
                    meta.as_object_mut().unwrap().remove(field);
                } else {
                    meta[field] = value;
                }
                std::fs::write(&receipt, meta.to_string()).unwrap();
                assert!(recording_folder(&selected, &id).is_none());
                assert!(find_recording(&id, &current, &paths).is_none());
            }
            meta[field] = serde_json::json!(true);
        }
        std::fs::write(&receipt, meta.to_string()).unwrap();
        assert!(recording_folder(&selected, &id).is_some());
        std::fs::write(&recorded, CSV.replace(",16,", ",32,")).unwrap();
        assert!(recording_folder(&selected, &id).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
