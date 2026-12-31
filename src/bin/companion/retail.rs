use super::{Result, queue};
mod audio;
pub use audio::mute;
mod capture;
mod menu;
pub mod native;
mod pad;
mod placement;
mod progress;
pub use placement::place;
mod target;
mod theater;
mod video;
pub use capture::observe;
use std::{env, ffi::OsString, io, mem::size_of, os::windows::ffi::OsStringExt, path::PathBuf};
pub use theater::play;
pub use video::encoders;
pub use video::live::run as live;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::{Debug::ReadProcessMemory, ToolHelp::*},
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
            QueryFullProcessImageNameW,
        },
    },
};

const IMAGE: &str = "GGST-Win64-Shipping.exe";
use roundcheck::strive::{SHA256 as BUILD, STEAM_BUILD, scene, stream};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn snapshot(flags: u32, pid: u32) -> Result<Handle> {
    let handle = unsafe { CreateToolhelp32Snapshot(flags, pid) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    Ok(Handle(handle))
}

fn name(field: &[u16]) -> OsString {
    OsString::from_wide(&field[..field.iter().position(|&n| n == 0).unwrap_or(field.len())])
}

fn game_pid() -> Result<Option<u32>> {
    let list = snapshot(TH32CS_SNAPPROCESS, 0)?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Process32FirstW(list.0, &mut entry) };
    let mut found = None;
    while ok != 0 {
        if name(&entry.szExeFile) == IMAGE && found.replace(entry.th32ProcessID).is_some() {
            return Err(
                "Multiple GGST sessions. Close the extra instance before observing.".into(),
            );
        }
        ok = unsafe { Process32NextW(list.0, &mut entry) };
    }
    Ok(found)
}

struct Game {
    handle: Handle,
    world: usize,
    replay: usize,
}

impl Game {
    fn prepare(launch: bool, timeout: std::time::Duration) -> Result<Self> {
        Self::start(launch, timeout, true, false, 0)
    }

