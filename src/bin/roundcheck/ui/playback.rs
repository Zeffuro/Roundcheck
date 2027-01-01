use super::*;
use automatic::Phase;
use settings::{Mode, Options};
use std::{
    io::{self, Read},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, ChildStdin, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

enum Update {
    Stage(String, Option<String>),
    Stop,
    Finished(Outcome<(String, String)>),
}

struct Request {
    stdin: Option<ChildStdin>,
    updates: Receiver<Update>,
    started: Instant,
    slot: String,
    mode: Mode,
    recording: bool,
    phase: Phase,
    observation: Option<String>,
    stage: String,
    shown: u64,
}

// Steam may inherit a writer. Drain what is available without waiting for pipe EOF.
pub(super) fn drain(pipe: &mut (impl Read + AsRawHandle), buffer: &mut Vec<u8>) -> io::Result<()> {
    let mut available = 0;
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut available,
            null_mut(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(error);
    }
    if available > 0 {
        pipe.take(u64::from(available)).read_to_end(buffer)?;
    }
    Ok(())
}

#[derive(Default)]
struct Report {
    id: String,
    summary: String,
    silent: bool,
}

impl Report {
    fn line(&mut self, line: &str) -> Option<String> {
        self.silent |= line == SILENT;
        if let Some(id) = line.strip_prefix("Observation ID ") {
            self.id = id.to_owned();
        } else if line.contains(" matched both streams.") {
            self.summary = line.to_owned();
        }
        line.strip_prefix("Playback ").map(str::to_owned)
    }

    fn finish(self, success: bool, errors: &[u8]) -> Outcome<(String, String)> {
        if !success {
            let error = String::from_utf8_lossy(errors);
            return Err(if error.trim().is_empty() {
                "Playback stopped before completion.".into()
            } else {
                error.trim().to_owned()
            });
        }
        if self.summary.is_empty() {
            return Err("No input comparison reported. Check companion version.".into());
        }
        if self.id.len() != 32 || !self.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Missing or invalid observation ID.".into());
        }
        Ok((
            self.id,
            if self.silent {
                SILENT.into()
            } else {
                self.summary
            },
        ))
    }
}

pub(super) const SILENT: &str = "Video saved without game audio.";

fn monitor(child: &mut Child, updates: &mpsc::Sender<Update>) -> Outcome<(String, String)> {
    let mut report = Report::default();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    loop {
        let exit = child.try_wait().map_err(|e| e.to_string())?;
        let out = child.stdout.as_mut().ok_or("Missing player output pipe.")?;
        let err = child.stderr.as_mut().ok_or("Missing player error pipe.")?;
        drain(out, &mut stdout).map_err(|e| e.to_string())?;
        drain(err, &mut stderr).map_err(|e| e.to_string())?;
        stderr.truncate(8192);
        let end = if exit.is_some() {
            stdout.len()
        } else {
            stdout
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1)
        };
        for line in String::from_utf8_lossy(&stdout[..end]).lines() {
            if let Some(stage) = report.line(line) {
                let id = (report.id.len() == 32
                    && report.id.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| report.id.clone());
                let _ = updates.send(Update::Stage(stage, id));
            }
        }
        stdout.drain(..end);
        if let Some(exit) = exit {
            return report.finish(exit.success(), &stderr);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn watch(mut child: Child, slot: String, mode: Mode) -> Request {
    let stdin = child.stdin.take().unwrap();
    let (tx, updates) = mpsc::channel();
    thread::spawn(move || {
        let result = monitor(&mut child, &tx);
        if result.is_err() && !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = tx.send(Update::Stop);
            child.stdout.take();
            child.stderr.take();
            if let Err(error) = child.wait() {
                let _ = tx.send(Update::Finished(Err(error.to_string())));
                return;
            }
        }
        let _ = tx.send(Update::Finished(result));
    });
    Request {
        stdin: Some(stdin),
        updates,
        started: Instant::now(),
        slot,
        mode,
        recording: false,
        phase: Phase::Preparing,
        observation: None,
        stage: "Checking the selected replay.".into(),
        shown: 0,
    }
}

pub(super) struct Playback {
    companion: Option<PathBuf>,
    request: Option<Request>,
    completed: bool,
    pub latest: Option<PathBuf>,
    root: Option<PathBuf>,
    expected_id: String,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            companion: std::env::current_exe()
                .ok()
                .map(|p| p.with_file_name("companion.exe"))
                .filter(|p| p.is_file()),
            request: None,
            completed: false,
            latest: None,
            root: None,
            expected_id: String::new(),
        }
    }
}

