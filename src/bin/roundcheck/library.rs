use roundcheck::replay_index::ReplayIndex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, Metadata, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime},
};

const LIMIT: u64 = 8 * 1024 * 1024;
const FOLDER: &str =
    "Cannot read this folder. Use Link folder to select a local SaveGames or account folder.";
const FILE: &str = "Cannot read this replay. Open a regular REP###.sav file up to 8 MiB.";

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(crate) fn check_folder(path: &Path) -> Result<(), String> {
    let mut ancestors: Vec<_> = path
        .ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    while let Some(dir) = ancestors.pop() {
        let meta = dir.symlink_metadata().map_err(|_| FOLDER)?;
        if !meta.is_dir() || linked(&meta) {
            return Err(FOLDER.into());
        }
    }
    Ok(())
}

fn numbered(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper
        .strip_prefix("REP")
        .and_then(|s| s.strip_suffix(".SAV"))
        .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn read_save(path: &Path) -> Result<(Vec<u8>, u64), String> {
    let meta = path.symlink_metadata().map_err(|_| FILE)?;
    if !meta.is_file() || linked(&meta) {
        return Err(FILE.into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path).map_err(|_| FILE)?;
    let meta = file.metadata().map_err(|_| FILE)?;
    if !meta.is_file() || linked(&meta) || !(1..=LIMIT).contains(&meta.len()) {
        return Err(FILE.into());
    }
    let modified = meta.modified().map_err(|_| FILE)?;
    let date = modified
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FILE)?
        .as_millis();
    let mut bytes = vec![0; meta.len() as usize];
    file.read_exact(&mut bytes).map_err(|_| FILE)?;
    let after = file.metadata().map_err(|_| FILE)?;
    if after.len() != meta.len() || after.modified().map_err(|_| FILE)? != modified {
        return Err("Replay changed while reading. Try again.".into());
    }
    Ok((bytes, date as u64))
}

pub fn local_time(ms: u64) -> Option<SYSTEMTIME> {
    let ticks = ms
        .checked_mul(10_000)?
        .checked_add(116_444_736_000_000_000)?;
    let raw = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&raw, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some(local)
}

const INDEX: &str = "REPLAY.sav";

fn index(dir: &Path) -> Option<ReplayIndex> {
    let folder = dir.file_name()?.to_str()?;
    let (bytes, _) = read_save(&dir.join(INDEX)).ok()?;
    ReplayIndex::from_save(&bytes, folder)
}

fn players(index: &ReplayIndex, slot: &Value) -> Option<(usize, Option<u64>)> {
    let number = slot["name"].as_str()?.get(3..6)?.parse().ok()?;
    let replay = &slot["replay"];
    let local = local_time(slot["date"].as_u64()?)?;
    let mut raw = FILETIME::default();
    if unsafe { SystemTimeToFileTime(&local, &mut raw) } == 0 {
        return None;
    }
    let ticks = (u64::from(raw.dwHighDateTime) << 32) | u64::from(raw.dwLowDateTime);
    const MS_TO_1601: u64 = 50_491_123_200_000;
    index.identify(
        number,
        [
            replay["p1Character"].as_u64()?.try_into().ok()?,
            replay["p2Character"].as_u64()?.try_into().ok()?,
        ],
        replay["battleVersion"].as_u64()?.try_into().ok()?,
        MS_TO_1601 + ticks / 10_000,
    )
}

fn identify(dir: &Path, slots: &mut [Value]) {
    if let Some(index) = index(dir) {
        for slot in slots {
            if let Some((side, group)) = players(&index, slot) {
                slot["rival"] = json!(group);
                slot["localSide"] = json!(side);
            }
        }
    }
}

fn slot(path: &Path, name: &str) -> Result<Value, String> {
    let (bytes, date) = read_save(path)?;
    let replay: Value =
        serde_json::from_slice(&roundcheck::replay_json(&bytes)).map_err(|_| FILE)?;
    if replay["ok"] != true {
        return Err("Invalid or incomplete replay.".into());
    }
    Ok(json!({
        "id": format!("{:x}", Sha256::digest(&bytes)),
        "name": name,
        "date": date,
        "size": bytes.len(),
        "replay": replay,
    }))
}

pub fn single(path: &Path) -> Result<Value, String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| numbered(s))
        .ok_or(FILE)?;
    let dir = path.parent().ok_or(FILE)?;
    check_folder(dir).map_err(|_| FILE)?;
    let mut entry = slot(path, name)?;
    identify(dir, std::slice::from_mut(&mut entry));
    Ok(entry)
}

