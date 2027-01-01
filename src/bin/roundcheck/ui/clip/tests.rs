use super::*;
use sha2::{Digest, Sha256};
use std::{os::windows::process::CommandExt, process::Command};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const CSV: &str = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp
1,1,1,1,16,5,0,0,0,0,4,0,0,1,0,0,0,0,420,420
1,2,2,2,32,5,0,0,0,0,4,0,0,1,0,0,0,0,390,420
1,3,3,3,64,5,0,0,0,0,4,0,0,1,0,0,0,0,350,420";

fn fixture(name: &str) -> Request {
    let root = std::env::temp_dir().join(format!("clip {name} {}", std::process::id()));
    fs::create_dir(&root).unwrap();
    File::create_new(root.join(".roundcheck-v1")).unwrap();
    let dir = root.join("automatic/observations/example");
    fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("observed.csv");
    let id = "a".repeat(64);
    fs::write(&csv, CSV).unwrap();
    let receipt = serde_json::json!({
        "version":1,"requestedSha256":id,"bothInputStreamsMatched":true,
        "recordingFinished":true,"observationFinished":true,
        "observedSha256":format!("{:x}",Sha256::digest(CSV))
    });
    fs::write(dir.join("verified-inputs.json"), receipt.to_string()).unwrap();
    fs::write(dir.join("video-ms.json"), "[0,5000,6000]").unwrap();
    let capture = observations::read_log(&csv).unwrap().capture.unwrap();
    Request {
        root,
        csv,
        id,
        selection: Selection::Frame(1),
        offsets: vec![([0; 32], -120), (capture, 60)],
        subtitles: true,
        compact: false,
    }
}

#[test]
fn shifts_the_window_at_both_ends_and_rejects_bad_offsets() {
    assert_eq!(window(5.5, 12.).unwrap(), (2.5, 8.));
    assert_eq!(window(1., 12.).unwrap(), (0., 8.));
    assert_eq!(window(11., 12.).unwrap(), (4., 8.));
    assert_eq!(window(2., 3.125).unwrap(), (0., 3.125));
    assert!(window(14., 12.).is_err());
    assert!(window(f64::NAN, 12.).is_err());
}

#[test]
fn subtitles_clip_at_zero_and_keep_the_last_sample_at_the_same_time() {
    let log = log::parse(CSV.as_bytes(), true).unwrap();
    let track = subtitles(&log, &[0., 4., 4.], 2., 8.);
    assert!(track.contains("00:00:00,000 --> 00:00:02,000"));
    assert!(track.contains("00:00:02,000 --> 00:00:08,000"));
    assert!(!track.contains("390 HP"));
    assert!(track.contains("350 HP"));
}