    fn start(
        launch: bool,
        timeout: std::time::Duration,
        background: bool,
        game_audio: bool,
        height: u32,
    ) -> Result<Self> {
        if !launch || game_pid()?.is_some() {
            return Self::attach();
        }
        let mut startup = super::windows::Launch::for_playback(game_audio, height)?;
        let start = std::time::Instant::now();
        println!("Waiting for GGST to launch through Steam.");
        while start.elapsed() < timeout.min(std::time::Duration::from_secs(120)) {
            pad::check()?;
            if startup.ready() {
                if background {
                    startup.background();
                }
                return Self::attach();
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Err("Timed out waiting for the GGST game window".into())
    }

    fn verified_path() -> Result<PathBuf> {
        let path =
            PathBuf::from(env::var_os("ProgramFiles(x86)").ok_or("Steam directory unavailable")?)
                .join(r"Steam\steamapps\common\GUILTY GEAR STRIVE\RED\Binaries\Win64")
                .join(IMAGE)
                .canonicalize()?;
        if queue::digest(&queue::read(&path, 96 * 1024 * 1024)?) != BUILD {
            return Err(format!(
                "Unsupported GGST executable. Roundcheck supports Steam build {STEAM_BUILD}."
            )
            .into());
        }
        Ok(path)
    }

    fn open_process(pid: u32, path: &std::path::Path) -> Result<Handle> {
        let raw =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let handle = Handle(raw);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        if unsafe { QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut len) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        if PathBuf::from(name(&buf[..len as usize])).canonicalize()? != path {
            return Err(format!(
                "Unsupported GGST executable. Roundcheck supports Steam build {STEAM_BUILD}."
            )
            .into());
        }
        Ok(handle)
    }

    fn attach() -> Result<Self> {
        let path = Self::verified_path()?;
        let pid = game_pid()?.ok_or("GGST is not running.")?;
        let mut game = Self {
            handle: Self::open_process(pid, &path)?,
            world: 0,
            replay: 0,
        };
        let modules = snapshot(TH32CS_SNAPMODULE, pid)?;
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Module32FirstW(modules.0, &mut entry) } == 0 || name(&entry.szModule) != IMAGE {
            return Err("GGST main module unavailable".into());
        }
        let base = entry.modBaseAddr as usize;
        let size = entry.modBaseSize as usize;
        if !(4096..=256 * 1024 * 1024).contains(&size) {
            return Err("Unexpected GGST image size".into());
        }
        let header = game.bytes::<4096>(base)?;
        let (offset, length) = code_section(&header, size)?;
        let mut code = vec![0; length];
        game.read(base + offset, &mut code)?;
        let (world, replay) = locate(&code, offset, size)?;
        game.world = base + world;
        game.replay = base + replay;
        Ok(game)
    }

    fn read(&self, addr: usize, out: &mut [u8]) -> Result<()> {
        if !(65536..0x0000_8000_0000_0000usize).contains(&addr) {
            return Err("Invalid game state pointer".into());
        }
        let mut count = 0;
        let success = unsafe {
            ReadProcessMemory(
                self.handle.0,
                addr as *const _,
                out.as_mut_ptr().cast(),
                out.len(),
                &mut count,
            )
        };
        if success == 0 || count != out.len() {
            return Err("GGST state unavailable during read.".into());
        }
        Ok(())
    }

    fn bytes<const N: usize>(&self, addr: usize) -> Result<[u8; N]> {
        let mut out = [0; N];
        self.read(addr, &mut out)?;
        Ok(out)
    }

    fn pointer(&self, addr: usize) -> Result<usize> {
        let p = u64::from_le_bytes(self.bytes(addr)?) as usize;
        if p != 0 && (!(65536..0x0000_8000_0000_0000usize).contains(&p) || !p.is_multiple_of(8)) {
            return Err("GGST state layout did not match".into());
        }
        Ok(p)
    }

    fn counter(&self, addr: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(addr)?))
    }

    fn mode(&self) -> Result<Option<(usize, u8)>> {
        let world = self.pointer(self.world)?;
        if world == 0 {
            return Ok(None);
        }
        let instance = self.pointer(world + scene::INSTANCE)?;
        if instance == 0 {
            return Ok(None);
        }
        Ok(Some((world, self.bytes::<1>(instance + scene::MODE)?[0])))
    }

    fn battle(&self) -> Result<Option<(usize, usize)>> {
        let Some((world, scene::REPLAY)) = self.mode()? else {
            return Ok(None);
        };
        let state = self.pointer(world + scene::STATE)?;
        if state == 0 {
            return Ok(None);
        }
        if self.bytes::<1>(state + scene::BATTLE_FLAG)?[0] != 0
            || self.pointer(state + scene::CONTROLLER)? == 0
        {
            return Ok(None);
        }
        let engine = self.pointer(state + scene::ENGINE)?;
        let rounds = self.pointer(state + scene::ROUNDS)?;
        Ok((engine != 0 && rounds != 0).then_some((engine, rounds)))
    }

    fn cursors(&self) -> Result<Option<[u32; 2]>> {
        let base = self.replay;
        if !matches!(self.counter(base + stream::STATUS)?, 2 | 3)
            || !matches!(self.counter(base + stream::STRIDE + stream::STATUS)?, 2 | 3)
        {
            return Ok(None);
        }
        Ok(Some([
            self.counter(base + stream::CLOCK)?,
            self.counter(base + stream::STRIDE + stream::CLOCK)?,
        ]))
    }
}

fn code_section(header: &[u8; 4096], size: usize) -> Result<(usize, usize)> {
    let pe = u32::from_le_bytes(header[60..64].try_into()?) as usize;
    if pe > 4000 || &header[pe..pe + 4] != b"PE\0\0" {
        return Err("Missing GGST image header".into());
    }
    let start = pe + 24 + u16::from_le_bytes(header[pe + 20..pe + 22].try_into()?) as usize;
    let count = u16::from_le_bytes(header[pe + 6..pe + 8].try_into()?) as usize;
    for section in header
        .get(start..)
        .unwrap_or_default()
        .as_chunks::<40>()
        .0
        .iter()
        .take(count)
    {
        if &section[..8] == b".text\0\0\0" {
            let len = u32::from_le_bytes(section[8..12].try_into()?) as usize;
            let rva = u32::from_le_bytes(section[12..16].try_into()?) as usize;
            if len > 0
                && len <= 128 * 1024 * 1024
                && rva.checked_add(len).is_some_and(|end| end <= size)
            {
                return Ok((rva, len));
            }
        }
    }
    Err("GGST game code section unavailable".into())
}

