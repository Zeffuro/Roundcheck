use super::{PARTS, digest};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, MoveFileExW};

const PREVIOUS: &str = ".roundcheck-previous";
const WORK: &str = ".roundcheck-updating";
const MARKER: &str = ".roundcheck-backup";
const EXE: &str = "roundcheck-desktop.exe";

#[derive(Debug, PartialEq)]
pub enum Failure {
    Install,
    Recovery,
}

fn require(condition: bool) -> io::Result<()> {
    condition
        .then_some(())
        .ok_or_else(|| io::Error::other("Invalid portable installation"))
}

fn ordinary(path: &Path, directory: bool) -> io::Result<()> {
    let info = path.symlink_metadata()?;
    require(
        info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && if directory {
                info.is_dir()
            } else {
                info.is_file() && info.len() > 0
            },
    )
}

pub(in crate::ui) mod recovery;
fn validate_location(exe: &Path) -> io::Result<&Path> {
    let root = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    require(exe.is_absolute() && exe.file_name().is_some_and(|s| s == EXE))?;
    let mut path = PathBuf::new();
    for component in root.components() {
        path.push(component);
        match component {
            Component::Prefix(prefix) => {
                require(matches!(prefix.kind(), std::path::Prefix::Disk(_)))?
            }
            Component::RootDir => {}
            Component::Normal(name) => {
                require(!name.eq_ignore_ascii_case(PREVIOUS) && !name.eq_ignore_ascii_case(WORK))?;
                ordinary(&path, true)?;
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    for name in [".fingerprint", "Cargo.toml", ".git", MARKER] {
        require(!root.join(name).try_exists()?)?;
    }
    Ok(root)
}
fn root(exe: &Path) -> io::Result<&Path> {
    let root = validate_location(exe)?;
    for name in PARTS {
        ordinary(&root.join(name), false)?;
    }
    Ok(root)
}

pub(super) fn portable() -> bool {
    std::env::current_exe().is_ok_and(|exe| root(&exe).is_ok())
}

fn fingerprint(dir: &Path) -> io::Result<String> {
    let mut marker = String::from("Roundcheck portable backup v1\n");
    for name in PARTS {
        let path = dir.join(name);
        ordinary(&path, false)?;
        let mut bytes = Vec::new();
        const LIMIT: u64 = 64 * 1024 * 1024;
        let size = File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        require(size as u64 <= LIMIT)?;
        marker.push_str(&digest(&bytes));
        marker.push('\n');
    }
    Ok(marker)
}

fn backup_owned(dir: &Path) -> io::Result<bool> {
    if !dir.try_exists()? {
        return Ok(false);
    }
    ordinary(dir, true)?;
    for item in fs::read_dir(dir)? {
        let name = item?.file_name();
        require(name == MARKER || PARTS.iter().any(|part| name == *part))?;
    }
    let marker = dir.join(MARKER);
    ordinary(&marker, false)?;
    require(marker.metadata()?.len() < 1024 && fs::read_to_string(marker)? == fingerprint(dir)?)?;
    Ok(true)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn verify_contents(path: &Path, expected: &[u8]) -> io::Result<()> {
    ordinary(path, false)?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    require(bytes == expected)
}

// A concurrent file appearing at the destination must stop the transaction.
fn transfer(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn apply(files: &[Vec<u8>; PARTS.len()]) -> Result<(), Failure> {
    let exe = std::env::current_exe().map_err(|_| Failure::Install)?;
    replace(&exe, files, |exe| {
        restart_command(exe, std::process::id()).spawn().map(|_| ())
    })
}

fn restart_command(exe: &Path, parent: u32) -> Command {
    let mut command = Command::new(exe);
    command.arg("--after-update").arg(parent.to_string());
    command
}

fn replace(
    exe: &Path,
    files: &[Vec<u8>; PARTS.len()],
    restart: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), Failure> {
    let root = root(exe).map_err(|_| Failure::Install)?;
    let work = root.join(WORK);
    recovery::prepare(root).map_err(|_| Failure::Install)?;
    fs::create_dir(&work).map_err(|_| Failure::Install)?;
    let guard = recovery::lock(&work).map_err(|_| Failure::Install)?;
    let previous = root.join(PREVIOUS);
    let prior = work.join("prior");
    let fresh = work.join("fresh");
    let staged = work.join("stage");
    let mut moves = Vec::new();
    let mut shift = |from: PathBuf, to: PathBuf| {
        transfer(&from, &to)?;
        moves.push((from, to));
        Ok::<(), io::Error>(())
    };
    let result: io::Result<()> = (|| {
        let rotate = backup_owned(&previous)?;
        fs::create_dir(&fresh)?;
        fs::create_dir(&staged)?;
        write(&fresh.join(MARKER), fingerprint(root)?.as_bytes())?;
        for (name, data) in PARTS.iter().zip(files) {
            write(&staged.join(name), data)?;
        }
        let plan = format!(
            "{}\n{}",
            digest(&fs::read(fresh.join(MARKER))?),
            fingerprint(&staged)?
        );
        let pending = work.join("pending-plan");
        write(&pending, plan.as_bytes())?;
        transfer(&pending, &work.join(recovery::PLAN))?;
        if rotate {
            shift(previous.clone(), prior.clone())?;
        }
        shift(fresh.clone(), previous.clone())?;
        for (name, data) in PARTS.iter().zip(files) {
            let current = root.join(name);
            shift(current.clone(), previous.join(name))?;
            shift(staged.join(name), current.clone())?;
            verify_contents(&current, data)?;
        }
        restart(exe)
    })();

    if result.is_err() {
        for (from, to) in moves.into_iter().rev() {
            transfer(&to, &from).map_err(|_| Failure::Recovery)?;
        }
    }
    let _ = fs::remove_file(work.join(recovery::PLAN));
    drop(guard);
    let _ = fs::remove_file(work.join("lock"));
    if result.is_ok() && matches!(backup_owned(&prior), Ok(true)) {
        for name in PARTS.into_iter().chain([MARKER]) {
            let _ = fs::remove_file(prior.join(name));
        }
        let _ = fs::remove_dir(prior);
    }
    if ordinary(&staged, true).is_ok() {
        if result.is_err() {
            for (name, data) in PARTS.into_iter().zip(files) {
                let path = staged.join(name);
                if verify_contents(&path, data).is_ok() {
                    let _ = fs::remove_file(path);
                }
            }
        }
        let _ = fs::remove_dir(staged);
    }
    if result.is_err() && ordinary(&fresh, true).is_ok() {
        let _ = fs::remove_file(fresh.join(MARKER));
        let _ = fs::remove_dir(fresh);
    }
    if fs::remove_dir(&work).is_err() {
        let leftover = root.join(format!(".roundcheck-recovery-{}", std::process::id()));
        let _ = transfer(&work, &leftover);
    }
    result.map_err(|_| Failure::Install)
}

#[cfg(test)]
mod tests;
