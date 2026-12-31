use super::*;
use std::{sync::mpsc, thread};

fn scheduled() -> (Player, mpsc::Sender<decoder::Result<Option<Vec<u8>>>>) {
    let (tx, frames) = mpsc::channel();
    let mut player = Player::default();
    player.open("replay.mp4".into(), 0.0);
    player.stream = Some(decoder::fixture(frames));
    (player, tx)
}

#[test]
fn clock_starts_on_first_frame_and_follows_only_decoded_pixels() {
    let (mut player, tx) = scheduled();
    let start = Instant::now();
    player.toggle();
    assert_eq!(player.advance(start), Ok(None));
    tx.send(Ok(Some(vec![0]))).unwrap();
    let first = start + Duration::from_secs(2);
    assert_eq!(player.advance(first), Ok(None));
    assert_eq!(player.position, 0);
    for frame in 1..=4 {
        tx.send(Ok(Some(vec![frame]))).unwrap();
    }
    let at = first + Duration::from_millis(51);
    assert_eq!(player.advance(at), Ok(Some(3.0 / 60.0)));
    player.toggle();
    assert_eq!(player.advance(at + TIMEOUT), Ok(None));
    assert_eq!(player.pixels(), Some([3].as_slice()));
    player.seek(1.0 / 60.0);
    assert_eq!(player.pixels(), Some([1].as_slice()));
    player.toggle();
    assert_eq!(player.advance(at + TIMEOUT), Ok(None));
    tx.send(Ok(None)).unwrap();
    let end = at + TIMEOUT + Duration::from_millis(90);
    assert_eq!(player.advance(end), Ok(Some(4.0 / 60.0)));
    assert!(!player.playing());
    assert!(player.ended);
    assert_eq!(player.pixels(), Some([4].as_slice()));
    player.toggle();
    assert!(player.playing());
    assert_eq!(player.position, 0);
    assert!(!player.ended);
}

#[test]
fn seek_pauses_skips_preroll_and_drops_stale_results() {
    let (mut player, tx) = scheduled();
    player.toggle();
    player.seek(1.0 / 60.0);
    assert!(!player.playing());
    tx.send(Ok(Some(vec![0]))).unwrap();
    assert_eq!(player.tick(), None);
    assert!(player.loading());
    tx.send(Ok(Some(vec![1]))).unwrap();
    assert_eq!(player.tick(), None);
    assert!(!player.loading());
    assert_eq!(player.pixels(), Some([1].as_slice()));
    player.seek(66.483);
    assert_eq!(player.next, 3988);
    assert_eq!(player.position, 3989);
    assert!(player.pixels().is_none());
    assert!(tx.send(Ok(Some(vec![2]))).is_err());
    player.close();
    player.toggle();
    assert!(!player.visible() && !player.playing() && !player.loading());
}

#[test]
fn rejected_path_does_not_leave_a_paused_preview_loading() {
    let mut player = Player::default();
    player.open("replay.mp4".into(), 1.0);
    assert!(player.loading());
    let deadline = Instant::now() + TIMEOUT;
    while player.loading() {
        assert_eq!(player.tick(), None);
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(4));
    }
    assert!(player.visible() && !player.playing());
    assert_eq!(player.error, Some("Recording unavailable."));
    player.close();
    assert!(!player.loading());
}

#[test]
fn stalled_missing_and_failed_streams_stop_without_advancing() {
    let (mut player, _tx) = scheduled();
    player.toggle();
    player.waiting = Some(Instant::now() - TIMEOUT);
    assert_eq!(player.tick(), None);
    assert_eq!(player.error, Some("Video decoder timed out."));
    assert!(player.stream.is_none() && !player.playing());
    for item in [Ok(None), Err("Decode failed.")] {
        let (mut player, tx) = scheduled();
        tx.send(item).unwrap();
        player.tick();
        assert!(player.error.is_some() && player.pixels().is_none());
    }
    let (mut player, tx) = scheduled();
    drop(tx);
    player.tick();
    assert_eq!(player.error, Some("Video decoder stopped."));
}

fn wait_for(player: &mut Player, done: impl Fn(&Player) -> bool) {
    let deadline = Instant::now() + TIMEOUT + Duration::from_secs(1);
    while !done(player) {
        player.tick();
        assert!(player.error.is_none(), "{:?}", player.error);
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(4));
    }
}

#[test]
#[ignore = "Set ROUNDCHECK_PREVIEW_VIDEO to a local replay.mp4 over 101 seconds long"]
fn seek_and_stop_local_video() {
    use sha2::{Digest, Sha256};
    let path = PathBuf::from(std::env::var_os("ROUNDCHECK_PREVIEW_VIDEO").unwrap());
    let mut player = Player::default();
    player.open(path, 0.0);
    for frame in [0, 460, 3213, 3989, 6000] {
        player.seek(f64::from(frame) / 60.0);
        wait_for(&mut player, |p| !p.loading());
        let pixels = player.pixels().unwrap();
        assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
        let expected = Sha256::digest(pixels);
        println!("Frame {frame} {expected:x}");
        if frame > 0 {
            player.seek(f64::from(frame - 4) / 60.0);
            wait_for(&mut player, |p| !p.loading());
            player.seek(f64::from(frame) / 60.0);
            wait_for(&mut player, |p| !p.loading());
            assert_eq!(Sha256::digest(player.pixels().unwrap()), expected);
        }
    }
    player.toggle();
    wait_for(&mut player, |p| p.position >= 6012);
    player.toggle();
    let paused = player.position;
    thread::sleep(Duration::from_millis(100));
    assert_eq!(player.tick(), None);
    assert_eq!(player.position, paused);
    for frame in 1..=16 {
        player.seek(f64::from(frame));
        assert_eq!(player.tick(), None);
    }
    wait_for(&mut player, |p| !p.loading());
    assert_eq!(player.position, 960);
    thread::sleep(Duration::from_millis(100));
    player.close();
    wait_for(&mut player, |p| p.worker.as_ref().unwrap().is_finished());
    player.worker.take().unwrap().join().unwrap();
}
