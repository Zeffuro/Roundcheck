use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;
use store::Store;

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("roundcheck-auto-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> Store {
        let root = self.0.join("recordings");
        store::prepare(&root).unwrap();
        Store::load(&self.0, root).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn clip(s: &mut Store, i: u32) -> PathBuf {
    let key = format!("{i:032x}");
    let dir = s.root.join("live").join(&key);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("replay.mp4");
    fs::write(&path, [0u8; 32]).unwrap();
    s.clip(key, Some(format!("{i:064x}"))).unwrap();
    path
}
fn two() -> Policy {
    Policy {
        videos: 2,
        ..Default::default()
    }
}

#[test]
fn oldest_automatic_videos_only_and_pins_survive_restart() {
    let t = Temp::new("pins");
    let mut store = t.store();
    let unrelated = store.root.join("live").join("user.mp4");
    let first = clip(&mut store, 1);
    fs::write(&unrelated, b"own movie").unwrap();
    let next = clip(&mut store, 2);
    let last = clip(&mut store, 3);
    let id = format!("{:064x}", 1);
    let stale = t.store();
    stale.check_current(&t.0).unwrap();
    store.protect(&id, true).unwrap();
    assert!(stale.check_current(&t.0).is_err());
    let mut store = t.store();
    let fourth = clip(&mut store, 4);
    assert_eq!(store.protected(&id), Some(true));
    assert!(store.rotate(Policy::default(), &[]).unwrap().0.is_empty());
    assert!(!store.rotate(two(), &[]).unwrap().1);
    assert!(first.exists() && last.exists() && fourth.exists() && unrelated.exists());
    assert!(!next.exists());
    assert_eq!(t.store().stats(), (3, 96, 0));
}

#[test]
fn changed_replaced_busy_and_newest_files_are_never_removed() {
    let t = Temp::new("busy");
    let mut store = t.store();
    let a = clip(&mut store, 1);
    let b = clip(&mut store, 2);
    let c = clip(&mut store, 3);
    let d = clip(&mut store, 4);
    File::options()
        .append(true)
        .open(&a)
        .unwrap()
        .write_all(b"!")
        .unwrap();
    fs::rename(&b, b.with_extension("bak")).unwrap();
    fs::write(&b, [1u8; 32]).unwrap();
    let id = format!("{:064x}", 3);
    let (gone, blocked) = store.rotate(two(), &[&id]).unwrap();
    assert!(blocked && gone.is_empty());
    for path in [a, b, c, d] {
        assert!(path.exists());
    }
}

#[test]
fn offline_retention_preserves_frame_log_and_manual_video() {
    let t = Temp::new("observations");
    let mut store = t.store();
    let dir = store
        .root
        .join("automatic/observations")
        .join("a".repeat(32));
    fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("observed.csv");
    let video = dir.join("replay.mp4");
    fs::write(&csv, b"data").unwrap();
    fs::write(&video, b"auto").unwrap();
    let manual = store.root.join("observations").join("b".repeat(32));
    fs::create_dir_all(&manual).unwrap();
    fs::write(manual.join("replay.mp4"), b"manual").unwrap();
    store.offline(&csv, &"a".repeat(64)).unwrap();
    clip(&mut store, 3);
    store
        .rotate(
            Policy {
                videos: 1,
                ..Default::default()
            },
            &[],
        )
        .unwrap();
    assert!(!video.exists());
    assert!(manual.join("replay.mp4").exists() && csv.exists());
}

#[test]
fn archive_rotation_cannot_touch_the_original_or_a_reused_slot() {
    let t = Temp::new("copies");
    let mut store = t.store();
    let mut slot = crate::model::preview().unwrap().remove(0);
    slot.name = "REP044.sav".into();
    let original = t.0.join(&slot.name);
    slot.path = Some(original.clone());
    fs::write(&original, b"old").unwrap();
    slot.id = format!("{:x}", Sha256::digest(b"old"));
    let old = store.archive(&slot).unwrap();
    fs::write(&original, b"new").unwrap();
    assert!(store.archive(&slot).is_err());
    slot.id = format!("{:x}", Sha256::digest(b"new"));
    let new = store.archive(&slot).unwrap();
    store
        .rotate(
            Policy {
                copies: 1,
                ..Default::default()
            },
            &[],
        )
        .unwrap();
    assert!(!old.exists() && new.exists());
    assert_eq!(fs::read(original).unwrap(), b"new");
}

#[test]
fn rematch_does_not_take_a_late_save_from_a_previous_clip() {
    let mut p = live::Pairing::default();
    p.start("one".into(), 10);
    p.start("two".into(), 100);
    p.saved("one");
    assert!(!p.observe([90].into_iter()));
    assert!(p.recording());
    assert!(p.observe([123].into_iter()));
    p.saved("two");
    assert!(!p.recording());
}

#[test]
fn video_inherits_protection_while_the_queue_is_running() {
    let t = Temp::new("inherit");
    let mut store = t.store();
    let mut slot = crate::model::preview().unwrap().remove(0);
    slot.name = "REP044.sav".into();
    slot.id = format!("{:x}", Sha256::digest(b"replay"));
    let path = t.0.join(&slot.name);
    fs::write(&path, b"replay").unwrap();
    slot.path = Some(path);
    store.archive(&slot).unwrap();
    store.protect(&slot.id, true).unwrap();
    let dir = store
        .root
        .join("automatic/observations")
        .join("c".repeat(32));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("replay.mp4"), b"clip").unwrap();
    store.offline(&dir.join("observed.csv"), &slot.id).unwrap();
    assert_eq!(t.store().protected(&slot.id), Some(true));
    clip(&mut store, 1);
    store
        .rotate(
            Policy {
                videos: 1,
                ..Default::default()
            },
            &[],
        )
        .unwrap();
    assert!(dir.join("replay.mp4").exists());
}

