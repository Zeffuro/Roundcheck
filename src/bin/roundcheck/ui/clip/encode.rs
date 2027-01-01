use super::*;
use std::{
    io::Write,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    ptr::{from_ref, null},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    },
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

fn discard(file: &File, delete: bool) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            from_ref(&info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn reserve(dir: &Path, stamp: u128) -> io::Result<(PathBuf, File)> {
    let mut suffix = 1;
    loop {
        let path = dir.join(format!("Clip {stamp}-{suffix}.mp4"));
        match File::options()
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .write(true)
            .share_mode(0)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                discard(&file, true)?;
                return Ok((path, file));
            }
            // Windows can deny access while another export has deletion pending.
            Err(e)
                if suffix < 32
                    && matches!(
                        e.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
                    ) =>
            {
                suffix += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

pub(super) enum Captions {
    Track(String),
    Burned(String),
}

const SCALE: &str = r"scale=-2:min(720\,ih):flags=lanczos";

fn burn_filter(cues: &str, compact: bool) -> Outcome<String> {
    if cues.is_empty()
        || !cues
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" \n:,-+>?".contains(&b))
    {
        return Err("Cannot render analysis subtitles for this clip.".into());
    }
    // FFmpeg opens the subtitle source twice. Keep the generated SRT in a reusable data URL.
    let mut filter = String::new();
    if compact {
        filter.push_str(SCALE);
        filter.push(',');
    }
    filter.push_str(r"subtitles='data\:text/plain,");
    filter.push_str(&cues.replace(':', r"\:"));
    filter.push_str("':force_style='Bold=1,Fontsize=16,Outline=1,MarginV=12'");
    Ok(filter)
}

#[test]
fn burn_filter_rejects_empty_cues_and_filter_syntax() {
    for bad in [
        "",
        "P1 ' ,hflip",
        "P2 \\N",
        "{\\pos(0,0)}",
        "[in];movie=x",
        "P1\0",
    ] {
        assert!(burn_filter(bad, false).is_err());
    }
    assert!(burn_filter("1\n00:00:00,000 --> 00:00:01,000\nP1 5P+K  P2 ?\n", true).is_ok());
}

pub(super) fn save(
    dir: &Path,
    video: &Path,
    start: f64,
    length: f64,
    captions: Option<Captions>,
    compact: bool,
) -> Outcome<PathBuf> {
    let exe = roundcheck::ffmpeg::find().ok_or("Run Install FFmpeg.cmd to export clips.")?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(exe.parent().ok_or("Cannot locate FFmpeg.")?)
        .env_remove("FFREPORT")
        .args([
            "-hide_banner",
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-abort_on",
            "empty_output_stream",
            "-ss",
        ])
        .arg(format!("{start:.6}"))
        .args([
            "-threads",
            "4",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-i",
        ])
        .arg(video);
    if matches!(captions, Some(Captions::Track(_))) {
        cmd.args(["-f", "srt", "-protocol_whitelist", "pipe", "-i", "pipe:0"]);
    }
    cmd.args(["-map", "0:V:0", "-map", "0:a:0?"]);
    if compact && !matches!(captions, Some(Captions::Burned(_))) {
        cmd.args(["-vf", SCALE]);
    }
    let input = match captions {
        Some(Captions::Track(cues)) => {
            cmd.args(["-map", "1:s:0", "-c:s", "mov_text", "-disposition:s:0", "0"]);
            Some(cues)
        }
        Some(Captions::Burned(cues)) => {
            cmd.args(["-/filter:v", "pipe:0"]);
            Some(burn_filter(&cues, compact)?)
        }
        None => None,
    };
    if compact {
        cmd.args(["-maxrate:v", "6800k", "-bufsize:v", "4500k"]);
    }
    cmd.args([
        "-map_metadata",
        "-1",
        "-map_metadata:s",
        "-1",
        "-map_chapters",
        "-1",
        "-fflags",
        "+bitexact",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-preset",
        "veryfast",
        "-crf",
        if compact { "22" } else { "20" },
        "-threads:v",
        "4",
        "-c:a",
        "aac",
        "-b:a",
        "160k",
        "-t",
    ])
    .arg(format!("{length:.6}"))
    .args(["-f", "mp4", "fd:"]);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let (path, output) = reserve(dir, stamp).map_err(|e| format!("Cannot create clip. {e}"))?;
    // Give FFmpeg the exclusive handle so it never reopens a name or replaces a file.
    cmd.stdout(output.try_clone().map_err(|e| e.to_string())?);
    run(cmd, input)?;
    output
        .sync_all()
        .map_err(|e| format!("Cannot finish clip. {e}"))?;
    let actual = movie_seconds(&output).ok_or("FFmpeg did not produce a valid MP4.")?;
    if (actual - length).abs() > 0.15 {
        return Err("Clip duration did not match the recording.".into());
    }
    discard(&output, false).map_err(|e| format!("Cannot save clip. {e}"))?;
    Ok(path)
}

fn run(mut cmd: Command, input: Option<String>) -> Outcome<()> {
    let failed = |e| format!("Cannot start FFmpeg. {e}");
    let job = job().map_err(failed)?;
    let mut child = cmd
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Err(e) = resume(&job, &child) {
        if child.kill().is_ok() {
            let _ = child.wait();
        }
        return Err(failed(e));
    }
    let stdin = child.stdin.take();
    let (done, wait) = mpsc::channel::<()>();
    let (result, written, expired) = thread::scope(|s| {
        let timer = s.spawn(move || {
            let expired = wait.recv_timeout(Duration::from_secs(120)).is_err();
            drop(job);
            expired
        });
        let writer = s.spawn(move || match (stdin, input) {
            (Some(mut pipe), Some(text)) => pipe.write_all(text.as_bytes()).is_ok(),
            (_, None) => true,
            _ => false,
        });
        let result = child.wait_with_output();
        let _ = done.send(());
        (
            result,
            writer.join().unwrap_or(false),
            timer.join().unwrap_or(true),
        )
    });
    if expired {
        return Err("FFmpeg timed out.".into());
    }
    let output = result.map_err(|e| format!("Cannot finish FFmpeg. {e}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        if detail.contains("No such filter: 'subtitles'")
            || detail.contains("Unrecognized option '/filter:v'")
        {
            return Err("Burned-in subtitles require a recent FFmpeg with libass. Try switchable subtitles or run Install FFmpeg.cmd.".into());
        }
        let line = detail
            .lines()
            .next()
            .unwrap_or("Check the recording and available disk space.");
        return Err(format!(
            "FFmpeg failed. {}",
            line.chars().take(160).collect::<String>()
        ));
    }
    if !written {
        return Err("Cannot write subtitles.".into());
    }
    Ok(())
}

fn job() -> io::Result<OwnedHandle> {
    let raw = unsafe { CreateJobObjectW(null(), null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

// Assign the suspended process before a PATH shim can start its own child.
fn resume(job: &OwnedHandle, child: &Child) -> io::Result<()> {
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while ok != 0 {
        if entry.th32OwnerProcessID == child.id() {
            let access = THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION;
            let raw = unsafe { OpenThread(access, 0, entry.th32ThreadID) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
            if unsafe { GetProcessIdOfThread(handle.as_raw_handle()) } == child.id()
                && unsafe { ResumeThread(handle.as_raw_handle()) } == 1
            {
                return Ok(());
            }
            break;
        }
        ok = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    Err(io::Error::other("Could not resume FFmpeg."))
}