fn enumerate(
    root: &Path,
    mut visit: impl FnMut(&Path, &str) -> Result<(), String>,
) -> Result<(PathBuf, usize), String> {
    let mut dir = root.to_owned();
    let mut skipped = 0usize;

    for level in 0..=1 {
        check_folder(&dir)?;
        let mut account = None;
        let mut direct = false;
        for entry in fs::read_dir(&dir).map_err(|_| FOLDER)? {
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            let filename = entry.file_name();
            let Some(name) = filename.to_str() else {
                continue;
            };
            if numbered(name) {
                direct = true;
                if visit(&entry.path(), name).is_err() {
                    skipped += 1;
                }
            } else if level == 0 && name.bytes().all(|b| b.is_ascii_digit()) {
                let meta = entry.metadata().map_err(|_| FOLDER)?;
                if meta.is_dir() && !linked(&meta) && account.replace(entry.path()).is_some() {
                    return Err("Multiple accounts found. Use Link folder to select one numbered account folder.".into());
                }
            }
        }
        let Some(child) = account.filter(|_| !direct) else {
            break;
        };
        dir = child;
    }
    Ok((dir, skipped))
}

pub type Stamp = Vec<(PathBuf, u64, std::time::SystemTime)>;

pub fn stamp(root: &Path) -> Result<Stamp, String> {
    let mut files = Vec::new();
    let (dir, _) = enumerate(root, |path, _| {
        let meta = path.symlink_metadata().map_err(|_| FILE)?;
        if meta.is_file() && !linked(&meta) {
            files.push((
                path.to_owned(),
                meta.len(),
                meta.modified().map_err(|_| FILE)?,
            ));
        }
        Ok(())
    })?;
    let path = dir.join(INDEX);
    if let Ok(meta) = path.symlink_metadata()
        && meta.is_file()
        && !linked(&meta)
        && let Ok(modified) = meta.modified()
    {
        files.push((path, meta.len(), modified));
    }
    files.sort_unstable();
    Ok(files)
}