#[test]
fn manual_link_and_unlink_survive_restart_and_reject_stale_proposals() {
    let t = Temp::new("links");
    let mut store = t.store();
    let path = clip(&mut store, 1);
    let id = "b".repeat(64);
    store.link(0, None, true, false).unwrap();
    let mut store = t.store();
    assert!(store.link(0, Some(&id), false, true).is_err());
    store.link(0, Some(&id), true, false).unwrap();
    let mut store = t.store();
    assert_eq!(store.live(&id), Some(path.clone()));
    store.link(0, None, true, false).unwrap();
    fs::write(path, b"changed").unwrap();
    assert!(store.link(0, Some(&id), true, false).is_err());
}

#[test]
fn only_new_recent_saves_from_an_opted_in_session_are_eligible() {
    let t = Instant::now();
    let mut a = Automatic::default();
    let mut rows = crate::model::preview().unwrap();
    for row in &mut rows {
        row.date = 60000;
    }
    assert!(a.arrivals(&[], &rows, t, 60000).is_empty());
    a.policy.mode = Mode::After;
    assert!(a.arrivals(&[], &rows, t, 60000).is_empty());
    a.last_seen = Some(t);
    a.since = 50000;
    let old = rows.clone();
    assert!(a.arrivals(&old, &rows, t, 60000).is_empty());
    rows[0].id = "fresh".into();
    rows[1].id = "stale".into();
    rows[1].date = 1;
    let added = a.arrivals(&old, &rows, t, 60000);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].id, "fresh");
    assert!(a.arrivals(&old, &rows, t, 60000).is_empty());
    rows[0].id = "late".into();
    assert!(
        a.arrivals(&old, &rows, t + Duration::from_secs(15), 60000)
            .is_empty()
    );
    let temp = Temp::new("pause");
    rows[0].name = "REP044.sav".into();
    rows[0].id = "f".repeat(64);
    rows[0].path = Some(temp.0.join(&rows[0].name));
    let options = settings::Options {
        direct: true,
        ..Default::default()
    };
    a.queue
        .jobs
        .push_back(journal::Job::new(&rows[0], &temp.0, options, false).unwrap());
    assert!(a.pending());
    a.stop();
    assert!(!a.pending());
    assert_eq!(a.queue.jobs.len(), 1);
    assert!(a.arrivals(&old, &rows, t, 60000).is_empty());
}

fn queued(t: &Temp, archive: bool) -> (Store, journal::Queue) {
    let store = t.store();
    let mut slot = crate::model::preview().unwrap().remove(0);
    let mut data = vec![0; 16 + 0xd542c];
    data[..4].copy_from_slice(b"REPL");
    let path = t.0.join(&slot.name);
    fs::write(&path, &data).unwrap();
    slot.path = Some(path);
    slot.id = format!("{:x}", Sha256::digest(data));
    let options = settings::Options {
        direct: true,
        game_audio: true,
        mask_hud: true,
        ..Default::default()
    };
    let mut queue = journal::Queue::load(&t.0, std::slice::from_ref(&store.root)).unwrap();
    queue
        .jobs
        .push_back(journal::Job::new(&slot, &store.root, options, archive).unwrap());
    queue.save().unwrap();
    (store, queue)
}

fn restart(t: &Temp) -> Automatic {
    let store = t.store();
    let queue = journal::Queue::load(&t.0, std::slice::from_ref(&store.root)).unwrap();
    let mut auto = Automatic {
        stores: vec![store],
        policy: Policy {
            mode: Mode::After,
            ..Default::default()
        },
        queue,
        ..Default::default()
    };
    auto.recover();
    auto
}

