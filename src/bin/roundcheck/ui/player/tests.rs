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
    assert_eq!(player.displayed.as_deref().unwrap(), &[1]);
    assert!(tx.send(Ok(Some(vec![2]))).is_err());
    player.close();
    assert!(player.displayed.is_none());
    player.toggle();
    assert!(!player.visible() && !player.playing() && !player.loading());
}

#[test]
fn scrub_keeps_the_selected_frame_through_preroll_and_decoder_failure() {
    let (mut player, tx) = scheduled();
    for frame in 0..=3 {
        tx.send(Ok(Some(vec![frame]))).unwrap();
    }
    player.seek(3.0 / 60.0);
    player.tick();
    player.seek(1.0 / 60.0);
    player.seek(61.0 / 60.0);
    assert!(player.loading());
    assert_eq!(player.displayed.as_deref().unwrap(), &[1]);
    let (tx, frames) = mpsc::channel();
    player.stream = Some(decoder::fixture(frames));
    tx.send(Ok(Some(vec![60]))).unwrap();
    player.tick();
    assert!(player.loading());
    assert_eq!(player.displayed.as_deref().unwrap(), &[1]);
    tx.send(Err("Decode failed.")).unwrap();
    player.tick();
    assert_eq!(player.error, Some("Decode failed."));
    assert_eq!(player.displayed.as_deref().unwrap(), &[1]);
    player.open("other".into(), 0.0);
    assert!(player.displayed.is_none());
}

#[test]
fn continuous_scrub_can_paint_an_intermediate_frame_without_moving_the_cursor() {
    let (mut player, tx) = scheduled();
    let now = Instant::now();
    player.next_start = Some(now + SEEK_INTERVAL);
    player.seek_at(70, now);
    player.seek_at(99, now + Duration::from_millis(20));
    tx.send(Ok(Some(vec![0]))).unwrap();
    assert_eq!(player.tick_at(now + Duration::from_millis(25)), None);
    assert_eq!(player.displayed.as_deref().unwrap(), &[0]);
    assert!(player.loading());
    assert_eq!((player.position, player.next), (99, 98));
    player.seek_at(201, now + Duration::from_millis(70));
    player.tick_at(now + Duration::from_millis(79));
    assert!(player.worker.is_none());
    player.tick_at(now + SEEK_INTERVAL);
    assert!(player.worker.is_some());
    assert_eq!((player.position, player.next), (201, 200));
    player.worker.take().unwrap().join().unwrap();
}

#[test]
fn idle_pointer_flushes_the_last_target_even_if_the_decoder_is_stalled() {
    let (mut player, tx) = scheduled();
    let now = Instant::now();
    player.seek_at(20, now);
    player.seek_at(81, now + Duration::from_millis(30));
    player.tick_at(now + SEEK_INTERVAL);
    assert_eq!(player.position, 0);
    player.tick_at(now + SEEK_INTERVAL + Duration::from_millis(30));
    assert!(tx.send(Ok(Some(vec![0]))).is_err());
    assert_eq!((player.position, player.next), (81, 80));
    player.worker.take().unwrap().join().unwrap();
}

#[test]
fn failed_intermediate_seek_does_not_cancel_the_final_one() {
    let (mut player, tx) = scheduled();
    let now = Instant::now();
    player.seek_at(55, now);
    tx.send(Err("Decode failed.")).unwrap();
    assert_eq!(player.tick_at(now), None);
    assert!(player.error.is_none() && player.loading());
    assert_eq!(player.position, 55);
    let (tx, frames) = mpsc::channel();
    player.stream = Some(decoder::fixture(frames));
    for frame in [54, 55] {
        tx.send(Ok(Some(vec![frame]))).unwrap();
    }
    assert_eq!(player.tick(), None);
    assert_eq!(player.displayed.as_deref().unwrap(), &[55]);
    assert!(!player.loading());
}

