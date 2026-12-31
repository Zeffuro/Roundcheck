use super::*;

#[test]
#[ignore = "requires FFmpeg and a dedicated ROUNDCHECK_LIVE_FIXTURE scratch root"]
fn failed_mux_leaves_decodable_match_only() {
    let exe = roundcheck::ffmpeg::find().unwrap();
    let root = PathBuf::from(std::env::var_os("ROUNDCHECK_LIVE_FIXTURE").unwrap());
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let mut parts = Segments::new(&root).unwrap();
    let mut cmd = command(&exe);
    cmd.args([
        "-nostdin",
        "-progress",
        "pipe:2",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x90:r=30:d=5",
        "-c:v",
        "libx264",
        "-g",
        "30",
        "-bf",
        "0",
        "-f",
        "segment",
        "-segment_time",
        "1",
        "-reset_timestamps",
        "1",
    ])
    .arg(parts.dir.join("s%d.mp4"));
    Session::launch(cmd).unwrap().complete().unwrap();
    parts.poll(0, true).unwrap();
    assert_eq!(parts.closed, 5);
    let clip = Clip::new(&root, 1, false).unwrap();
    let dir = clip.dir.clone();
    parts
        .submit(&root.join("missing.exe"), clip, Instant::now(), 3)
        .unwrap();
    assert!(parts.writer.finish().is_err());
    drop(parts);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    assert!(!dir.join("partial.mp4").exists());
    assert!(!dir.join("replay.mp4").exists());
    let list = dir.join("segments.ffconcat");
    assemble(
        &exe,
        &list,
        &root.join("recovered.mp4"),
        None,
        &OnceLock::new(),
    )
    .unwrap();
}

#[test]
fn full_writer_queue_retains_only_the_requested_matches() {
    let root = std::env::temp_dir().join(queue::id());
    fs::create_dir(&root).unwrap();
    let mut parts = Segments::new(&root).unwrap();
    let buffer = parts.dir.clone();
    parts.writer = Writer::delayed().unwrap();
    for n in 0..10u8 {
        fs::write(parts.path(n.into()), [n]).unwrap();
    }
    parts.poll(0, false).unwrap();
    let mut dirs = vec![];
    for start in [1, 3, 5, 7] {
        let clip = Clip::new(&root, start, false).unwrap();
        let dir = clip.dir.clone();
        parts
            .submit(&root.join("missing.exe"), clip, Instant::now(), start + 1)
            .unwrap();
        if start == 1 {
            let at = Instant::now();
            while !dir.join("segments.ffconcat").exists() {
                assert!(at.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(10));
            }
        }
        dirs.push((dir, start));
    }
    assert!(parts.writer.overloaded);
    assert!(dirs[3].0.join("segments.ffconcat").is_file());
    assert!(parts.writer.finish().is_err());
    drop(parts);
    assert!(!buffer.exists());
    for (dir, n) in dirs {
        let name = format!("s{n:08}.mp4");
        let list = dir.join("segments.ffconcat");
        assert_eq!(
            fs::read_to_string(&list).unwrap(),
            format!("ffconcat version 1.0\nfile {name}\n")
        );
        assert_eq!(fs::read(dir.join(&name)).unwrap(), [n as u8]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_file(list).unwrap();
        fs::remove_file(dir.join(name)).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    fs::remove_dir(root).unwrap();
}
