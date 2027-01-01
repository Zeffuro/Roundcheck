use super::{HEIGHT, WIDTH};
use std::{
    fs::File,
    io::{self, Read},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{from_ref, null},
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, GetProcessIdOfThread, OpenThread, ResumeThread,
            THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

const FAILED: &str = "Could not decode this recording.";
const START_FAILED: &str = "Could not start FFmpeg.";
pub(super) const PCM_FRAMES: usize = 480;
pub(super) type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
pub(super) enum Track {
    Video,
    Audio { half_speed: bool },
}

pub(super) struct Stream {
    _job: Arc<OwnedHandle>,
    pub frames: Receiver<Result<Option<Vec<u8>>>>,
}

#[cfg(test)]
use roundcheck::ffmpeg::executable;
use roundcheck::ffmpeg::{find, local};

fn job() -> Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(START_FAILED);
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(START_FAILED);
    }
    Ok(job)
}

// Keep PATH shims suspended until the job also covers any decoder they start.
fn resume(job: &OwnedHandle, child: &Child) -> Result<()> {
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(START_FAILED);
    }
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(START_FAILED);
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut id = None;
    let mut ok = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while ok != 0 {
        if entry.th32OwnerProcessID == child.id() && id.replace(entry.th32ThreadID).is_some() {
            return Err(START_FAILED);
        }
        ok = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
        return Err(START_FAILED);
    }
    let access = THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION;
    let thread = unsafe { OpenThread(access, 0, id.ok_or(START_FAILED)?) };
    if thread.is_null() {
        return Err(START_FAILED);
    }
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
    if unsafe { GetProcessIdOfThread(thread.as_raw_handle()) } != child.id()
        || unsafe { ResumeThread(thread.as_raw_handle()) } != 1
    {
        return Err(START_FAILED);
    }
    Ok(())
}

fn input(path: &Path) -> Result<File> {
    const MISSING: &str = "Recording unavailable.";
    if !local(path)
        || !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("replay.mp4"))
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(MISSING);
    }
    let path = path.canonicalize().map_err(|_| MISSING)?;
    if !local(&path) {
        return Err(MISSING);
    }
    File::open(path).map_err(|_| MISSING)
}

fn decode(
    path: &Path,
    start: u64,
    track: Track,
    job: Weak<OwnedHandle>,
    tx: &SyncSender<Result<Option<Vec<u8>>>>,
) -> Result<()> {
    let file = input(path)?;
    let exe = find().ok_or("Run Install FFmpeg.cmd for video preview.")?;
    let job = job.upgrade().ok_or(START_FAILED)?;
    let mut command = Command::new(&exe);
    command
        .current_dir(exe.parent().ok_or(START_FAILED)?)
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .env_remove("FFREPORT")
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-xerror",
            "-ss",
        ])
        .arg(format!("{:.6}", start as f64 / 60.0))
        .args([
            "-threads",
            "4",
            "-protocol_whitelist",
            "fd",
            "-f",
            "mov",
            "-i",
            "fd:",
        ])
        .args(["-sn", "-dn", "-filter_threads", "2"]);
    match track {
        Track::Video => {
            let scale = format!("fps=60:start_time=0,scale={WIDTH}:{HEIGHT}:flags=bilinear");
            command.args([
                "-map", "0:v:0", "-an", "-vf", &scale, "-pix_fmt", "bgra", "-threads", "1", "-f",
                "rawvideo",
            ]);
        }
        Track::Audio { half_speed } => {
            command.args(["-map", "0:a:0", "-vn"]);
            if half_speed {
                command.args(["-af", "atempo=0.5"]);
            }
            command.args(["-ar", "48000", "-ac", "2", "-f", "s16le"]);
        }
    }
    let mut child = command.arg("pipe:1").spawn().map_err(|_| START_FAILED)?;
    if let Err(error) = resume(&job, &child) {
        if child.kill().is_ok() {
            let _ = child.wait();
        }
        return Err(error);
    }
    // The stream now owns the only job handle. Closing it interrupts blocked reads.
    drop(job);
    let mut stdout = child.stdout.take().ok_or(FAILED)?;
    loop {
        let chunk = match track {
            Track::Video => read_frame(&mut stdout),
            Track::Audio { .. } => read_pcm(&mut stdout),
        };
        let Some(bytes) = chunk.map_err(|_| FAILED)? else {
            break;
        };
        tx.send(Ok(Some(bytes))).map_err(|_| FAILED)?;
    }
    if !child.wait().is_ok_and(|status| status.success()) {
        return Err(FAILED);
    }
    Ok(())
}

