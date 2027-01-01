use super::*;
use crate::ui::setup::{Package, VERSION, select, verify, version};
use serde_json::json;
use std::{
    io::Cursor,
    process::{Child, Stdio},
    time::{Duration, Instant},
};
use zip::{ZipWriter, write::SimpleFileOptions};

mod desktop;

fn image() -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 64;
    bytes.extend_from_slice(b"PE\0\0\x64\x86");
    bytes
}

fn candidate(desktop: Vec<u8>) -> Package {
    let [major, minor, patch] = version(VERSION).unwrap();
    let next = format!("{major}.{minor}.{}", patch + 1);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for name in PARTS.into_iter().rev() {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        if name == EXE {
            zip.write_all(&desktop).unwrap();
        } else if name.ends_with(".exe") || name.ends_with(".dll") {
            zip.write_all(&image()).unwrap();
        } else {
            writeln!(zip, "{name} v{next}").unwrap();
        }
    }
    let mut bytes = zip.finish().unwrap().into_inner();
    let metadata = json!({
        "tag_name": format!("v{next}"), "draft": false, "prerelease": false,
        "assets": [{
            "name": format!("Roundcheck-{next}-windows-x64.zip"),
            "state": "uploaded", "digest": digest(&bytes), "size": bytes.len()
        }]
    });
    let release = serde_json::to_vec(&metadata).unwrap();
    let asset = select(&release, VERSION).unwrap().unwrap();
    assert_eq!(asset.tag, format!("v{next}"));
    assert!(select(&release, &next).unwrap().is_none());
    let package = verify(&asset, &bytes).unwrap();
    assert_eq!(package.last().unwrap(), &desktop);
    assert_eq!(package[0], format!("LICENSE v{next}\n").as_bytes());
    bytes[0] ^= 1;
    assert!(verify(&asset, &bytes).is_none());
    package
}

#[test]
fn interrupted_forward_upgrade_restores_both_generations() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Fixture::new();
    let root = &dir.0;
    let exe = root.join(EXE);
    let previous = root.join(PREVIOUS);
    let original = fingerprint(root).unwrap();
    replace(&exe, &package(1), |_| Ok(())).unwrap();
    let before = fingerprint(root).unwrap();
    let extra = root.join("notes.txt");
    write(&extra, b"keep").unwrap();
    let mut locked = None;
    let result = replace(&exe, &candidate(image()), |_| {
        locked = Some(
            File::options()
                .read(true)
                .share_mode(1)
                .open(root.join("README.md"))?,
        );
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(result, Err(Failure::Recovery));
    assert_eq!(fs::read(&exe).unwrap(), package(1)[0]);
    assert!(recovery::recover(root).is_err());
    drop(locked);
    recovery::recover(root).unwrap();
    assert_eq!(fingerprint(root).unwrap(), before);
    assert!(backup_owned(&previous).unwrap());
    assert_eq!(fingerprint(&previous).unwrap(), original);
    assert_eq!(fs::read(extra).unwrap(), b"keep");
    assert!(!root.join(WORK).exists());
}

struct Running(Child);

impl Running {
    fn finish(&mut self) {
        let start = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert!(status.success(), "process exited with {status}");
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "exit timed out");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "Build roundcheck-desktop --release first. Runs an isolated Windows preview."]
fn forward_upgrade_starts_desktop() {
    let this = std::env::current_exe().unwrap();
    if this.file_name().unwrap() == EXE {
        assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
        return;
    }
    let desktop = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/release")
        .join(EXE);
    let files = candidate(fs::read(desktop).expect("build the release desktop first"));
    let dir = Fixture::new();
    let root = &dir.0;
    let exe = root.join(EXE);
    fs::copy(this, &exe).unwrap();
    let data = root.join("local data");
    fs::create_dir(&data).unwrap();
    let extra = data.join("notes.txt");
    write(&extra, b"keep").unwrap();
    let before = fingerprint(root).unwrap();
    let mut old = Running(
        Command::new(&exe)
            .args([
                "--ignored",
                "--exact",
                "ui::setup::install::tests::forward::forward_upgrade_starts_desktop",
            ])
            .stdin(Stdio::piped())
            .env("LOCALAPPDATA", &data)
            .current_dir(root)
            .spawn()
            .unwrap(),
    );
    let mut updated = None;
    replace(&exe, &files, |installed| {
        let command = restart_command(installed, old.0.id());
        assert_eq!(command.get_program(), exe);
        assert!(
            command
                .get_args()
                .eq(["--after-update", &old.0.id().to_string()])
        );
        updated = Some(desktop::Preview::start(&command, &data)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(old.0.try_wait().unwrap(), None);
    drop(old.0.stdin.take());
    old.finish();
    updated.unwrap().check_and_close();
    for (name, expected) in PARTS.into_iter().zip(files) {
        assert_eq!(
            digest(&fs::read(root.join(name)).unwrap()),
            digest(&expected),
            "{name}"
        );
    }
    let previous = root.join(PREVIOUS);
    assert!(backup_owned(&previous).unwrap());
    assert_eq!(fingerprint(&previous).unwrap(), before);
    assert_eq!(fs::read(extra).unwrap(), b"keep");
    assert!(!root.join(WORK).exists());
}
