use super::{Result, Session, command, valid_header};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) fn filter(video: Instant, audio: Instant) -> String {
    let samples = |start: Instant, end: Instant| {
        (end.duration_since(start).as_nanos() * 48_000 + 500_000_000) / 1_000_000_000
    };
    if audio < video {
        format!(
            "atrim=start_sample={},asetpts=PTS-STARTPTS,apad",
            samples(audio, video)
        )
    } else {
        format!("adelay={}S:all=1,apad", samples(video, audio))
    }
}

pub(super) fn combine(
    exe: &Path,
    video: &Path,
    start: Instant,
    pcm: &Path,
    first: Instant,
) -> Result<PathBuf> {
    let out = video.with_file_name("joined.mp4");
    let file = File::create_new(&out)?;
    let mut cmd = command(exe);
    cmd.args([
        "-nostdin",
        "-nostats",
        "-xerror",
        "-progress",
        "pipe:2",
        "-i",
    ])
    .arg(video)
    .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
    .arg(pcm)
    .args([
        "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a", "128k", "-af",
    ])
    .arg(filter(start, first))
    .args(["-shortest", "-f", "mp4", "fd:"])
    .stdout(file);
    if let Err(error) = Session::mux(cmd).and_then(|_| valid_header(&out)) {
        if let Err(cleanup) = std::fs::remove_file(&out) {
            eprintln!("Could not remove incomplete audio output. {cleanup}");
        }
        return Err(error);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn aligns_stereo_by_sample_before_padding_to_video_length() {
        let first = Instant::now();
        let later = first + Duration::from_millis(125);
        assert_eq!(filter(first, later), "adelay=6000S:all=1,apad");
        assert_eq!(
            filter(later, first),
            "atrim=start_sample=6000,asetpts=PTS-STARTPTS,apad"
        );
    }
}