#[test]
fn playback_deadlines_follow_the_media_clock_without_rounding_drift() {
    let (mut player, tx) = scheduled();
    let start = Instant::now();
    for frame in 0..=120 {
        tx.send(Ok(Some(vec![frame]))).unwrap();
    }
    player.tick_at(start);
    assert_eq!(player.delay(start), None);
    for (pass, rate) in [(0, 60), (1, 30)] {
        let epoch = start + Duration::from_secs(pass);
        if pass == 0 {
            player.toggle();
        } else {
            player.toggle_speed();
        }
        assert_eq!(player.delay(epoch), Some(Duration::ZERO));
        player.tick_at(epoch);
        for n in 1u64..=60 {
            let due = epoch + Duration::from_nanos((n * 1_000_000_000).div_ceil(rate));
            let before = due - Duration::from_nanos(1);
            assert_eq!(player.delay(before), Some(Duration::from_nanos(1)));
            assert_eq!(player.delay(due), Some(Duration::ZERO));
            assert_eq!(player.tick_at(due), Some((pass * 60 + n) as f64 / 60.));
        }
    }
    player.toggle();
    assert_eq!(player.delay(start + Duration::from_secs(3)), None);
}

#[test]
fn waiting_for_pixels_does_not_spin_or_repaint_the_same_frame() {
    let (mut player, tx) = scheduled();
    let opening = player.presentation();
    player.tick();
    assert!(opening == player.presentation());
    assert!(
        player
            .delay(player.poll_after.unwrap() - Duration::from_millis(1))
            .unwrap()
            > Duration::ZERO
    );
    tx.send(Ok(Some(vec![0]))).unwrap();
    player.tick();
    assert!(opening != player.presentation());
    assert_eq!(player.delay(Instant::now()), None);
    player.toggle();
    player.tick();
    let ready = player.presentation();
    let due = player.clock.unwrap().0 + Duration::from_millis(18);
    player.tick_at(due);
    assert!(ready == player.presentation());
    tx.send(Ok(None)).unwrap();
    player.tick_at(due);
    assert!(ready != player.presentation());
    assert_eq!(player.delay(due), None);
}

#[test]
fn speed_changes_preserve_position_and_return_media_time() {
    let (mut player, tx) = scheduled();
    for frame in 0..=6 {
        tx.send(Ok(Some(vec![frame]))).unwrap();
    }
    player.toggle_speed();
    assert_eq!(player.speed_label(), "0.5x");
    assert!(!player.playing());
    player.toggle();
    let start = Instant::now();
    player.tick_at(start);
    assert_eq!(
        player.tick_at(start + Duration::from_millis(70)),
        Some(2.0 / 60.0)
    );
    player.toggle_speed();
    assert_eq!(player.speed_label(), "1x");
    let now = start + Duration::from_millis(80);
    assert_eq!(player.tick_at(now), None);
    assert_eq!(
        player.tick_at(now + Duration::from_millis(70)),
        Some(6.0 / 60.0)
    );
}

#[test]
fn hide_survives_navigation_until_an_explicit_open_or_log_change() {
    let (mut player, _) = scheduled();
    assert!(!player.can_auto_open());
    player.hide();
    player.close();
    player.close();
    assert!(!player.can_auto_open());
    player.open("replay.mp4".into(), 0.0);
    player.close();
    assert!(player.can_auto_open());
    player.hide();
    player.reset_hidden();
    assert!(player.can_auto_open());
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
    let paused_pixels = Rc::clone(player.displayed.as_ref().unwrap());
    for frame in 1..=16 {
        let previous = Rc::clone(player.displayed.as_ref().unwrap());
        player.seek(f64::from(frame));
        assert!(Rc::ptr_eq(&previous, player.displayed.as_ref().unwrap()));
        assert_eq!(player.tick(), None);
    }
    wait_for(&mut player, |p| !p.loading());
    assert_eq!(player.position, 960);
    assert!(!Rc::ptr_eq(
        &paused_pixels,
        player.displayed.as_ref().unwrap()
    ));
    assert_eq!(
        player.displayed.as_ref().unwrap().as_slice(),
        player.pixels().unwrap()
    );
    thread::sleep(Duration::from_millis(100));
    player.close();
    wait_for(&mut player, |p| p.worker.as_ref().unwrap().is_finished());
    player.worker.take().unwrap().join().unwrap();
}
