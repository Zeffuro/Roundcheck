use super::*;

mod forward;

struct Fixture(PathBuf);
#[test]
fn failed_reverse_move_leaves_the_backup_recoverable() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Fixture::new();
    let exe = dir.0.join(EXE);
    let mut held = None;
    let result = replace(&exe, &package(3), |path| {
        held = Some(File::options().read(true).share_mode(1).open(path)?);
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(result, Err(Failure::Recovery));
    drop(held);
    assert!(backup_owned(&dir.0.join(PREVIOUS)).unwrap());
    recovery::recover(&dir.0).unwrap();
    assert_eq!(fs::read(exe).unwrap(), b"old");
}

#[test]
#[ignore = "Runs a copy of the test executable in a temporary portable installation"]
fn replace_running_windows_executable_and_restart() {
    const STEP: &str = "ROUNDCHECK_PORTABLE_FIXTURE";
    let exe = std::env::current_exe().unwrap();
    let run = |target: &Path, stage: &str| {
        Command::new(target)
            .args([
                "replace_running_windows_executable_and_restart",
                "--ignored",
                "--nocapture",
            ])
            .env(STEP, stage)
            .status()
    };
    match std::env::var(STEP).as_deref() {
        Ok("install") => {
            let mut candidate = package(2);
            *candidate.last_mut().unwrap() = fs::read(&exe).unwrap();
            replace(&exe, &candidate, |target| {
                require(run(target, "restarted")?.success())
            })
            .unwrap();
        }
        Ok("restarted") => {
            assert_eq!(fs::read(exe.with_file_name(PARTS[0])).unwrap(), vec![2; 16]);
            assert!(backup_owned(&exe.with_file_name(PREVIOUS)).unwrap());
            write(&exe.with_file_name("restarted"), b"yes").unwrap();
        }
        _ => {
            let dir = Fixture::new();
            let target = dir.0.join(EXE);
            fs::copy(&exe, &target).unwrap();
            assert!(run(&target, "install").unwrap().success());
            assert_eq!(fs::read(dir.0.join("restarted")).unwrap(), b"yes");
            assert!(!dir.0.join(WORK).exists());
        }
    }
}

#[test]
fn interrupted_swap_can_recover_even_with_missing_executable() {
    let dir = Fixture::new();
    let root = &dir.0;
    let before = fingerprint(root).unwrap();
    let work = root.join(WORK);
    let previous = root.join(PREVIOUS);
    fs::create_dir(&work).unwrap();
    fs::create_dir(&previous).unwrap();
    write(&previous.join(MARKER), before.as_bytes()).unwrap();
    for name in PARTS {
        transfer(&root.join(name), &previous.join(name)).unwrap();
        write(&root.join(name), b"new").unwrap();
    }
    let plan = format!(
        "{}\n{}",
        digest(before.as_bytes()),
        fingerprint(root).unwrap()
    );
    write(&work.join(recovery::PLAN), plan.as_bytes()).unwrap();
    transfer(&root.join(EXE), &work.join("pending")).unwrap();
    fs::write(root.join("README.md"), "user").unwrap();
    assert!(recovery::recover(root).is_err());
    assert_eq!(fs::read(root.join("README.md")).unwrap(), b"user");
    fs::write(root.join("README.md"), "new").unwrap();
    recovery::recover(root).unwrap();
    assert_eq!(fingerprint(root).unwrap(), before);
    assert!(!work.exists());
}

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "Roundcheck portable test {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        for name in PARTS {
            fs::write(path.join(name), b"old").unwrap();
        }
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn package(value: u8) -> [Vec<u8>; PARTS.len()] {
    PARTS.map(|_| vec![value; 16])
}