pub fn scan(root: &Path) -> Result<(PathBuf, Value), String> {
    let mut slots = Vec::new();
    let (dir, skipped) = enumerate(root, |path, name| {
        slots.push(slot(path, name)?);
        Ok(())
    })?;
    identify(&dir, &mut slots);
    slots.sort_unstable_by(|a, b| {
        b["date"]
            .as_u64()
            .cmp(&a["date"].as_u64())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    let mut identities = std::collections::HashSet::new();
    slots.retain(|s| identities.insert(s["id"].as_str().unwrap().to_owned()));
    Ok((dir, json!({"slots": slots, "skipped": skipped})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("roundcheck-library-{}-{stamp}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn plain(stage: u8) -> Vec<u8> {
        let mut bytes = vec![0; 16 + 0xD542C];
        bytes[..4].copy_from_slice(b"REPL");
        bytes[17] = stage;
        bytes
    }

    #[test]
    #[ignore = "Set ROUNDCHECK_ACCOUNT and ROUNDCHECK_SIDES to a local folder and expected slot-to-side JSON"]
    fn check_local_index() {
        let dir = PathBuf::from(std::env::var_os("ROUNDCHECK_ACCOUNT").unwrap());
        let expected: Value = serde_json::from_slice(
            &fs::read(std::env::var_os("ROUNDCHECK_SIDES").unwrap()).unwrap(),
        )
        .unwrap();
        let (_, data) = scan(&dir).unwrap();
        let slots = data["slots"].as_array().unwrap();
        assert!(!slots.is_empty());
        assert_eq!(slots.len(), expected.as_object().unwrap().len());
        let mut counts = [0; 2];
        for row in slots {
            let name = row["name"].as_str().unwrap();
            let n = name[3..6].parse::<usize>().unwrap();
            let side = expected[n.to_string()].as_u64().unwrap() as usize;
            assert_eq!(row["localSide"], side, "{name}");
            assert_eq!(single(&dir.join(name)).unwrap()["localSide"], side);
            counts[side] += 1;
        }
        println!("Detected sides {counts:?}");
    }

    #[test]
    fn account_and_open_agree_until_slot_changes() {
        let root = Scratch::new();
        let account = root.0.join("12345678901234567");
        fs::create_dir(&account).unwrap();
        let path = account.join("REP044.sav");
        let bytes = plain(7);
        fs::write(&path, &bytes).unwrap();
        let older = account.join("rep001.SAV");
        fs::write(&older, plain(2)).unwrap();
        fs::File::options()
            .write(true)
            .open(older)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis(1_600_000_000_123))
            .unwrap();
        let (dir, data) = scan(&root.0).unwrap();
        assert_eq!(dir, account);
        assert_eq!(data["skipped"], 0);
        assert_eq!(data["slots"].as_array().unwrap().len(), 2);
        assert_eq!(data["slots"][1]["date"], 1_600_000_000_123u64);
        let slot = &data["slots"][0];
        assert_eq!(slot, &single(&path).unwrap());
        assert_eq!(slot["name"], "REP044.sav");
        assert_eq!(slot["size"], bytes.len());
        assert_eq!(slot["id"], format!("{:x}", Sha256::digest(&bytes)));
        assert_eq!(slot["replay"]["stage"], 7);
        assert!(!data.to_string().contains("12345678901234567"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::write(&path, plain(3)).unwrap();
        assert_ne!(single(&path).unwrap()["id"], slot["id"]);
    }

    #[test]
    fn late_index_changes_the_watch_stamp_without_becoming_a_replay() {
        let root = Scratch::new();
        let account = root.0.join("42");
        fs::create_dir(&account).unwrap();
        fs::write(account.join("REP002.sav"), plain(7)).unwrap();
        let before = stamp(&root.0).unwrap();
        fs::write(account.join("REPLAY.sav"), b"REPL").unwrap();
        assert_ne!(stamp(&root.0).unwrap(), before);
        let (_, data) = scan(&root.0).unwrap();
        assert_eq!(data["slots"].as_array().unwrap().len(), 1);
        assert!(data["slots"][0].get("localSide").is_none());
        assert_eq!(data["skipped"], 0);
    }

    #[test]
    fn duplicate_contents_use_one_review_and_prefer_newer_slot() {
        let root = Scratch::new();
        let original = root.0.join("REP001.sav");
        fs::write(&original, plain(7)).unwrap();
        fs::File::options()
            .write(true)
            .open(original)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))
            .unwrap();
        fs::write(root.0.join("REP099.sav"), plain(7)).unwrap();
        let (_, data) = scan(&root.0).unwrap();
        assert_eq!(data["slots"].as_array().unwrap().len(), 1);
        assert_eq!(data["slots"][0]["name"], "REP099.sav");
    }

    #[test]
    fn invalid_slots_do_not_discard_valid_files() {
        let root = Scratch::new();
        let dir = &root.0;
        fs::write(dir.join("REP002.sav"), b"REPL").unwrap();
        fs::create_dir(dir.join("REP003.sav")).unwrap();
        let path = dir.join("REP004.sav");
        fs::write(&path, plain(1)).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        for name in ["REPLAY.sav", "REP01.sav", "REP+01.sav", "REP0001.sav"] {
            fs::write(dir.join(name), b"REPL").unwrap();
            assert!(single(&dir.join(name)).unwrap_err().contains("REP###"));
        }
        fs::write(dir.join("REP005.sav"), plain(5)).unwrap();
        let (actual, data) = scan(dir).unwrap();
        assert_eq!(&actual, dir);
        assert_eq!(data["skipped"], 3);
        assert_eq!(data["slots"].as_array().unwrap().len(), 1);
        assert_eq!(data["slots"][0]["name"], "REP005.sav");
        assert!(single(&path).is_err());
        assert!(single(&dir.join("REP002.sav")).is_err());
    }

    #[test]
    fn no_recursive_discovery_or_ambiguous_account_selection() {
        let root = Scratch::new();
        let nested = root.0.join("123456789").join("987654321");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("REP000.sav"), plain(1)).unwrap();
        assert_eq!(scan(&root.0).unwrap().1, json!({"slots": [], "skipped": 0}));
        fs::create_dir(root.0.join("987654321")).unwrap();
        let message = scan(&root.0).unwrap_err();
        assert!(message.contains("Link folder"));
        assert!(!message.contains("123456789") && !message.contains("987654321"));
    }
}
