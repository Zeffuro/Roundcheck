#![allow(clippy::missing_safety_doc)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::{ffi::c_void, fs, mem::size_of, ptr::null, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::HINSTANCE,
    System::{
        LibraryLoader::GetModuleHandleA,
        ProcessStatus::{GetModuleInformation, MODULEINFO},
        Threading::GetCurrentProcess,
    },
};

const JOB: &str = "Roundcheck/direct/job.json";
use roundcheck::{
    replay_loader::{LOAD_SIZE, REPLAY_OFFSET},
    strive::{direct, scene},
};
const REPLAY_SIZE: usize = LOAD_SIZE - REPLAY_OFFSET;

#[derive(serde::Deserialize)]
struct Job {
    directory: String,
}

type FnAlloc = unsafe extern "system" fn();
type FnSetup = unsafe extern "system" fn(*const u8);
type FnCpu = unsafe extern "system" fn(*mut u8, i32, i32);
type FnCtor = unsafe extern "system" fn(*mut u8);
type FnSubmit = unsafe extern "system" fn(*mut u8) -> u64;

struct Api {
    alloc: FnAlloc,
    setup: FnSetup,
    cpu: FnCpu,
    ctor: FnCtor,
    submit: FnSubmit,
    game_common: usize,
    load_buffer: usize,
    empty_character: i32,
}

fn write_status(dir: &str, message: &str) {
    let _ = fs::write(format!(r"{dir}\status.txt"), message);
}

fn module() -> Option<(usize, usize)> {
    unsafe {
        let handle = GetModuleHandleA(null());
        if handle.is_null() {
            return None;
        }
        let mut info = MODULEINFO::default();
        if GetModuleInformation(
            GetCurrentProcess(),
            handle,
            &mut info,
            size_of::<MODULEINFO>() as u32,
        ) == 0
        {
            return None;
        }
        Some((info.lpBaseOfDll as usize, info.SizeOfImage as usize))
    }
}

unsafe fn pinned_api(base: usize, size: usize) -> Option<Api> {
    use direct::{ALLOC, COMMON, CPU, CTOR, LOAD_BUFFER, SETUP, SUBMIT};
    const RVA: [usize; 7] = [ALLOC, SETUP, CPU, CTOR, SUBMIT, COMMON, LOAD_BUFFER];
    if RVA.iter().any(|rva| *rva >= size) {
        return None;
    }
    Some(Api {
        alloc: std::mem::transmute::<usize, FnAlloc>(base + RVA[0]),
        setup: std::mem::transmute::<usize, FnSetup>(base + RVA[1]),
        cpu: std::mem::transmute::<usize, FnCpu>(base + RVA[2]),
        ctor: std::mem::transmute::<usize, FnCtor>(base + RVA[3]),
        submit: std::mem::transmute::<usize, FnSubmit>(base + RVA[4]),
        game_common: base + RVA[5],
        load_buffer: base + RVA[6],
        empty_character: direct::EMPTY_CHARACTER,
    })
}

fn resolve() -> Result<Api, &'static str> {
    let (base, size) = module().ok_or("main module")?;
    unsafe { pinned_api(base, size) }.ok_or("Unsupported module layout")
}

