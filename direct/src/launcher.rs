mod placement;
use roundcheck::{decode_replay, replay_loader::prepare_replay};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::{OsStr, OsString, c_void},
    fs,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT},
    System::{
        Diagnostics::Debug::WriteProcessMemory,
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
        },
        Threading::{
            CreateRemoteThread, GetExitCodeThread, OpenProcess, PROCESS_CREATE_THREAD,
            PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
            WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
        HWND_BOTTOM, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
        SWP_NOSIZE, SetWindowPos,
    },
};

const IMAGE: &str = "GGST-Win64-Shipping.exe";
use roundcheck::strive::SHA256 as BUILD;

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn exe_path() -> Result<PathBuf, String> {
    let root =
        PathBuf::from(env::var_os("ProgramFiles(x86)").ok_or("Steam directory unavailable")?)
            .join(r"Steam\steamapps\common\GUILTY GEAR STRIVE\RED\Binaries\Win64");
    root.join(IMAGE).canonicalize().map_err(|e| e.to_string())
}

fn digest(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn process_id() -> Option<u32> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == -1isize as HANDLE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&n| n == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(IMAGE) {
                    found = Some(entry.th32ProcessID);
                    break;
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        found
    }
}

fn inject(pid: u32, dll: &Path) -> Result<(), String> {
    let path = wide(dll.as_os_str());
    unsafe {
        let access = PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE
            | PROCESS_VM_READ;
        let process = OpenProcess(access, 0, pid);
        if process.is_null() {
            return Err("Could not open Strive for the direct replay module".into());
        }
        let remote = VirtualAllocEx(
            process,
            null_mut(),
            path.len() * 2,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            CloseHandle(process);
            return Err("Could not allocate the direct replay module path".into());
        }
        let mut written = 0;
        let ok = WriteProcessMemory(
            process,
            remote,
            path.as_ptr() as *const c_void,
            path.len() * 2,
            &mut written,
        ) != 0;
        let kernel = GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr());
        let load = GetProcAddress(kernel, c"LoadLibraryW".as_ptr().cast());
        let thread = if ok {
            load.map(|load| {
                CreateRemoteThread(
                    process,
                    null_mut(),
                    0,
                    Some(std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*mut c_void) -> u32,
                    >(load)),
                    remote,
                    0,
                    null_mut(),
                )
            })
            .unwrap_or(null_mut())
        } else {
            null_mut()
        };
        if thread.is_null() {
            VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            CloseHandle(process);
            return Err("Could not load the direct replay module".into());
        }
        WaitForSingleObject(thread, 10_000);
        let mut code = 0;
        GetExitCodeThread(thread, &mut code);
        CloseHandle(thread);
        VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        CloseHandle(process);
        if code == 0 {
            return Err("The direct replay module did not load".into());
        }
    }
    Ok(())
}

fn desktop_right() -> i32 {
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) }
}

fn move_offscreen(pid: u32) -> bool {
    struct Search {
        pid: u32,
        window: HWND,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner != search.pid {
            return 1;
        }
        let mut class = [0; 64];
        let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
        if class[..len as usize]
            .iter()
            .copied()
            .eq("UnrealWindow".encode_utf16())
        {
            search.window = window;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid,
        window: null_mut(),
    };
    unsafe {
        EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as isize);
        let mut bounds = RECT::default();
        if !search.window.is_null() && GetWindowRect(search.window, &mut bounds) != 0 {
            let right = desktop_right();
            if bounds.left >= right {
                return true;
            }
            SetWindowPos(
                search.window,
                HWND_BOTTOM,
                right + 64,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
            );
        }
    }
    false
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let save = PathBuf::from(args.next().ok_or(
        "Usage: roundcheck-launcher REP###.sav [roundcheck_direct.dll] [--game-audio] [--full-hd]",
    )?);
    let dll = PathBuf::from(
        args.next()
            .unwrap_or_else(|| OsString::from("roundcheck_direct.dll")),
    )
    .canonicalize()
    .map_err(|e| format!("Cannot find direct replay module: {e}"))?;
    let (mut game_audio, mut full_hd) = (false, false);
    for arg in args {
        if arg == "--game-audio" && !game_audio {
            game_audio = true;
        } else if arg == "--full-hd" && !full_hd {
            full_hd = true;
        } else {
            return Err("Unexpected direct launcher option".into());
        }
    }
    let save = save.canonicalize().map_err(|e| e.to_string())?;
    let expected = exe_path()?;
    if digest(&expected)? != BUILD {
        return Err("Unsupported GGST executable build".into());
    }
    if process_id().is_some() {
        return Err("Close GGST before using the direct launcher".into());
    }
    let decoded =
        decode_replay(&fs::read(&save).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let prepared = prepare_replay(&decoded.raw, None, 0x27).map_err(|e| e.to_string())?;
    let root: PathBuf = env::var_os("LOCALAPPDATA")
        .ok_or("LOCALAPPDATA is unavailable")?
        .into();
    let directory = root.join("Roundcheck/direct");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    fs::write(directory.join("load.bin"), prepared.load_buffer).map_err(|e| e.to_string())?;
    fs::write(directory.join("request.bin"), prepared.scene_request).map_err(|e| e.to_string())?;
    fs::write(directory.join("status.txt"), b"waiting for Strive").map_err(|e| e.to_string())?;
    let job = serde_json::json!({"directory": directory});
    fs::write(
        root.join("Roundcheck/direct/job.json"),
        serde_json::to_vec(&job).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    let steam =
        PathBuf::from(env::var_os("ProgramFiles(x86)").ok_or("Steam directory unavailable")?)
            .join(r"Steam\steam.exe");
    std::process::Command::new(steam)
        .args([
            "-applaunch",
            "1384160",
            "-windowed",
            if full_hd { "-ResX=1920" } else { "-ResX=1280" },
            if full_hd { "-ResY=1080" } else { "-ResY=720" },
            "-nosplash",
            "-WinY=0",
        ])
        .args((!game_audio).then_some("-nosound"))
        .arg(format!("-WinX={}", desktop_right() + 64))
        .spawn()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let pid = loop {
        if started.elapsed() > Duration::from_secs(120) {
            return Err("Timed out waiting for Strive".into());
        }
        if let Some(pid) = process_id() {
            break pid;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let _placement = placement::Guard::watch(pid);
    let startup = Instant::now();
    while startup.elapsed() < Duration::from_secs(3) {
        move_offscreen(pid);
        thread::sleep(Duration::from_millis(10));
    }
    inject(pid, &dll)?;
    let waiting = Instant::now();
    while waiting.elapsed() < Duration::from_secs(150) {
        move_offscreen(pid);
        let status = fs::read_to_string(directory.join("status.txt")).unwrap_or_default();
        if !status.is_empty() && !status.starts_with("waiting for ") {
            println!("{status}");
            if !status.starts_with("scene request accepted") {
                return Err(status);
            }
            println!("Offline replay process {pid}");
            // Strive can reset the window position when the replay scene opens.
            let guard = Instant::now();
            while guard.elapsed() < Duration::from_secs(12) {
                thread::sleep(Duration::from_millis(10));
                move_offscreen(pid);
            }
            if !move_offscreen(pid) {
                eprintln!("Could not confirm offscreen placement after the scene change.");
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err("Direct replay module did not report a result".into())
}
