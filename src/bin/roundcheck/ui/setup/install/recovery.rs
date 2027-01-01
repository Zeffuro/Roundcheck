use super::*;
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::{Win32::UI::WindowsAndMessaging::*, w};

pub(super) const PLAN: &str = "transaction";
pub(super) fn lock(work: &Path) -> io::Result<File> {
    File::options()
        .write(true)
        .share_mode(0)
        .create(true)
        .truncate(false)
        .open(work.join("lock"))
}

pub(in crate::ui) fn startup() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return true;
    };
    if exe.file_name().is_none_or(|s| s != EXE) {
        return true;
    }
    let Some(dir) = exe.parent() else { return true };
    let root = if dir.ends_with(PREVIOUS) {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    let work = root.join(WORK);
    if !work.join(PLAN).is_file() {
        return true;
    }
    let choice = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            w!(
                "Roundcheck found an interrupted update. Restore the previous installation? Files that cannot be verified will be left alone."
            ),
            w!("Recover Roundcheck"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if choice == IDYES {
        let text = if recover(root).is_ok() {
            w!("Previous installation restored. Open Roundcheck from the main folder.")
        } else {
            w!(
                "Could not restore automatically. Close other copies and retry, or extract a fresh release to a new folder."
            )
        };
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text, w!("Recover Roundcheck"), MB_OK);
        }
    }
    false
}

fn hash(path: &Path) -> io::Result<String> {
    ordinary(path, false)?;
    require(path.metadata()?.len() <= 64 << 20)?;
    Ok(digest(&fs::read(path)?))
}

// Before the plan is published no installed files can have moved. Preserve
// interrupted staging intact and never reuse it as a source of binaries.
pub(super) fn prepare(dir: &Path) -> io::Result<()> {
    let work = dir.join(WORK);
    if !work.try_exists()? {
        return Ok(());
    }
    ordinary(&work, true)?;
    let allowed = ["lock", "fresh", "stage", "pending-plan", "prior"];
    for item in fs::read_dir(&work)? {
        let item = item?;
        require(
            allowed.iter().any(|name| item.file_name() == *name)
                && item.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        )?;
    }
    let guard = lock(&work)?;
    require(!work.join(PLAN).try_exists()?)?;
    let prior = work.join("prior");
    let backup = dir.join(PREVIOUS);
    if prior.try_exists()? && !backup.try_exists()? {
        require(backup_owned(&prior)?)?;
        transfer(&prior, &backup)?;
    }
    drop(guard);
    archive(dir, &work)
}

fn archive(dir: &Path, work: &Path) -> io::Result<()> {
    for index in 0..100 {
        let name = format!(".roundcheck-recovered-{}-{index}", std::process::id());
        let dest = dir.join(name);
        if !dest.try_exists()? {
            return transfer(work, &dest);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub(super) fn recover(dir: &Path) -> io::Result<()> {
    let work = dir.join(WORK);
    let backup = dir.join(PREVIOUS);
    validate_location(&dir.join(EXE))?;
    ordinary(&work, true)?;
    let guard = lock(&work)?;
    let plan = work.join(PLAN);
    ordinary(&plan, false)?;
    require(plan.metadata()?.len() < 4096)?;
    let plan = fs::read_to_string(plan)?;
    let (old, new) = plan.split_once('\n').ok_or(io::ErrorKind::InvalidData)?;
    let prior = work.join("prior");
    let restored = work.join("restored");
    let fresh = work.join("fresh");
    if fresh.try_exists()? || restored.try_exists()? {
        let marker = if fresh.try_exists()? { fresh } else { restored };
        ordinary(&marker, true)?;
        require(hash(&marker.join(MARKER))? == old && digest(fingerprint(dir)?.as_bytes()) == old)?;
        if prior.try_exists()? {
            require(backup_owned(&prior)?)?;
            transfer(&prior, &backup)?;
        }
        drop(guard);
        return archive(dir, &work);
    }
    ordinary(&backup, true)?;
    require(hash(&backup.join(MARKER))? == old)?;
    let manifest = fs::read_to_string(backup.join(MARKER))?;
    let before = manifest.lines().skip(1).collect::<Vec<_>>();
    let after = new.lines().skip(1).collect::<Vec<_>>();
    require(before.len() == PARTS.len() && after.len() == PARTS.len())?;
    let mut restore = vec![];
    for (i, name) in PARTS.iter().enumerate() {
        let path = dir.join(name);
        let saved = backup.join(name);
        let exists = path.try_exists()?;
        if exists {
            let current = hash(&path)?;
            if current == before[i] {
                continue;
            }
            require(current == after[i])?;
        }
        require(hash(&saved)? == before[i])?;
        restore.push((path, saved, exists));
    }
    for (path, saved, exists) in restore {
        if exists {
            transfer(&path, &work.join(path.file_name().unwrap()))?;
        }
        transfer(&saved, &path)?;
    }
    require(fingerprint(dir)? == manifest)?;
    transfer(&backup, &restored)?;
    if prior.try_exists()? {
        require(backup_owned(&prior)?)?;
        transfer(&prior, &backup)?;
    }
    drop(guard);
    archive(dir, &work)
}