fn recording_state(active: bool, stage: &str) -> bool {
    match stage {
        "Recording started" => true,
        "Recording stopped" => false,
        _ => active,
    }
}

impl Playback {
    pub fn progress(&self) -> Option<(Phase, Option<&str>)> {
        let r = self.request.as_ref()?;
        Some((r.phase, r.observation.as_deref()))
    }

    pub fn available(&self, slot: Option<&Slot>) -> bool {
        self.companion.is_some() && slot.and_then(|s| s.path.as_ref()).is_some()
    }

    pub fn running(&self) -> bool {
        self.request.is_some()
    }

    pub fn stopping(&self) -> bool {
        self.request.as_ref().is_some_and(|r| r.stdin.is_none())
    }

    pub fn recording(&self) -> bool {
        self.request.as_ref().is_some_and(|r| r.recording)
    }

    pub fn start(
        &mut self,
        hwnd: HWND,
        slot: &Slot,
        options: Options,
        root: PathBuf,
    ) -> Outcome<String> {
        if self.running() {
            return Err("Wait for the current player to exit.".into());
        }
        let parent = slot
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .ok_or("Select a local save.")?;
        let root = if parent.starts_with(root.join("archive")) {
            root.join("automatic")
        } else {
            root
        };
        if options.mode == Mode::Record {
            automatic::space::preflight(&root, options, automatic::space::frames(slot))?;
        }
        let exe = self
            .companion
            .as_ref()
            .ok_or("Preparing replay. The playback companion is missing.")?;
        let mut cmd = Command::new(exe);
        cmd.arg("play")
            .args(options.flags())
            .arg("--out")
            .arg(&root)
            .args(["--slot", slot_number(&slot.name)?, "--saves"])
            .arg(parent)
            .args(["--sha256", &slot.id])
            .env("ROUNDCHECK_PARENT_PIPE", "1")
            .stdin(Stdio::piped())
            .creation_flags(0x08000000);
        if unsafe { SetTimer(hwnd, 4, 250, None) } == 0 {
            return Err("Unable to start the playback timer.".into());
        }
        let child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                unsafe { KillTimer(hwnd, 4) };
                format!("Starting playback companion. {e}")
            })?;
        if !options.direct {
            unsafe { AllowSetForegroundWindow(child.id()) };
        }
        self.completed = false;
        self.root = Some(root);
        self.expected_id.clone_from(&slot.id);
        self.request = Some(watch(child, slot.name.clone(), options.mode));
        let hint = if options.mode == Mode::Fast {
            "Checking saved logs before starting Strive."
        } else if options.direct {
            "Direct DLL plays offscreen and closes Strive after playback."
        } else {
            "Keep Strive in focus during menu selection."
        };
        let message = format!(
            "Starting {}    {}    {}    {hint}",
            slot.name,
            slot.chars.join(" vs "),
            files::date(slot.date)
        );
        Ok(message)
    }

    pub fn stop(&mut self) {
        if let Some(request) = self.request.as_mut() {
            request.stdin.take();
        }
    }

    pub fn take_completed(&mut self) -> Option<PathBuf> {
        if std::mem::take(&mut self.completed) {
            self.latest.clone()
        } else {
            None
        }
    }

    pub fn poll(&mut self, hwnd: HWND) -> Option<String> {
        let request = self.request.as_mut()?;
        let elapsed = request.started.elapsed().as_secs();
        let mut changed = elapsed != request.shown;
        let result = loop {
            match request.updates.try_recv() {
                Ok(Update::Stage(stage, id)) => {
                    request.observation = id;
                    request.recording = recording_state(request.recording, &stage);
                    request.phase = request.phase.advance(&stage, request.recording);
                    request.stage = stage;
                    changed = true;
                }
                Ok(Update::Stop) => {
                    request.stdin.take();
                    return Some("Stopping playback. Lost connection to the companion.".into());
                }
                Ok(Update::Finished(result)) => break result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err("Playback monitoring interrupted.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {
                    request.shown = elapsed;
                    return changed.then(|| {
                        format!(
                            "{}    {}:{:02} elapsed    {}    {}",
                            request.slot,
                            elapsed / 60,
                            elapsed % 60,
                            request.mode.progress(),
                            if request.stdin.is_none() {
                                "Stopping playback. Waiting for the companion to exit."
                            } else {
                                &request.stage
                            }
                        )
                    });
                }
            }
        };
        unsafe { KillTimer(hwnd, 4) };
        let stopped = request.stdin.is_none();
        let phase = request.phase;
        let request_mode = request.mode;
        let warning = request
            .stage
            .starts_with("Could not close the offline window.")
            .then(|| request.stage.clone());
        self.request = None;
        if stopped {
            return Some(
                warning
                    .or_else(|| result.err())
                    .unwrap_or_else(|| "Player stopped.".into()),
            );
        }
        let (id, message) = match result {
            Ok(pair) => pair,
            Err(error) => {
                return Some(match warning {
                    Some(w) => format!("{w}    {}", phase.failure(&error)),
                    None => phase.failure(&error),
                });
            }
        };
        let path = self
            .root
            .take()
            .map(Ok)
            .unwrap_or_else(storage::default_root)
            .map(|root| root.join("observations").join(id).join("observed.csv"));
        if let Ok(csv) = path
            && csv.is_file()
        {
            if request_mode == Mode::Record
                && observations::recording_folder(&csv, &self.expected_id).is_none()
            {
                return Some("Verifying output. Video or replay receipt missing or invalid. Check the recording folder.".into());
            }
            self.completed = true;
            self.latest = Some(csv);
            if let Some(reason) = warning.as_deref()
                && message == SILENT
            {
                return Some(format!("{reason}    {SILENT}"));
            }
            return Some(warning.unwrap_or_else(|| {
                if message == SILENT || message.contains("Reused the verified log") {
                    message
                } else {
                    "Frame log saved. Open Review to inspect the match.".into()
                }
            }));
        }
        Some(format!(
            "Verifying output. Frame log unavailable. {}",
            warning.unwrap_or_default()
        ))
    }
}