fn read_pcm(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::with_capacity(PCM_FRAMES * 4);
    reader
        .take((PCM_FRAMES * 4) as u64)
        .read_to_end(&mut bytes)?;
    if !bytes.len().is_multiple_of(4) {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok((!bytes.is_empty()).then_some(bytes))
}

fn read_frame(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut pixels = vec![0; (WIDTH * HEIGHT * 4) as usize];
    let count = reader.read(&mut pixels)?;
    if count == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut pixels[count..])?;
    Ok(Some(pixels))
}

pub(super) fn start(path: PathBuf, frame: u64, track: Track) -> Result<(Stream, JoinHandle<()>)> {
    let (tx, frames) = mpsc::sync_channel(3);
    let handle = Arc::new(job()?);
    let job = Arc::downgrade(&handle);
    let worker = thread::Builder::new()
        .spawn(move || {
            let result = decode(&path, frame, track, job, &tx);
            let _ = tx.send(result.map(|()| None));
        })
        .map_err(|_| START_FAILED)?;
    Ok((
        Stream {
            _job: handle,
            frames,
        },
        worker,
    ))
}

#[cfg(test)]
pub(super) fn fixture(frames: Receiver<Result<Option<Vec<u8>>>>) -> Stream {
    Stream {
        _job: Arc::new(job().unwrap()),
        frames,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_partial_frames_and_distinguishes_clean_end() {
        assert!(read_frame(&mut io::empty()).unwrap().is_none());
        assert_eq!(
            read_frame(&mut &[1, 2, 3][..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn audio_keeps_short_final_blocks_but_rejects_split_stereo_samples() {
        let bytes = vec![1; 480 * 4 + 8];
        let mut input = bytes.as_slice();
        assert_eq!(read_pcm(&mut input).unwrap().unwrap().len(), 480 * 4);
        assert_eq!(read_pcm(&mut input).unwrap().unwrap(), [1; 8]);
        assert!(read_pcm(&mut input).unwrap().is_none());
        assert_eq!(
            read_pcm(&mut &[1, 2][..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    #[ignore = "Set ROUNDCHECK_PREVIEW_VIDEO to a replay.mp4 with over 101 seconds of audio"]
    fn half_speed_pcm_spans_twice_the_remaining_time_after_seek() {
        let path = PathBuf::from(std::env::var_os("ROUNDCHECK_PREVIEW_VIDEO").unwrap());
        let remaining = |half_speed| {
            let (stream, worker) = start(path.clone(), 6001, Track::Audio { half_speed }).unwrap();
            let mut frames = 0;
            while let Some(pcm) = stream
                .frames
                .recv_timeout(super::super::TIMEOUT)
                .unwrap()
                .unwrap()
            {
                frames += pcm.len() / 4;
            }
            worker.join().unwrap();
            frames
        };
        let normal = remaining(false);
        assert!(normal > 24000);
        assert!(remaining(true).abs_diff(2 * normal) < 4800);
    }

    #[test]
    fn rejects_nonlocal_and_relative_sources_before_access() {
        for path in [
            r".\replay.mp4",
            r"\\server\share\replay.mp4",
            "https://example.invalid/replay.mp4",
            r"C:replay.mp4",
        ] {
            assert!(!local(Path::new(path)));
            assert!(input(Path::new(path)).is_err());
            assert!(executable(Path::new(path), None).is_none());
        }
    }
}
