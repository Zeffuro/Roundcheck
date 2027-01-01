use super::*;

pub(super) fn movie() -> Vec<u8> {
    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [size.as_slice(), kind, body].concat()
    }
    fn words(kind: &[u8; 4], data: &[u32]) -> Vec<u8> {
        let body: Vec<_> = data.iter().flat_map(|v| v.to_be_bytes()).collect();
        atom(kind, &body)
    }
    let ftyp = atom(b"ftyp", b"isom\0\0\0\0isom");
    let offset = ftyp.len() as u32 + 8;
    let mut entry = [0; 78];
    entry[24..26].copy_from_slice(&1280u16.to_be_bytes());
    entry[26..28].copy_from_slice(&720u16.to_be_bytes());
    let config = atom(b"avcC", &[1, 100, 0, 32, 255, 224, 0]);
    let sample = atom(b"avc1", &[entry.as_slice(), &config].concat());
    let desc = [[0, 0, 0, 0, 0, 0, 0, 1].to_vec(), sample].concat();
    let table = [
        atom(b"stsd", &desc),
        words(b"stts", &[0, 1, 2, 1]),
        words(b"stsz", &[0, 0, 2, 300, 212]),
        words(b"stsc", &[0, 1, 1, 2, 1]),
        words(b"stco", &[0, 1, offset]),
    ]
    .concat();
    let media = [
        words(b"mdhd", &[0, 0, 0, 60, 2, 0]),
        atom(b"hdlr", b"\0\0\0\0\0\0\0\0vide"),
        atom(b"minf", &atom(b"stbl", &table)),
    ]
    .concat();
    let mut clock = [0; 25];
    clock[3..5].copy_from_slice(&[60, 2]);
    let movie = [
        words(b"mvhd", &clock),
        atom(b"trak", &atom(b"mdia", &media)),
    ]
    .concat();
    [ftyp, atom(b"mdat", &[1; 512]), atom(b"moov", &movie)].concat()
}

#[test]
fn receipt_with_only_a_file_type_header_keeps_the_job_pending() {
    let t = Temp::new("header-only");
    let (_, mut q) = queued(&t, false);
    let key = "d".repeat(32);
    q.jobs[0].begin();
    q.checkpoint(Phase::Verifying, Some(&key)).unwrap();
    let dir = output(&q.jobs[0], &key);
    let journal = journal::Queue::path(&t.0);
    let saved = fs::read(&journal).unwrap();
    let mut bytes = [0; 512];
    bytes[4..8].copy_from_slice(b"ftyp");
    let path = dir.join("replay.mp4");
    fs::write(&path, bytes).unwrap();
    let auto = restart(&t);
    assert_eq!(auto.queue.jobs.len(), 1);
    assert!(auto.paused);
    assert_eq!(t.store().stats(), (0, 0, 0));
    assert_eq!(fs::read(journal).unwrap(), saved);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn recovery_before_observation_id_rejects_truncation_and_invalid_video_tables() {
    let t = Temp::new("broken-movie");
    let (_, mut q) = queued(&t, false);
    q.jobs[0].begin();
    q.jobs[0].started = Some(1);
    q.save().unwrap();
    let path = output(&q.jobs[0], &"c".repeat(32)).join("replay.mp4");
    let valid = movie();
    let mut broken = vec![valid[..512].to_vec(), valid[..valid.len() - 1].to_vec()];
    for (tag, skip, value) in [
        (b"vide", 0, *b"soun"),
        (b"avcC", 0, *b"free"),
        (b"mvhd", 16, [0; 4]),
        (b"stsz", 20, 213u32.to_be_bytes()),
        (b"stco", 12, [0xff; 4]),
        (b"stsc", 16, [0; 4]),
        (b"stts", 12, 3u32.to_be_bytes()),
    ] {
        let mut bytes = valid.clone();
        let at = bytes.windows(4).position(|w| w == tag).unwrap() + skip;
        bytes[at..at + 4].copy_from_slice(&value);
        broken.push(bytes);
    }
    for bytes in broken {
        fs::write(&path, &bytes).unwrap();
        assert_eq!(restart(&t).queue.jobs.len(), 1);
        assert_eq!(t.store().stats(), (0, 0, 0));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, valid).unwrap();
    let writer = File::options().write(true).open(&path).unwrap();
    assert_eq!(restart(&t).queue.jobs.len(), 1);
    drop(writer);
    assert!(restart(&t).queue.jobs.is_empty());
}

#[test]
#[ignore = "requires FFmpeg with libx264, libaom and AAC"]
fn completed_encodes_recover_only_with_the_last_box_intact() {
    let exe = roundcheck::ffmpeg::find().unwrap();
    for codec in ["libx264", "libaom-av1"] {
        let t = Temp::new(codec);
        let (_, mut q) = queued(&t, false);
        let key = "a".repeat(32);
        q.jobs[0].begin();
        q.checkpoint(Phase::Verifying, Some(&key)).unwrap();
        let path = output(&q.jobs[0], &key).join("replay.mp4");
        let mut cmd = std::process::Command::new(&exe);
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=s=1280x720:r=60:d=0.5",
        ]);
        if codec == "libaom-av1" {
            cmd.args([
                "-f",
                "lavfi",
                "-i",
                "anullsrc=d=0.5",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
                "-cpu-used",
                "8",
            ]);
        }
        let status = cmd.args(["-c:v", codec, "-y"]).arg(&path).status().unwrap();
        assert!(status.success());
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(restart(&t).queue.jobs.len(), 1);
        fs::write(&path, &bytes).unwrap();
        assert!(restart(&t).queue.jobs.is_empty());
        assert_eq!(t.store().stats(), (1, bytes.len() as u64, 0));
    }
}