#[test]
fn restart_pauses_jobs_uses_the_archived_hash_and_keeps_settings_and_errors() {
    let t = Temp::new("recover");
    let (mut store, mut q) = queued(&t, true);
    let job = &mut q.jobs[0];
    let path = job.source.clone();
    let archived = store.archive(&job.slot().unwrap()).unwrap();
    fs::write(&path, b"reused slot").unwrap();
    let options = job.options;
    job.begin();
    job.begin();
    q.checkpoint(Phase::Recording, Some(&"1".repeat(32)))
        .unwrap();
    let mut auto = restart(&t);
    assert!(auto.paused && !auto.pending() && auto.offline().is_none());
    let saved = &auto.queue.jobs[0];
    assert_eq!(saved.retries, 1);
    assert_eq!(saved.phase, Phase::Recording);
    assert_eq!(saved.slot().unwrap().path, Some(archived));
    assert_eq!(saved.options, options);
    assert_eq!(saved.options.mode, settings::Mode::Record);
    auto.fail("Checking FFmpeg encoder. Unavailable.".into());
    let after = restart(&t);
    assert_eq!(
        after.queue.jobs[0].error.as_deref(),
        Some("Checking FFmpeg encoder. Unavailable.")
    );
    assert_eq!(fs::read(path).unwrap(), b"reused slot");
}

#[test]
fn recycled_save_without_copy_and_malformed_or_redirected_journal_are_preserved() {
    let t = Temp::new("invalid-queue");
    let (store, q) = queued(&t, false);
    let path = journal::Queue::path(&t.0);
    let source = &q.jobs[0].source;
    fs::write(source, b"new contents").unwrap();
    let auto = restart(&t);
    assert!(auto.queue.jobs[0].source().is_err());
    assert!(
        auto.queue.jobs[0]
            .error
            .as_deref()
            .unwrap()
            .contains("replaced")
    );
    let data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (field, bad) in [
        ("root", "C:\\other"),
        ("observation", "../other"),
        ("id", "bad"),
    ] {
        let mut next = data.clone();
        next["jobs"][0][field] = bad.into();
        let bytes = serde_json::to_vec(&next).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(journal::Queue::load(&t.0, std::slice::from_ref(&store.root)).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, b"{").unwrap();
    assert!(journal::Queue::load(&t.0, &[store.root]).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    assert_eq!(fs::read(source).unwrap(), b"new contents");
}

#[path = "journal/recovery.rs"]
mod recovery;
use recovery::movie;

fn output(job: &journal::Job, key: &str) -> PathBuf {
    const CSV: &str = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw\n1,1,1,1,16,5,0,0,0,0,4,0,0,1,0,0,0,0\n";
    let dir = job.root.join("automatic/observations").join(key);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("observed.csv"), CSV).unwrap();
    let meta = serde_json::json!({"version":1,"requested":job.name(),"requestedSha256":job.id,
        "bothInputStreamsMatched":true,"observationFinished":true,"recordingFinished":true,
        "gameAudioRequested":true,"video":{"height":720,"fps":60,"quality":"high","maskHud":true},
        "observedSha256":format!("{:x}",Sha256::digest(CSV))
    });
    fs::write(dir.join("verified-inputs.json"), meta.to_string()).unwrap();
    fs::write(dir.join("replay.mp4"), movie()).unwrap();
    dir
}

#[test]
fn crash_after_index_write_reconciles_once_even_if_the_source_rotated() {
    let t = Temp::new("index-crash");
    let (mut store, mut q) = queued(&t, false);
    let key = "a".repeat(32);
    q.jobs[0].begin();
    q.checkpoint(Phase::Verifying, Some(&key)).unwrap();
    let job = &q.jobs[0];
    let dir = output(job, &key);
    let csv = dir.join("observed.csv");
    store.offline(&csv, &job.id).unwrap();
    fs::write(&job.source, b"another slot").unwrap();
    assert!(restart(&t).queue.jobs.is_empty());
    assert!(restart(&t).queue.jobs.is_empty());
    assert_eq!(t.store().stats(), (1, movie().len() as u64, 0));
    assert!(csv.exists() && dir.join("replay.mp4").exists());
    assert!(store.offline(&csv, &"b".repeat(64)).is_err());
    fs::write(dir.join("replay.mp4"), b"replacement").unwrap();
    assert!(store.offline(&csv, &job.id).is_err());
}

#[test]
fn partial_mp4_invalid_receipt_or_unrelated_observation_never_clears_a_job() {
    let t = Temp::new("partial");
    let (_, mut q) = queued(&t, false);
    let key = "e".repeat(32);
    q.jobs[0].begin();
    q.checkpoint(Phase::Finalizing, Some(&key)).unwrap();
    let job = &q.jobs[0];
    let dir = output(job, &key);
    let other = output(job, &"b".repeat(32));
    let video = dir.join("replay.mp4");
    let temp = dir.join("partial.mp4");
    fs::rename(&video, &temp).unwrap();
    assert_eq!(restart(&t).queue.jobs.len(), 1);
    fs::write(&video, b"not a video").unwrap();
    assert_eq!(restart(&t).queue.jobs.len(), 1);
    fs::copy(&temp, &video).unwrap();
    let csv = dir.join("observed.csv");
    fs::write(csv, b"modified").unwrap();
    assert_eq!(restart(&t).queue.jobs.len(), 1);
    assert_eq!(t.store().stats(), (0, 0, 0));
    assert!(temp.exists() && video.exists() && other.join("replay.mp4").exists());
}

#[test]
fn before_first_observation_update_recovery_requires_one_matching_new_receipt() {
    let t = Temp::new("before-id");
    let (_, mut q) = queued(&t, false);
    let job = &mut q.jobs[0];
    job.begin();
    job.started = Some(1);
    let dir = output(job, &"2".repeat(32));
    q.save().unwrap();
    let saved = fs::read(journal::Queue::path(&t.0)).unwrap();
    let auto = restart(&t);
    assert!(auto.queue.jobs.is_empty());
    assert_eq!(auto.stores[0].stats(), (1, movie().len() as u64, 0));
    fs::write(journal::Queue::path(&t.0), saved).unwrap();
    output(&q.jobs[0], &"3".repeat(32));
    let ambiguous = restart(&t);
    assert_eq!(ambiguous.queue.jobs.len(), 1);
    assert!(ambiguous.status.contains("Multiple recordings"));
    assert!(dir.join("replay.mp4").exists());
}

#[test]
fn blocked_atomic_replacement_keeps_the_previous_queue_and_pending_job() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new("blocked-write");
    let (_, mut q) = queued(&t, false);
    let file = journal::Queue::path(&t.0);
    let bytes = fs::read(&file).unwrap();
    let guard = File::options()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    assert!(q.finish().is_err());
    assert_eq!(q.jobs.len(), 1);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    drop(guard);
    assert_eq!(restart(&t).queue.jobs.len(), 1);
    let source = q.jobs[0].source.clone();
    q.finish().unwrap();
    assert!(restart(&t).queue.jobs.is_empty());
    assert!(source.exists());
}

