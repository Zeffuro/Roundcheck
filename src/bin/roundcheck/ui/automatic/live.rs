use super::*;
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

pub(super) fn game() -> io::Result<Option<u32>> {
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut row = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(handle, &mut row);
        let mut found = None;
        while ok != 0 {
            let n = row
                .szExeFile
                .iter()
                .position(|&x| x == 0)
                .unwrap_or(row.szExeFile.len());
            if row.szExeFile[..n]
                .iter()
                .copied()
                .eq("GGST-Win64-Shipping.exe".encode_utf16())
                && found.replace(row.th32ProcessID).is_some()
            {
                CloseHandle(handle);
                return Err(io::Error::other(
                    "Multiple Strive windows. Waiting for one game.",
                ));
            }
            ok = Process32NextW(handle, &mut row);
        }
        let error = GetLastError();
        CloseHandle(handle);
        if error != ERROR_NO_MORE_FILES {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        Ok(found)
    }
}

pub(super) struct Live {
    pub pid: u32,
    child: Child,
    buffer: Vec<u8>,
    errors: Vec<u8>,
}

pub(super) enum Message {
    Start(String),
    Saved(String),
    Stage(String),
    End(Outcome<()>),
}

fn parse(line: &str) -> Option<Message> {
    let id =
        |s: &str| (s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit())).then(|| s.to_owned());
    if let Some(s) = line.strip_prefix("Live start ") {
        return id(s).map(Message::Start);
    }
    if let Some(s) = line.strip_prefix("Live saved ") {
        return id(s).map(Message::Saved);
    }
    line.strip_prefix("Playback ")
        .map(|s| Message::Stage(s.into()))
}

impl Live {
    pub fn start(pid: u32, root: &std::path::Path, options: settings::Options) -> io::Result<Self> {
        let exe = std::env::current_exe()?.with_file_name("companion.exe");
        let mut flags = settings::Options {
            direct: false,
            mode: settings::Mode::Record,
            overlay: settings::Overlay::Off,
            ..options
        }
        .flags();
        flags.retain(|&s| s != "--record");
        if !flags.contains(&"--encoder") {
            flags.extend(["--encoder", "auto"]);
        }
        let child = Command::new(exe)
            .args(["live", "--out"])
            .arg(root)
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x08000000)
            .spawn()?;
        Ok(Self {
            pid,
            child,
            buffer: vec![],
            errors: vec![],
        })
    }
    pub fn stop(&mut self) {
        self.child.stdin.take();
    }
    pub fn finish_match(&mut self) {
        if let Some(pipe) = &mut self.child.stdin {
            let _ = pipe.write_all(b"end\n");
        }
    }
    pub fn poll(&mut self) -> io::Result<Vec<Message>> {
        let exit = self.child.try_wait()?;
        playback::drain(self.child.stdout.as_mut().unwrap(), &mut self.buffer)?;
        playback::drain(self.child.stderr.as_mut().unwrap(), &mut self.errors)?;
        self.errors.truncate(2048);
        let n = if exit.is_some() {
            self.buffer.len()
        } else {
            self.buffer
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1)
        };
        let mut events = String::from_utf8_lossy(&self.buffer[..n])
            .lines()
            .filter_map(parse)
            .collect::<Vec<_>>();
        self.buffer.drain(..n);
        if self.buffer.len() > 8192 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(status) = exit {
            let s = String::from_utf8_lossy(&self.errors);
            events.push(Message::End(if status.success() {
                Ok(())
            } else if s.trim().is_empty() {
                Err("Live recording stopped. Check FFmpeg and the game window.".into())
            } else {
                Err(s.trim().to_owned())
            }));
        }
        Ok(events)
    }
}

#[derive(Default)]
pub(super) struct Pairing {
    current: Option<(String, u64)>,
}

impl Pairing {
    pub fn recording(&self) -> bool {
        self.current.is_some()
    }

    pub fn start(&mut self, key: String, started: u64) {
        self.current = Some((key, started));
    }

    pub fn observe(&self, dates: impl Iterator<Item = u64>) -> bool {
        self.current
            .as_ref()
            .is_some_and(|(_, start)| dates.into_iter().any(|date| date >= *start))
    }

    pub fn saved(&mut self, key: &str) {
        if self.current.as_ref().is_some_and(|(id, _)| id == key) {
            self.ended();
        }
    }

    pub fn ended(&mut self) {
        self.current = None;
    }
}