#[test]
fn upgrade_rotates_one_backup_and_rolls_back_a_failed_restart() {
    let dir = Fixture::new();
    let root = &dir.0;
    let exe = root.join(EXE);
    let backup = root.join(PREVIOUS);
    fs::write(root.join("items.json"), "keep").unwrap();
    replace(&exe, &package(1), |_| Ok(())).unwrap();
    assert!(backup_owned(&backup).unwrap());
    assert!(super::root(&backup.join(EXE)).is_err());
    assert_eq!(fs::read(backup.join(EXE)).unwrap(), b"old");
    let result = replace(&exe, &package(2), |installed| {
        assert_eq!(fs::read(installed)?, package(2)[3]);
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(result, Err(Failure::Install));
    for name in PARTS {
        assert_eq!(fs::read(root.join(name)).unwrap(), package(1)[0]);
        assert_eq!(fs::read(backup.join(name)).unwrap(), b"old");
    }
    replace(&exe, &package(3), |_| Ok(())).unwrap();
    assert_eq!(fs::read(backup.join(EXE)).unwrap(), package(1)[3]);
    assert_eq!(fs::read(exe).unwrap(), package(3)[3]);
    assert_eq!(fs::read(root.join("items.json")).unwrap(), b"keep");
    assert!(!root.join(WORK).exists());
}

#[test]
fn refuse_a_source_tree_lock_or_unrecognized_backup() {
    let dir = Fixture::new();
    let root = &dir.0;
    let exe = root.join(EXE);
    let attempt = || replace(&exe, &package(1), |_| panic!("unexpected launch"));
    for marker in ["Cargo.toml", ".fingerprint", WORK] {
        let file = root.join(marker);
        fs::write(&file, "keep").unwrap();
        assert_eq!(attempt(), Err(Failure::Install));
        assert_eq!(fs::read(&file).unwrap(), b"keep");
        fs::remove_file(file).unwrap();
    }
    let backup = root.join(PREVIOUS);
    fs::create_dir(&backup).unwrap();
    fs::write(backup.join("user"), "keep").unwrap();
    assert_eq!(attempt(), Err(Failure::Install));
    assert_eq!(fs::read(backup.join("user")).unwrap(), b"keep");
    assert_eq!(fs::read(exe).unwrap(), b"old");
}

#[test]
fn tampered_backups_are_never_removed() {
    let dir = Fixture::new();
    let exe = dir.0.join(EXE);
    replace(&exe, &package(1), |_| Ok(())).unwrap();
    let edited = dir.0.join(PREVIOUS).join("README.md");
    fs::write(&edited, "user notes").unwrap();
    assert_eq!(
        replace(&exe, &package(2), |_| panic!()),
        Err(Failure::Install)
    );
    assert_eq!(fs::read(edited).unwrap(), b"user notes");
    assert_eq!(fs::read(exe).unwrap(), package(1)[3]);
}

#[test]
fn cleanup_preserves_a_backup_edited_during_rotation() {
    let dir = Fixture::new();
    let exe = dir.0.join(EXE);
    replace(&exe, &package(1), |_| Ok(())).unwrap();
    replace(&exe, &package(2), |installed| {
        fs::write(
            installed.with_file_name(WORK).join("prior/README.md"),
            "user notes",
        )
    })
    .unwrap();
    let leftover = dir
        .0
        .join(format!(".roundcheck-recovery-{}", std::process::id()));
    assert_eq!(
        fs::read(leftover.join("prior/README.md")).unwrap(),
        b"user notes"
    );
    assert!(backup_owned(&dir.0.join(PREVIOUS)).unwrap());
    assert!(!dir.0.join(WORK).exists());
}

#[test]
fn rollback_preserves_edits_made_before_restart_failed() {
    let dir = Fixture::new();
    let exe = dir.0.join(EXE);
    let before = fingerprint(&dir.0).unwrap();
    let result = replace(&exe, &package(2), |installed| {
        fs::write(installed.with_file_name("README.md"), "user notes")?;
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(result, Err(Failure::Install));
    assert_eq!(fingerprint(&dir.0).unwrap(), before);
    let leftover = dir
        .0
        .join(format!(".roundcheck-recovery-{}", std::process::id()));
    assert_eq!(
        fs::read(leftover.join("stage/README.md")).unwrap(),
        b"user notes"
    );
    assert!(!dir.0.join(WORK).exists());
}

#[test]
fn locked_file_mid_upgrade_restores_earlier_moves() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Fixture::new();
    let path = &dir.0;
    let _locked = File::options()
        .read(true)
        .share_mode(1)
        .open(path.join(EXE))
        .unwrap();
    assert_eq!(
        replace(&path.join(EXE), &package(2), |_| panic!()),
        Err(Failure::Install)
    );
    for name in PARTS {
        assert_eq!(fs::read(path.join(name)).unwrap(), b"old");
    }
    assert!(!path.join(PREVIOUS).exists());
    assert!(!path.join(WORK).exists());
}

#[test]
fn abandoned_staging_preserves_partial_files_and_allows_retry() {
    let dir = Fixture::new();
    let work = dir.0.join(WORK);
    fs::create_dir(&work).unwrap();
    let exe = dir.0.join(EXE);
    let hold = recovery::lock(&work).unwrap();
    write(&work.join("pending-plan"), b"incomplete").unwrap();
    assert_eq!(
        replace(&exe, &package(2), |_| panic!()),
        Err(Failure::Install)
    );
    drop(hold);
    replace(&exe, &package(2), |_| Ok(())).unwrap();
    let archived = dir
        .0
        .join(format!(".roundcheck-recovered-{}-0", std::process::id()));
    assert_eq!(
        fs::read(archived.join("pending-plan")).unwrap(),
        b"incomplete"
    );
    assert!(backup_owned(&dir.0.join(PREVIOUS)).unwrap());
    assert_eq!(fs::read(exe).unwrap(), package(2)[0]);
}

#[test]
fn recover_before_first_file_moves_and_after_restoration() {
    let dir = Fixture::new();
    let root = &dir.0;
    let previous = root.join(PREVIOUS);
    let work = root.join(WORK);
    let original = fingerprint(root).unwrap();
    replace(&root.join(EXE), &package(1), |_| Ok(())).unwrap();
    let before = fingerprint(root).unwrap();
    for (name, rotate) in [
        ("fresh", false),
        ("fresh", true),
        ("restored", true),
        ("restored", false),
    ] {
        let marker = work.join(name);
        fs::create_dir_all(&marker).unwrap();
        write(&marker.join(MARKER), before.as_bytes()).unwrap();
        write(
            &work.join(recovery::PLAN),
            format!("{}\n{}", digest(before.as_bytes()), before).as_bytes(),
        )
        .unwrap();
        if rotate {
            transfer(&previous, &work.join("prior")).unwrap();
        }
        assert!(recovery::prepare(root).is_err());
        recovery::recover(root).unwrap();
        assert_eq!(fingerprint(root).unwrap(), before);
        assert_eq!(fingerprint(&previous).unwrap(), original);
        assert!(backup_owned(&previous).unwrap());
        assert!(!work.exists());
    }
}