pub(super) fn slot_number(name: &str) -> Outcome<&str> {
    name.get(3..6)
        .filter(|digits| {
            name.len() == 10
                && digits.bytes().all(|b| b.is_ascii_digit())
                && name[..3].eq_ignore_ascii_case("rep")
                && name[6..].eq_ignore_ascii_case(".sav")
        })
        .ok_or("Choose a numbered REP###.sav replay.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_child(test: &str, env: &str, output: Stdio) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--nocapture", test])
            .env(env, "1")
            .stdin(Stdio::piped())
            .stdout(output)
            .stderr(Stdio::piped())
            .creation_flags(0x08000000)
            .spawn()
            .unwrap()
    }

    #[test]
    fn recording_tracks_confirmed_capture_across_progress_updates() {
        let mut report = Report::default();
        let mut active = false;
        for (line, expected) in [
            ("Playback Checking FFmpeg", false),
            ("Playback Recording started", true),
            ("Playback Analyzing 35%", true),
            ("Playback Recording stopped", false),
            ("Playback Comparing recorded inputs", false),
        ] {
            active = recording_state(active, &report.line(line).unwrap());
            assert_eq!(active, expected);
        }
        assert_eq!(Mode::Fast.progress(), "Reuse log");
    }

    #[test]
    fn monitor_drains_both_pipes_and_preserves_parent_cancellation() {
        const CHILD: &str = "ROUNDCHECK_TEST_MONITOR";
        const ID: &str = "fedcba9876543210fedcba9876543210";
        if std::env::var_os(CHILD).is_some() {
            println!("{}", "a".repeat(16384));
            eprintln!("{}", "b".repeat(16384));
            println!("Playback Recording at 42%");
            assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
            println!("Observation ID {ID}");
            println!("REP007.sav matched both streams.");
            return;
        }
        let child = test_child(
            "monitor_drains_both_pipes_and_preserves_parent_cancellation",
            CHILD,
            Stdio::piped(),
        );
        let mut playback = Playback {
            request: Some(watch(child, "REP007.sav".into(), Mode::Normal)),
            ..Default::default()
        };
        let timeout = Duration::from_secs(10);
        let start = Instant::now();
        loop {
            if let Some(message) = playback.poll(null_mut())
                && message.contains("Recording at 42%")
            {
                assert!(
                    message.contains("REP007.sav")
                        && message.contains("elapsed")
                        && message.contains("1x")
                );
                break;
            }
            assert!(playback.running() && start.elapsed() < timeout);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(playback.take_completed().is_none());
        playback.stop();
        assert!(playback.running() && playback.stopping());
        let request = playback.request.as_ref().unwrap();
        let Update::Finished(result) = request.updates.recv_timeout(timeout).unwrap() else {
            panic!("Expected companion exit");
        };
        assert_eq!(result.unwrap().0, ID);
    }

    #[test]
    fn stop_waits_for_child_exit_even_if_a_success_report_arrives() {
        const CHILD: &str = "ROUNDCHECK_TEST_STOP";
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
            println!("Playback Recording stopped");
            println!("Observation ID fedcba9876543210fedcba9876543210");
            println!("REP007.sav matched both streams.");
            thread::sleep(Duration::from_millis(300));
            return;
        }
        let child = test_child(
            "stop_waits_for_child_exit_even_if_a_success_report_arrives",
            CHILD,
            Stdio::piped(),
        );
        let previous = PathBuf::from("previous.csv");
        let mut playback = Playback {
            request: Some(watch(child, "REP007.sav".into(), Mode::Record)),
            latest: Some(previous.clone()),
            ..Default::default()
        };
        assert!(!playback.stopping());
        playback.stop();
        playback.stop();
        let start = Instant::now();
        assert!(playback.running() && playback.stopping());
        while playback.running() {
            assert!(playback.stopping() && start.elapsed() < Duration::from_secs(10));
            if let Some(message) = playback.poll(null_mut()) {
                if playback.running() {
                    assert!(message.contains("Stopping playback"));
                } else {
                    assert_eq!(message, "Player stopped.");
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!playback.stopping());
        assert_eq!(playback.latest, Some(previous));
        assert!(playback.take_completed().is_none());
    }

    #[test]
    fn monitor_error_requests_stop_and_waits_for_eof_before_finishing() {
        const CHILD: &str = "ROUNDCHECK_TEST_MISSING_PIPE";
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
            return;
        }
        let child = test_child(
            "monitor_error_requests_stop_and_waits_for_eof_before_finishing",
            CHILD,
            Stdio::null(),
        );
        let mut playback = Playback {
            request: Some(watch(child, "REP007.sav".into(), Mode::Normal)),
            ..Default::default()
        };
        let start = Instant::now();
        while !playback.stopping() {
            assert!(playback.running() && start.elapsed() < Duration::from_secs(10));
            if let Some(message) = playback.poll(null_mut()) {
                assert!(message.contains("Stopping playback"));
            }
            thread::sleep(Duration::from_millis(10));
        }
        while playback.running() {
            assert!(start.elapsed() < Duration::from_secs(10));
            if let Some(message) = playback.poll(null_mut())
                && !playback.running()
            {
                assert_eq!(message, "Missing player output pipe.");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn failed_or_incomplete_reports_cannot_open_an_observation() {
        let report = |id: &str| {
            let mut r = Report::default();
            r.line(&format!("Observation ID {id}"));
            r.line("REP007.sav matched both streams. P1 1 of 5 clocks, P2 1 of 5 clocks agree.");
            r
        };
        let valid = "abcd".repeat(8);
        let mut silent = report(&valid);
        silent.line(SILENT);
        silent.line("REP007.sav matched both streams.");
        assert_eq!(silent.finish(true, &[]).unwrap().1, SILENT);
        assert_eq!(
            report(&valid).finish(false, b"Timeout\r\n").unwrap_err(),
            "Timeout"
        );
        for id in ["", "..", &"ab/0".repeat(8), &"gggg".repeat(8)] {
            assert!(report(id).finish(true, &[]).is_err());
        }
        let mut r = Report::default();
        r.line(&format!("Observation ID {valid}"));
        assert!(r.finish(true, &[]).is_err());
    }

    #[test]
    fn completion_is_consumed_once_without_losing_latest_check() {
        let csv = PathBuf::from("observed.csv");
        let mut playback = Playback {
            latest: Some(csv.clone()),
            completed: true,
            ..Default::default()
        };
        assert_eq!(playback.take_completed(), Some(csv.clone()));
        assert_eq!(playback.take_completed(), None);
        assert_eq!(playback.latest, Some(csv));
    }

    #[test]
    fn passes_only_numbered_slots() {
        assert_eq!(slot_number("rep007.SAV").unwrap(), "007");
        for name in [
            "REP44.sav",
            "REPLAY.sav",
            "REP-44.sav",
            "REP001.txt",
            "xxx001.sav",
            "💡.sav",
        ] {
            assert!(slot_number(name).is_err());
        }
    }
}
