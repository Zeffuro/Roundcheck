use super::super::{Format, command};
use super::*;
use crate::{quality::Quality, queue};
use std::process::Stdio;

#[test]
fn closed_parent_pipes_do_not_abort_reporting() {
    use std::process::Command;
    const KEY: &str = "ROUNDCHECK_CLOSED_PIPE_TEST";
    if std::env::var_os(KEY).is_some() {
        println!("\nreporter ready");
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        println!("Live saved {}", queue::id());
        eprintln!("Live video writer stopped.");
        std::process::exit(0);
    }
    let module = module_path!().split_once("::").unwrap().1;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("{module}::closed_parent_pipes_do_not_abort_reporting"),
            "--nocapture",
        ])
        .env(KEY, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let ready = io::BufReader::new(child.stdout.take().unwrap())
        .lines()
        .any(|line| line.unwrap() == "reporter ready");
    drop(child.stderr.take());
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert!(ready);
}

#[test]
fn respects_marker_and_holds_queue_lock() {
    let dir = std::env::temp_dir().join(queue::id());
    fs::create_dir(&dir).unwrap();
    assert!(lock(&dir).is_err());
    let marker = dir.join(".roundcheck-v1");
    fs::write(&marker, b"existing").unwrap();
    let (guard, live) = lock(&dir).unwrap();
    assert!(lock(&dir).is_err());
    drop(guard);
    assert_eq!(fs::read(&marker).unwrap(), b"existing");
    fs::remove_dir(live).unwrap();
    fs::remove_file(marker).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn commands_are_line_based_and_eof_disconnects() {
    let rx = commands(&b"ignore\nend\r\n"[..]).unwrap();
    rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn never_opens_a_different_process_or_empty_audio_target() {
    assert!(Source::open(std::process::id()).is_err());
    assert!(rolling::Stream::start(0).is_err());
}

#[test]
#[ignore = "requires FFmpeg and ROUNDCHECK_HUD_VIDEO pointing to a single unmasked match"]
fn recorded_match() {
    let path = PathBuf::from(std::env::var_os("ROUNDCHECK_HUD_VIDEO").unwrap());
    let mut cmd = command(&roundcheck::ffmpeg::find().unwrap());
    cmd.args(["-nostdin", "-progress", "pipe:2", "-hwaccel", "auto", "-i"])
        .arg(path)
        .args([
            "-vf",
            "fps=5,scale=480:270,crop=480:60:0:0,format=rgb24",
            "-an",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped());
    let mut session = Session::launch(cmd).unwrap();
    let mut output = session.output().unwrap();
    let mut frame = vec![0; hud::BYTES];
    let mut d = Detector::default();
    let mut events = vec![];
    let mut visible = 0;
    while output.read_exact(&mut frame).is_ok() {
        let sight = hud::detect(&frame);
        visible += u64::from(sight != Hud::Absent);
        if let Some(event) = d.sample(sight) {
            events.push((d.tick, event));
        }
    }
    session.complete().unwrap();
    println!("{} visible / {} samples, {events:?}", visible, d.tick);
    assert!(matches!(events.as_slice(), [(1..=30, Event::Start(0..=1))]));
    assert!(visible * 2 > d.tick);
    assert!(matches!(d.end(), Some(Event::End(_))));
}

#[test]
#[ignore = "requires FFmpeg and a dedicated ROUNDCHECK_LIVE_FIXTURE scratch root"]
fn segmented_capture() {
    let dir = PathBuf::from(std::env::var_os("ROUNDCHECK_LIVE_FIXTURE").unwrap());
    fs::create_dir(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let encoder = std::env::var("ROUNDCHECK_LIVE_ENCODER").unwrap_or("libx264".into());
    let mut plan = Prepared {
        exe: roundcheck::ffmpeg::find().unwrap(),
        format: Format::new((480, 30), Quality::Compact).unwrap(),
        encoder: super::super::choices(&encoder).unwrap()[0],
    };
    plan.format.mask_hud = true;
    let mut source = String::from("color=c=black:s=480x270:r=30,format=bgra");
    for (x, y, w, h, color) in [
        (231, 31, 16, 6, "0xEEDD77"),
        (196, 18, 18, 6, "0xC01022"),
        (265, 18, 18, 6, "0xC01022"),
        (104, 28, 112, 8, "0xF5B59D"),
        (264, 28, 112, 8, "0xF5B59D"),
    ] {
        source.push_str(&format!(",drawbox=x={x}:y={y}:w={w}:h={h}:color={color}:t=fill:enable='between(t,8,12)+between(t,15,18)+between(t,21,25)+gte(t,35)'"));
    }
    source.push_str(",drawbox=x=0:y=160:w=iw:h=60:color=white:t=fill:enable='between(t,4,5)',scale=854:480,format=bgra,realtime=speed=3");
    let mut stream = Monitor::start(&plan, &dir, &source, None).unwrap();
    stream.parts.writer = segments::Writer::delayed().unwrap();
    while stream.detector.tick < 39 * hud::HZ {
        stream.poll().unwrap();
        if stream.detector.tick == 7 * hud::HZ {
            assert!(stream.clip.is_none());
            assert!(stream.parts.oldest >= 1);
        }
        if stream.detector.tick == 17 * hud::HZ
            && stream.clip.as_ref().is_some_and(|c| c.end.is_none())
        {
            let first = stream.clip.as_mut().unwrap();
            assert_eq!(first.start, 3);
            first.audio =
                Some(rolling::Clip::fixture(&first.dir, stream.session.first().unwrap()).unwrap());
            stream.end();
        }
    }
    assert!(stream.clip.is_some());
    assert_eq!(
        fs::read_dir(&dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().len() == 32)
            .count(),
        3
    );
    stream.stop().unwrap();
    let paths = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 3);
    let mut durations = vec![];
    for path in paths {
        assert_eq!(path.file_name().unwrap().len(), 32);
        assert!(path.join("replay.mp4").is_file());
        assert_eq!(fs::read_dir(&path).unwrap().count(), 2);
        let bars: Vec<[u8; 2]> =
            serde_json::from_slice(&fs::read(path.join("health.json")).unwrap()).unwrap();
        assert!(bars.len() >= 4 * hud::HZ as usize && bars.len() <= 15 * hud::HZ as usize);
        let mut cmd = command(&plan.exe);
        cmd.args(["-nostdin", "-xerror", "-progress", "pipe:2", "-i"])
            .arg(path.join("replay.mp4"))
            .args([
                "-vf",
                "fps=1,scale=48:27,format=gray",
                "-an",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped());
        let mut session = Session::launch(cmd).unwrap();
        let mut data = vec![];
        session.output().unwrap().read_to_end(&mut data).unwrap();
        session.complete().unwrap();
        let (frames, tail) = data.as_chunks::<{ 48 * 27 }>();
        assert!(tail.is_empty());
        durations.push(frames.len());
        assert!(frames.iter().all(|f| f[..48 * 5].iter().all(|v| *v < 20)));
        if frames.len() == 14 {
            assert!(frames[1][48 * 19 + 20] > 220);
            let mut cmd = command(&plan.exe);
            cmd.args(["-nostdin", "-xerror", "-progress", "pipe:2", "-i"])
                .arg(path.join("replay.mp4"))
                .args(["-map", "0:v", "-map", "0:a", "-f", "null", "-"]);
            Session::launch(cmd).unwrap().complete().unwrap();
        }
    }
    durations.sort();
    assert_eq!(durations, [9, 10, 14]);
}