#[test]
fn retry_and_skip_keep_the_next_job_in_order_and_preserve_both_saves() {
    let t = Temp::new("order");
    let (_, mut q) = queued(&t, false);
    let mut slot = q.jobs[0].slot().unwrap();
    let first = q.jobs[0].source.clone();
    slot.name = "REP005.sav".into();
    let second = t.0.join(&slot.name);
    let mut bytes = fs::read(&first).unwrap();
    bytes[17] = 8;
    fs::write(&second, &bytes).unwrap();
    slot.id = format!("{:x}", Sha256::digest(&bytes));
    slot.path = Some(second.clone());
    let job = journal::Job::new(&slot, &q.jobs[0].root, q.jobs[0].options, false).unwrap();
    q.jobs.push_back(job);
    q.jobs[0].begin();
    q.checkpoint(Phase::Recording, Some(&"a".repeat(32)))
        .unwrap();
    assert!(
        q.checkpoint(Phase::Recording, Some(&"b".repeat(32)))
            .is_err()
    );
    let mut auto = restart(&t);
    assert_eq!(auto.queue.jobs.len(), 2);
    auto.fail("Recording stopped.".into());
    let mut failed = restart(&t);
    assert_eq!(failed.queue.jobs[0].source, first);
    assert_eq!(failed.queue.jobs[1].source, second);
    failed.queue.finish().unwrap();
    let remaining = restart(&t);
    assert_eq!(remaining.queue.jobs.len(), 1);
    assert_eq!(remaining.queue.jobs[0].slot().unwrap().id, slot.id);
    assert!(first.exists() && second.exists());
}

#[test]
fn manual_recording_checks_space_before_launching_the_companion() {
    let mut slot = crate::model::preview().unwrap().remove(0);
    slot.path = Some(PathBuf::from("fixture/invalid.sav"));
    slot.name = "invalid.sav".into();
    let mut playback = playback::Playback::default();
    let options = settings::Options {
        mode: settings::Mode::Record,
        ..Default::default()
    };
    let result = playback.start(null_mut(), &slot, options, PathBuf::new());
    assert!(result.unwrap_err().contains("Recording drive unavailable"));
    assert!(!playback.running());
}
