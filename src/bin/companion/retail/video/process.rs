use super::super::{Handle, snapshot};
use super::{Result, pad, progress};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::{from_ref, null},
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, GetLastError, HANDLE},
    System::{
        Diagnostics::ToolHelp::{TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next},
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, GetProcessIdOfThread, OpenThread, ResumeThread,
            THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(8);

fn recorder_job() -> io::Result<Handle> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = Handle(handle);
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.0,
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

// A PATH shim can start its encoder immediately. Keep it suspended until both are covered.
fn assign_and_resume(job: HANDLE, child: &Child) -> Result<()> {
    if unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    // Stable std::process::Child does not expose the primary thread handle.
    let threads = snapshot(TH32CS_SNAPTHREAD, 0)?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut id = None;
    let mut ok = unsafe { Thread32First(threads.0, &mut entry) };
    while ok != 0 {
        if entry.th32OwnerProcessID == child.id() && id.replace(entry.th32ThreadID).is_some() {
            return Err("Multiple threads in suspended FFmpeg process.".into());
        }
        ok = unsafe { Thread32Next(threads.0, &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
        return Err(io::Error::last_os_error().into());
    }
    let id = id.ok_or("Missing FFmpeg primary thread.")?;
    let access = THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION;
    let thread = unsafe { OpenThread(access, 0, id) };
    if thread.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let thread = Handle(thread);
    if unsafe { GetProcessIdOfThread(thread.0) } != child.id() {
        return Err("Cannot verify FFmpeg thread ownership.".into());
    }
    match unsafe { ResumeThread(thread.0) } {
        1 => Ok(()),
        u32::MAX => Err(io::Error::last_os_error().into()),
        count => Err(format!("Unexpected FFmpeg thread suspend count {count}.").into()),
    }
}

#[derive(Default)]
struct Activity {
    first: OnceLock<Instant>,
    latest: Mutex<Option<Instant>>,
}

impl Activity {
    fn check(&self, spawned: Instant, now: Instant) -> Result<()> {
        if let Some(&first) = self.first.get() {
            let last = self.latest.lock().unwrap().unwrap_or(first).max(first);
            if now.duration_since(last) >= TIMEOUT {
                return Err("FFmpeg made no video frame progress for 8 seconds.".into());
            }
        } else if now.duration_since(spawned) >= TIMEOUT {
            return Err("FFmpeg did not receive a first video frame within 8 seconds.".into());
        }
        Ok(())
    }
}

pub(super) struct Session {
    child: Child,
    _job: Handle,
    spawned: Instant,
    activity: Arc<Activity>,
    reader: Option<JoinHandle<io::Result<Report>>>,
}

#[derive(Default)]
struct Report {
    frames: u64,
    end: bool,
    message: String,
}

impl Report {
    fn read(input: impl Read, activity: &Activity, live: bool) -> io::Result<Self> {
        let mut report = Self::default();
        let mut high = 0;
        for bytes in BufReader::new(input).split(b'\n') {
            let bytes = bytes?;
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim();
            if line == "rc_first=1" {
                if activity.first.set(Instant::now()).is_ok() && live {
                    progress::stage("Recording started");
                }
            } else if let Some(value) = line.strip_prefix("frame=") {
                report.frames = value.trim().parse().unwrap_or_default();
                if report.frames > high {
                    high = report.frames;
                    *activity.latest.lock().unwrap() = Some(Instant::now());
                }
            } else if line == "progress=end" {
                report.end = true;
            } else if !line.is_empty()
                && !line.starts_with("frame:")
                && line
                    .split_once('=')
                    .is_none_or(|(key, _)| key.contains(' '))
                && report.message.len() < 2048
            {
                report.message.extend(line.chars().take(512));
                report.message.push('\n');
            }
        }
        if live && (!report.end || report.frames == 0) {
            progress::stage("FFmpeg stopped without completing the video.");
        }
        Ok(report)
    }

    fn validate(&self, exit: ExitStatus, early: bool) -> Result<()> {
        if exit.success() && !early && self.end && self.frames > 0 {
            return Ok(());
        }
        let reason = if early { "stopped early" } else { "failed" };
        Err(format!(
            "FFmpeg {reason} ({exit}, {} frames). {}",
            self.frames,
            self.message.trim()
        )
        .into())
    }
}

impl Session {
    fn spawn(mut cmd: Command) -> Result<Self> {
        let job = recorder_job()?;
        let spawned = Instant::now();
        let mut child = cmd
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()
            .map_err(|error| format!("Cannot start FFmpeg: {error}"))?;
        if let Err(error) = assign_and_resume(job.0, &child) {
            if child.kill().is_ok() {
                let _ = child.wait();
            }
            return Err(format!("Cannot manage FFmpeg process: {error}").into());
        }
        Ok(Self {
            child,
            _job: job,
            spawned,
            activity: Arc::default(),
            reader: None,
        })
    }

    pub(super) fn help(mut cmd: Command) -> Result<String> {
        cmd.stdout(Stdio::piped());
        let mut session = Self::spawn(cmd)?;
        let stdout = session.child.stdout.take().unwrap();
        let reader = thread::Builder::new().spawn(move || {
            let mut help = String::new();
            stdout.take(65536).read_to_string(&mut help)?;
            Ok(Report {
                message: help,
                ..Default::default()
            })
        })?;
        session.reader = Some(reader);
        let (exit, report) = session.wait(false)?;
        if !exit.success() {
            return Err(format!("FFmpeg capability check failed: {exit}").into());
        }
        Ok(report.message)
    }

    pub(super) fn launch(mut cmd: Command) -> Result<Self> {
        cmd.stderr(Stdio::piped());
        let mut session = Self::spawn(cmd)?;
        let stderr = session.child.stderr.take().unwrap();
        let activity = session.activity.clone();
        let live = session.child.stdin.is_some() && session.child.stdout.is_none();
        session.reader =
            Some(thread::Builder::new().spawn(move || Report::read(stderr, &activity, live))?);
        Ok(session)
    }

    pub(super) fn output(&mut self) -> Option<std::process::ChildStdout> {
        self.child.stdout.take()
    }

    pub(super) fn stop_stream(&mut self) -> Result<()> {
        if self.reader.is_none() {
            return Err("FFmpeg already exited.".into());
        }
        self.quit();
        let (exit, report) = self
            .wait_for(true, Duration::from_secs(2), &OnceLock::new())
            .inspect_err(|_| {
                unsafe { TerminateJobObject(self._job.0, 1) };
            })?;
        report.validate(exit, false)
    }

    pub(super) fn first(&self) -> Option<Instant> {
        self.activity.first.get().copied()
    }

    pub(super) fn check(&mut self) -> Result<()> {
        if let Some(exit) = self.child.try_wait()? {
            if self.reader.as_ref().is_some_and(JoinHandle::is_finished) {
                let (_, report) = self.wait(true)?;
                return report.validate(exit, true);
            }
            return Err(format!("FFmpeg stopped early ({exit}).").into());
        }
        self.activity.check(self.spawned, Instant::now())
    }

    fn quit(&mut self) -> bool {
        self.child
            .stdin
            .take()
            .is_some_and(|mut pipe| pipe.write_all(b"q\n").is_ok())
    }

    fn wait(&mut self, live: bool) -> Result<(ExitStatus, Report)> {
        self.wait_for(live, TIMEOUT, &OnceLock::new())
    }

    fn wait_for(
        &mut self,
        live: bool,
        timeout: Duration,
        deadline: &OnceLock<Instant>,
    ) -> Result<(ExitStatus, Report)> {
        let start = Instant::now();
        loop {
            if let Some(exit) = self.child.try_wait()?
                && self.reader.as_ref().is_some_and(JoinHandle::is_finished)
            {
                let report = self
                    .reader
                    .take()
                    .unwrap()
                    .join()
                    .map_err(|_| "FFmpeg progress reader failed.")??;
                return Ok((exit, report));
            }
            if !live {
                pad::check()?;
            }
            if start.elapsed() >= timeout || deadline.get().is_some_and(|at| Instant::now() >= *at)
            {
                return Err("FFmpeg timed out.".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub(super) fn mux(cmd: Command) -> Result<()> {
        Self::mux_until(cmd, &OnceLock::new())
    }

    pub(super) fn mux_until(cmd: Command, deadline: &OnceLock<Instant>) -> Result<()> {
        if deadline.get().is_some_and(|at| Instant::now() >= *at) {
            return Err("Live finalization timed out.".into());
        }
        let mut session = Self::launch(cmd)?;
        let (exit, report) = session.wait_for(false, Duration::from_secs(60), deadline)?;
        report.validate(exit, false)
    }

    pub(super) fn complete(&mut self) -> Result<()> {
        if self.reader.is_none() {
            return Err("FFmpeg already exited.".into());
        }
        let live = self.child.stdin.is_some();
        let early = live && (self.child.try_wait()?.is_some() || !self.quit());
        let (exit, report) = self.wait(live)?;
        report.validate(exit, early)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.reader.is_some() && self.quit() {
            let _ = self.wait(true);
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, os::windows::process::ExitStatusExt, process};
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    #[test]
    fn requires_a_marker_then_advancing_frames_within_eight_seconds() {
        let activity = Activity::default();
        let start = Instant::now();
        let limit = Duration::from_secs(8);
        let before = limit - Duration::from_millis(1);
        activity.check(start, start + before).unwrap();
        let error = activity.check(start, start + limit).unwrap_err();
        assert!(error.to_string().contains("first video frame"));

        let first = start + Duration::from_secs(3);
        activity.first.set(first).unwrap();
        activity.check(start, first + before).unwrap();
        assert!(activity.check(start, first + limit).is_err());
        let advanced = first + Duration::from_secs(5);
        *activity.latest.lock().unwrap() = Some(advanced);
        activity.check(start, advanced + before).unwrap();
        let error = activity.check(start, advanced + limit).unwrap_err();
        assert!(error.to_string().contains("no video frame progress"));
    }

    fn fixture(role: &str) -> Command {
        let mut cmd = Command::new(env::current_exe().unwrap());
        let module = module_path!().split_once("::").unwrap().1;
        cmd.args([
            "--exact",
            &format!("{module}::owner_exit_kills_shim_and_encoder"),
            "--nocapture",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .env("ROUNDCHECK_PROCESS_FIXTURE", role);
        cmd
    }

    #[test]
    fn shutdown_deadline_bounds_running_and_queued_muxes() {
        let start = Instant::now();
        let limit = OnceLock::from(start + Duration::from_millis(300));
        let mut cmd = fixture("encoder");
        cmd.stdout(Stdio::null());
        let err = Session::mux_until(cmd, &limit).unwrap_err();
        assert!(err.to_string().contains("FFmpeg timed out"));
        let err = Session::mux_until(fixture("encoder"), &limit).unwrap_err();
        assert!(err.to_string().contains("finalization timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn owner_exit_kills_shim_and_encoder() {
        match env::var("ROUNDCHECK_PROCESS_FIXTURE").as_deref() {
            Ok("owner") => {
                let mut session = Session::spawn(fixture("shim")).unwrap();
                session.child.wait().unwrap();
            }
            Ok("shim") => {
                let mut child = fixture("encoder").stdout(Stdio::null()).spawn().unwrap();
                println!("\nprocesses {} {}", process::id(), child.id());
                child.wait().unwrap();
            }
            Ok("encoder") => thread::sleep(Duration::from_secs(15)),
            Ok("early") => {
                eprintln!("rc_first=1\nframe=30\nprogress=end");
            }
            Ok("poll") => {
                eprintln!("rc_first=1\nframe=30\nprogress=continue");
                let mut input = String::new();
                io::stdin().read_line(&mut input).unwrap();
                assert_eq!(input.trim(), "q");
                eprintln!("rc_first=1\nframe=30\nframe=29\nframe=30\nprogress=end");
            }
            _ => {
                let mut owner = fixture("owner").stdout(Stdio::piped()).spawn().unwrap();
                let pids = BufReader::new(owner.stdout.take().unwrap())
                    .lines()
                    .find_map(|line| line.unwrap().strip_prefix("processes ").map(str::to_owned))
                    .unwrap();
                let children: Vec<_> = pids
                    .split_whitespace()
                    .map(|pid| {
                        let handle =
                            unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid.parse().unwrap()) };
                        assert!(!handle.is_null());
                        let handle = Handle(handle);
                        assert_eq!(unsafe { WaitForSingleObject(handle.0, 0) }, WAIT_TIMEOUT);
                        handle
                    })
                    .collect();
                assert_eq!(children.len(), 2);
                owner.kill().unwrap();
                owner.wait().unwrap();
                for child in children {
                    assert_eq!(unsafe { WaitForSingleObject(child.0, 3000) }, WAIT_OBJECT_0);
                }
            }
        }
    }

    #[test]
    fn repeated_markers_and_frame_counts_do_not_reset_the_clock() {
        let mut cmd = fixture("poll");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let mut session = Session::launch(cmd).unwrap();
        let last = loop {
            session.check().unwrap();
            if let Some(at) = *session.activity.latest.lock().unwrap() {
                break at;
            }
            assert!(session.spawned.elapsed() < TIMEOUT);
            thread::sleep(Duration::from_millis(10));
        };
        let first = session.first().unwrap();
        assert!(first <= last);
        session.complete().unwrap();
        assert_eq!(session.first(), Some(first));
        assert_eq!(*session.activity.latest.lock().unwrap(), Some(last));
    }

    #[test]
    fn clean_exit_before_quit_is_an_error_during_polling() {
        let mut cmd = fixture("early");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let mut session = Session::launch(cmd).unwrap();
        let start = Instant::now();
        while !session.reader.as_ref().unwrap().is_finished()
            || session.child.try_wait().unwrap().is_none()
        {
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            session
                .first()
                .is_some_and(|first| first >= session.spawned)
        );
        let error = session.check().unwrap_err().to_string();
        assert!(
            error.contains("stopped early") && error.contains("30 frames"),
            "{error}"
        );
        assert!(
            session
                .complete()
                .unwrap_err()
                .to_string()
                .contains("already exited")
        );
    }

    #[test]
    fn requires_frames_and_clean_completion_after_stop() {
        let activity = Activity::default();
        let input = b"rc_first=1\r\nframe=0\nprogress=continue\nframe=60\nprogress=end\n";
        let start = Instant::now();
        let report = Report::read(&input[..], &activity, false).unwrap();
        assert!(activity.first.get().is_some_and(|at| *at >= start));
        assert!(report.validate(ExitStatus::from_raw(0), false).is_ok());
        assert!(report.validate(ExitStatus::from_raw(0), true).is_err());
        assert!(report.validate(ExitStatus::from_raw(1), false).is_err());
        for failed in ["frame=0\nprogress=end\n", "frame=45\nprogress=continue\n"] {
            let report = Report::read(failed.as_bytes(), &activity, false).unwrap();
            assert!(report.validate(ExitStatus::from_raw(0), false).is_err());
        }
    }

    #[test]
    fn retains_encoder_error_even_after_many_progress_reports() {
        let log = format!(
            "{}[encoder] Device unavailable\n",
            "fps=60\nframe=30\n".repeat(500)
        );
        let report = Report::read(log.as_bytes(), &Activity::default(), false).unwrap();
        let error = report.validate(ExitStatus::from_raw(1), true).unwrap_err();
        assert!(error.to_string().contains("Device unavailable"));
    }
}