unsafe fn submit(api: &Api, load: &[u8], prepared_request: &[u8]) -> bool {
    (api.alloc)();
    let buffer = *(api.load_buffer as *const usize);
    if buffer == 0 || load.len() != LOAD_SIZE || prepared_request.len() != 0x200 {
        return false;
    }
    std::ptr::copy_nonoverlapping(
        load.as_ptr().add(8),
        (buffer as *mut u8).add(8),
        REPLAY_OFFSET - 8,
    );
    std::ptr::copy_nonoverlapping(
        load.as_ptr().add(REPLAY_OFFSET),
        (buffer as *mut u8).add(REPLAY_OFFSET),
        REPLAY_SIZE,
    );
    let mut request = [0u8; 0x200];
    (api.ctor)(request.as_mut_ptr());
    request[0xc0..0xc8].fill(0);
    for side in 0..2 {
        for member in 0..3 {
            let replay_offset = REPLAY_OFFSET + 0x10 + side * 0x48 + member * 0x18;
            let request_offset = 0x0c + side * 0x48 + member * 0x18;
            let pi = load.as_ptr().add(replay_offset);
            let slot = request.as_mut_ptr().add(request_offset);
            *(slot.add(8) as *mut i32) = 0;
            if member == 0 && *pi != 0x3f {
                *(slot as *mut i32) = i32::from(*pi);
                *(slot.add(4) as *mut i32) = i32::from(*(pi.add(1) as *const i8));
                *(slot.add(0xC) as *mut i32) = i32::from(*pi.add(4));
            } else {
                *(slot as *mut i32) = api.empty_character;
                *(slot.add(4) as *mut i32) = 0;
                *(slot.add(0xC) as *mut i32) = 0;
            }
            *(slot.add(0x10) as *mut i32) = i32::from(*pi.add(6));
            *slot.add(0x14) = *pi.add(8);
        }
    }
    *(request.as_mut_ptr().add(0x08) as *mut i32) = 0x25;
    *(request.as_mut_ptr().add(0xB8) as *mut i32) = i32::from(scene::REPLAY);
    *(request.as_mut_ptr().add(0xA0) as *mut i32) =
        i32::from(*load.as_ptr().add(REPLAY_OFFSET + 1));
    *(request.as_mut_ptr().add(0x9C) as *mut i32) = i32::from(u16::from_le_bytes([
        *load.as_ptr().add(REPLAY_OFFSET + 4),
        *load.as_ptr().add(REPLAY_OFFSET + 5),
    ]));
    let Some((game_common, mode, old)) = game_mode(api) else {
        return false;
    };
    if old != scene::REPLAY {
        *((mode as usize + 2) as *mut u8) = old;
    }
    *mode = scene::REPLAY;
    (api.cpu)(game_common as *mut u8, 0, 0);
    (api.cpu)(game_common as *mut u8, 1, 0);
    (api.setup)((buffer as *const u8).add(REPLAY_OFFSET));
    for _ in 0..200 {
        if (api.submit)(request.as_mut_ptr()) & 0xff != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

unsafe fn game_mode(api: &Api) -> Option<(usize, *mut u8, u8)> {
    let game_common = *(api.game_common as *const usize);
    if game_common == 0 {
        return None;
    }
    let mode = (game_common + scene::MODE) as *mut u8;
    Some((game_common, mode, *mode))
}

unsafe fn game_ready(api: &Api) -> bool {
    game_mode(api).is_some_and(|(_, _, mode)| matches!(mode, 0x01 | 0x0e | 0x1f))
}

fn worker() {
    let path =
        std::env::var_os("LOCALAPPDATA").map(|root| std::path::PathBuf::from(root).join(JOB));
    let Some(path) = path else { return };
    let Ok(job) = fs::read_to_string(path) else {
        return;
    };
    let Ok(job) = serde_json::from_str::<Job>(&job) else {
        return;
    };
    let load = fs::read(format!(r"{}\load.bin", job.directory));
    let request = fs::read(format!(r"{}\request.bin", job.directory));
    let Ok(load) = load else {
        write_status(&job.directory, "missing load buffer");
        return;
    };
    let Ok(request) = request else {
        write_status(&job.directory, "missing scene request");
        return;
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let api = loop {
        match resolve() {
            Ok(api) => break api,
            Err(name) if std::time::Instant::now() < deadline => {
                write_status(&job.directory, &format!("waiting for replay ABI: {name}"));
                thread::sleep(Duration::from_millis(250));
            }
            Err(name) => {
                write_status(
                    &job.directory,
                    &format!("signature resolution failed: {name}"),
                );
                return;
            }
        }
    };
    while std::time::Instant::now() < deadline {
        if unsafe { game_ready(&api) } {
            break;
        }
        write_status(&job.directory, "waiting for Strive menu");
        thread::sleep(Duration::from_millis(250));
    }
    if !unsafe { game_ready(&api) } {
        write_status(&job.directory, "Strive did not reach the main menu");
        return;
    }
    while std::time::Instant::now() < deadline {
        if unsafe { submit(&api, &load, &request) } {
            write_status(&job.directory, "scene request accepted");
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    write_status(
        &job.directory,
        "scene request rejected or game was not ready",
    );
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(_: HINSTANCE, reason: u32, _: *mut c_void) -> i32 {
    if reason == 1 {
        thread::spawn(worker);
    }
    1
}