#[test]
fn changed_recordings_and_missing_clocks_are_rejected_before_export() {
    let mut request = fixture("stale");
    let root = request.root.clone();
    let csv = request.csv.clone();
    fs::write(csv.with_file_name("replay.mp4"), b"stub").unwrap();
    assert!(recording(&csv, &request.id).is_ok());
    assert!(recording(&csv, &"b".repeat(64)).is_err());
    request.selection = Selection::Frame(9);
    assert!(request.save().unwrap_err().contains("missed"));
    fs::write(&csv, CSV.replace("390", "380")).unwrap();
    assert!(recording(&csv, &"a".repeat(64)).is_err());
    assert!(!root.join("Clips").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_worker_reports_once_and_releases_the_restart_guard() {
    let (release, wait) = mpsc::channel();
    let mut export = Export {
        worker: Some(thread::spawn(move || {
            wait.recv().unwrap();
            Err("Recording changed.".into())
        })),
    };
    assert!(export.busy());
    assert!(export.poll().is_none());
    release.send(()).unwrap();
    while !export.worker.as_ref().unwrap().is_finished() {
        thread::yield_now();
    }
    assert!(export.poll().unwrap().contains("Recording changed."));
    assert!(!export.busy());
    assert!(export.poll().is_none());
}

#[test]
fn output_avoids_unrelated_files_and_automatic_folders() {
    let root = fixture("folders").root;
    let unrelated = root.join("other");
    fs::create_dir(&unrelated).unwrap();
    fs::write(unrelated.join("keep.txt"), b"keep").unwrap();
    assert!(clips_dir(&unrelated).is_err());
    assert_eq!(fs::read_dir(&unrelated).unwrap().count(), 1);
    assert_eq!(clips_dir(&root).unwrap(), root.join("Clips"));
    assert!(!root.join("automatic/Clips").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_reservations_cannot_overwrite_or_leave_incomplete_files() {
    let root = fixture("concurrent").root;
    let dir = clips_dir(&root).unwrap();
    let existing = dir.join("Clip 123-1.mp4");
    fs::write(&existing, b"keep").unwrap();
    let (a, first) = encode::reserve(&dir, 123).unwrap();
    let (b, second) = encode::reserve(&dir, 123).unwrap();
    assert_ne!(a, b);
    assert!(File::create(&a).is_err());
    drop((first, second));
    assert!(!a.exists() && !b.exists());
    assert_eq!(fs::read(&existing).unwrap(), b"keep");
    fs::remove_dir_all(root).unwrap();
}

fn probe(path: &Path) -> serde_json::Value {
    let output = Command::new("ffprobe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

fn decode(path: &Path, args: &[&str]) -> Vec<u8> {
    let result = Command::new(roundcheck::ffmpeg::find().unwrap())
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args(args)
        .arg("pipe:1")
        .output()
        .unwrap();
    assert!(result.status.success());
    result.stdout
}

#[test]
#[ignore = "requires FFmpeg with libx264 and ffprobe"]
fn exports_verified_mp4_with_optional_audio_and_timed_text() {
    for sound in [true, false] {
        let mut request = fixture(if sound { "audio" } else { "silent" });
        let root = request.root.clone();
        let video = request.csv.with_file_name("replay.mp4");
        let mut cmd = Command::new(roundcheck::ffmpeg::find().unwrap());
        cmd.creation_flags(CREATE_NO_WINDOW).args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=160x90:r=30:d=12,drawbox=color=white:t=fill:enable='gte(t,3)'",
        ]);
        if sound {
            cmd.args(["-f", "lavfi", "-i", "sine=f=500:r=48000:d=12"]);
        } else {
            request.subtitles = false;
            request.compact = true;
            request.offsets[1].1 = -60;
            request.selection = Selection::Sample(
                observations::read_log(&request.csv)
                    .unwrap()
                    .capture
                    .unwrap(),
                1,
                vec![],
            );
        }
        assert!(
            cmd.args([
                "-metadata",
                "title=private-title",
                "-metadata:s:v:0",
                "handler_name=private-stream",
                "-c:v",
                "libx264",
                "-n"
            ])
            .arg(&video)
            .status()
            .unwrap()
            .success()
        );
        let original = fs::read(&video).unwrap();
        let starts_after_white_transition = request.offsets[1].1 > 0;
        let output = request.save().unwrap();
        assert_eq!(output.parent().unwrap(), root.join("Clips"));
        let info = probe(&output);
        assert!(!info.to_string().contains("private-"));
        let frame = decode(
            &output,
            &[
                "-frames:v",
                "1",
                "-vf",
                "scale=1:1",
                "-pix_fmt",
                "gray",
                "-f",
                "rawvideo",
            ],
        );
        assert_eq!(frame.len(), 1);
        assert_eq!(frame[0] > 128, starts_after_white_transition);
        let streams = info["streams"].as_array().unwrap();
        assert_eq!(streams[0]["codec_name"], "h264");
        assert!(
            (streams[0]["duration"]
                .as_str()
                .unwrap()
                .parse::<f64>()
                .unwrap()
                - 8.)
                .abs()
                < 0.04
        );
        if sound {
            assert_eq!(streams.len(), 3);
            assert_eq!(streams[1]["codec_name"], "aac");
            assert_eq!(streams[2]["codec_name"], "mov_text");
            let pcm = decode(&output, &["-map", "0:a:0", "-t", "0.1", "-f", "s16le"]);
            assert!(
                pcm.as_chunks::<2>()
                    .0
                    .iter()
                    .any(|&v| i16::from_le_bytes(v) > 1024)
            );
            let srt = decode(&output, &["-map", "0:s:0", "-f", "srt"]);
            let cues = String::from_utf8(srt).unwrap();
            assert!(cues.contains("00:00:03,000 --> 00:00:04,000"));
            assert!(cues.contains("390 HP"));
        } else {
            assert_eq!(streams.len(), 1);
        }
        assert_eq!(fs::read(&video).unwrap(), original);
        let dir = root.join("Clips");
        let bad = root.join("invalid.mp4");
        fs::write(&bad, b"invalid").unwrap();
        assert!(
            encode::save(&dir, &bad, 0., 8., None, false)
                .unwrap_err()
                .contains("FFmpeg failed")
        );
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
