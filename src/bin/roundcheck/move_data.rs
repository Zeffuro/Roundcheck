use crate::{http, log::moves, model, roster};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::OnceLock,
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

const EMBEDDED: &[u8] = include_bytes!("../../../data/moves.json");
const DAY: Duration = Duration::from_secs(86400);
pub const LIMIT: u64 = 512 << 10;
static ACTIVE: OnceLock<Manifest> = OnceLock::new();

pub type Variant = (String, String, Vec<String>);
type Entry = (String, String, String);

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    version: u8,
    pub revision: u32,
    pub variants: Vec<Variant>,
    pub moves: Vec<Entry>,
    pub hints: Vec<Entry>,
}

fn lookup<'a>(rows: &'a [Entry], fighter: &str, state: &str) -> Option<&'a str> {
    let i = rows
        .binary_search_by(|(f, s, _)| (f.as_str(), s.as_str()).cmp(&(fighter, state)))
        .ok()?;
    Some(&rows[i].2)
}

fn valid_state(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !lower.starts_with("cmnact")
        && !lower.ends_with("exe")
        && !lower.ends_with("exe_far")
        && !lower.ends_with("_end")
        && !matches!(name, "NmlAtkThrowEnd" | "NmlAtkAirThrowEnd")
}

fn valid_text(text: &str) -> bool {
    (1..=96).contains(&text.len())
        && text.trim() == text
        && !text.contains("  ")
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " !'(),-./:?[]~$+".contains(c))
}

impl Manifest {
    pub fn verified(&self, fighter: &str, state: &str) -> Option<&str> {
        lookup(&self.moves, fighter, state)
    }

    pub fn hint(&self, fighter: &str, state: &str) -> Option<&str> {
        lookup(&self.hints, fighter, state)
    }

    fn valid(&self) -> bool {
        if self.version != 1 || self.revision == 0 || self.moves.is_empty() {
            return false;
        }
        let mut keys = HashSet::new();
        for (command, label, fighters) in &self.variants {
            let state = format!("NmlAtk{command}");
            let mut members = HashSet::new();
            if command.is_empty()
                || !valid_state(&state)
                || command.ends_with("_Moroha")
                || !keys.insert(command)
                || !valid_text(label)
                || moves::shared(None, &state, &[]).is_some()
                || fighters.is_empty()
                || fighters
                    .iter()
                    .any(|f| roster::id(f).is_none() || !members.insert(f))
            {
                return false;
            }
        }
        for rows in [&self.moves, &self.hints] {
            let mut previous = None;
            for (fighter, state, label) in rows {
                let key = (fighter, state);
                if previous >= Some(key)
                    || roster::id(fighter).is_none()
                    || !valid_state(state)
                    || !label
                        .split_once("  ")
                        .is_some_and(|(cmd, name)| valid_text(cmd) && valid_text(name))
                    || moves::shared(Some(fighter), state, &self.variants).is_some()
                {
                    return false;
                }
                previous = Some(key);
            }
        }
        self.hints
            .iter()
            .all(|(f, s, _)| self.verified(f, s).is_none())
    }

    fn extends(&self, old: &Self) -> bool {
        if self.revision <= old.revision {
            return self == old;
        }
        old.moves
            .iter()
            .all(|(f, s, label)| self.verified(f, s) == Some(label.as_str()))
            && old
                .hints
                .iter()
                .all(|(f, s, _)| self.hint(f, s).is_some() || self.verified(f, s).is_some())
            && old.variants.iter().all(|(cmd, label, fighters)| {
                self.variants.iter().any(|(c, l, members)| {
                    c == cmd && l == label && fighters.iter().all(|f| members.contains(f))
                })
            })
    }
}

fn parse(bytes: &[u8]) -> Option<Manifest> {
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let data: Manifest = serde_json::from_slice(bytes).ok()?;
    data.valid().then_some(data)
}

fn embedded() -> Manifest {
    parse(EMBEDDED).expect("Invalid embedded moves")
}

pub fn active() -> &'static Manifest {
    ACTIVE.get_or_init(embedded)
}

fn cached(path: &Path) -> io::Result<Option<Manifest>> {
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidInput.into()),
        Ok(meta) if !(1..=LIMIT).contains(&meta.len()) => return Ok(None),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let bytes = model::read(path, LIMIT).map_err(io::Error::other)?;
    Ok(parse(&bytes))
}

fn load(path: &Path) -> Manifest {
    let base = embedded();
    cached(path)
        .ok()
        .flatten()
        .filter(|data| data.extends(&base))
        .unwrap_or(base)
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn refresh(
    dir: &Path,
    active: &Manifest,
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Duration> {
    fs::create_dir_all(dir)?;
    let mut check = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join("moves.checked"))?;
    let meta = check.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if meta.len() != 0
        && let Ok(age) = meta.modified()?.elapsed()
        && age < DAY
    {
        return Ok(DAY - age);
    }
    if meta.len() == 0 {
        check.write_all(b"1")?;
    }
    check.set_modified(SystemTime::now())?;
    let path = dir.join("moves.json");
    let bytes = fetch()?;
    let data = parse(&bytes)
        .filter(|data| data.extends(active))
        .ok_or(io::ErrorKind::InvalidData)?;
    if let Some(previous) = cached(&path)? {
        if data == previous {
            return Ok(DAY);
        }
        if previous.extends(active) && !data.extends(&previous) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    replace(&path, &bytes)?;
    Ok(DAY)
}

pub fn init(preview: bool) {
    let Ok(root) = model::local() else { return };
    let dir = root.join("Roundcheck");
    let active = ACTIVE.get_or_init(|| load(&dir.join("moves.json")));
    if !preview {
        let _ = std::thread::Builder::new().spawn(move || {
            loop {
                let delay = refresh(&dir, active, http::move_data).unwrap_or(DAY);
                std::thread::sleep(delay);
            }
        });
    }
}

#[cfg(test)]
mod tests;