// Cross-check the replay position reference against the independent manager layout.
fn locate(code: &[u8], offset: usize, size: usize) -> Result<(usize, usize)> {
    let mut world = Vec::new();
    let mut replay = Vec::new();
    for (i, b) in code.windows(19).enumerate() {
        if b[0] == 0x0f
            && b[1] == 0x2e
            && b[3] == 0x74
            && b[5..8] == [0x48, 0x8b, 0x1d]
            && b[12..16] == [0x48, 0x85, 0xdb, 0x74]
        {
            let disp = i32::from_le_bytes(b[8..12].try_into()?);
            if let Some(rva) = (offset + i + 12).checked_add_signed(disp as isize)
                && rva + 8 <= size
            {
                world.push(rva)
            }
        }
        if b[..3] == [0x48, 0x8d, 0x05]
            && b[7] == 0xc3
            && b[8..16] == [0xcc; 8]
            && b[16..19] == [0x48, 0x63, 0xc1]
        {
            let disp = i32::from_le_bytes(b[3..7].try_into()?);
            if let Some(rva) = (offset + i + 7)
                .checked_add_signed(disp as isize)
                .and_then(|v| v.checked_sub(8))
                && rva + 0xd5500 <= size
            {
                replay.push(rva)
            }
        }
    }
    if world.len() != 1 || replay.len() != 1 {
        return Err(format!(
            "Unverified retail layout. World references: {}, replay clock references: {}.",
            world.len(),
            replay.len()
        )
        .into());
    }
    let heads = locate_heads(code, offset, size)?;
    if heads != replay[0] + stream::HEADS {
        return Err("The two replay clock references disagree on this build.".into());
    }
    Ok((world[0], heads))
}

fn locate_heads(code: &[u8], offset: usize, size: usize) -> Result<usize> {
    let mut result = None;
    for (i, b) in code.windows(16).enumerate() {
        if b[..12]
            != [
                0x48, 0x8b, 0xcb, 0x33, 0xed, 0x48, 0xc1, 0xe1, 0x08, 0x48, 0x8d, 0x1d,
            ]
        {
            continue;
        }
        let delta = i32::from_le_bytes(b[12..16].try_into()?);
        if let Some(p) = (offset + i + 16)
            .checked_add_signed(delta as isize)
            .and_then(|a| a.checked_sub(8))
            && p + 0x50 <= size
            && result.replace(p).is_some()
        {
            return Err("Ambiguous replay read head layout".into());
        }
    }
    result.ok_or_else(|| "No replay read head layout found".into())
}

pub fn check_navigation(gamepad: bool) -> Result<()> {
    let game = Game::attach()?;
    let window = target::Window::find(&game)?;
    if !window.background() || !matches!(game.mode()?, Some((_, 0xe))) {
        return Err("Navigation check requires GGST in the background on the main menu".into());
    }
    if gamepad {
        pad::Pad::check_right(&game, &window)?;
    } else {
        window.next_tab(&game)?;
    }
    std::thread::sleep(std::time::Duration::from_millis(450));
    if !window.background() {
        return Err("GGST came to the front. Halting.".into());
    }
    println!(
        "Sent a single next-tab request to background GGST. No confirmation sent. Check the highlighted tab."
    );
    Ok(())
}

pub fn probe() -> Result<()> {
    let game = Game::attach()?;
    let target = target::Window::find(&game)?;
    println!(
        "GGST window verified. In background: {}.",
        target.background()
    );
    println!(
        "Optional controller bus connection: {}. No virtual device created.",
        pad::available()
    );
    println!(
        "Steam build {STEAM_BUILD}, GGST read-only connection. Unique world and replay references."
    );
    if game.battle()?.is_some() {
        println!(
            "Offline replay battle present. Read counters: {:?}.",
            game.cursors()?
        );
    } else {
        let status = match game.mode()? {
            Some((_, 0x17)) => "Replay menu or loading",
            Some((_, 0xe)) => "Main menu",
            Some((_, 0x16)) => "Network mode",
            Some((_, 0x8)) => "Training mode",
            _ => "Outside a verified replay",
        };
        println!("{status}. No active offline replay. No player data read.");
    }
    Ok(())
}
