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
    a.queue.push_back(rows[0].clone());
    a.stop();
    assert!(!a.pending());
    assert!(a.arrivals(&old, &rows, t, 60000).is_empty());
}
