use crate::{http, model};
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

const EMBEDDED: &[u8] = include_bytes!("../../../data/roster.json");
const DAY: Duration = Duration::from_secs(86400);
pub const LIMIT: u64 = 64 << 10;
static ACTIVE: OnceLock<Vec<Character>> = OnceLock::new();

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Character {
    id: u8,
    pub name: String,
    puddle: Option<String>,
    pub dustloop: String,
    pub slug: String,
    pub mini: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    characters: Vec<Character>,
}

fn token(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && !matches!(s, "con" | "aux" | "nul" | "prn")
        && !(s.len() == 4
            && (s.starts_with("com") || s.starts_with("lpt"))
            && s.as_bytes()[3].is_ascii_digit())
}

fn name(s: &str, extra: &[u8]) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.trim() == s
        && !s.contains("..")
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn parse(bytes: &[u8], prefix: &[Character]) -> Option<Vec<Character>> {
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let data: Manifest = serde_json::from_slice(bytes).ok()?;
    let rows = data.characters;
    if data.version != 1
        || rows.len() < roundcheck::CHARACTERS.len()
        || rows.len() > 256
        || !rows.starts_with(prefix)
    {
        return None;
    }
    let mut names = HashSet::new();
    let mut books = HashSet::new();
    let mut slugs = HashSet::new();
    let mut codes = HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(code) = &row.puddle
            && (code.len() != 2
                || !code.bytes().all(|b| b.is_ascii_uppercase())
                || !codes.insert(code))
        {
            return None;
        }
        if usize::from(row.id) != i
            || roundcheck::CHARACTERS
                .get(i)
                .is_some_and(|&n| n != row.name)
            || !name(&row.name, b".-?")
            || !name(&row.dustloop, b" .-")
            || !token(&row.slug)
            || row.mini.as_deref().is_some_and(|s| !token(s))
            || !names.insert(row.name.to_ascii_lowercase())
            || !books.insert(row.dustloop.to_ascii_lowercase())
            || !slugs.insert(&row.slug)
        {
            return None;
        }
    }
    Some(rows)
}

fn embedded() -> Vec<Character> {
    parse(EMBEDDED, &[]).expect("Invalid embedded roster")
}

pub fn all() -> &'static [Character] {
    ACTIVE.get_or_init(embedded)
}

pub fn id(name: &str) -> Option<usize> {
    all().iter().position(|row| row.name == name)
}

pub fn packed(id: usize) -> Option<&'static str> {
    Some(&all().get(id)?.name)
}

fn cached(path: &Path) -> io::Result<Option<Vec<Character>>> {
    let meta = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !(1..=LIMIT).contains(&meta.len()) {
        return Ok(None);
    }
    let bytes = model::read(path, LIMIT).map_err(io::Error::other)?;
    Ok(parse(&bytes, &[]))
}

fn load(path: &Path) -> Vec<Character> {
    let base = embedded();
    cached(path)
        .ok()
        .flatten()
        .filter(|rows| rows.starts_with(&base))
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
    active: &[Character],
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Duration> {
    fs::create_dir_all(dir)?;
    // Serialize writers and rate-limit even failed checks across launches.
    let mut check = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join("roster.checked"))?;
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
    let path = dir.join("roster.json");
    let bytes = fetch()?;
    let rows = parse(&bytes, active).ok_or(io::ErrorKind::InvalidData)?;
    if let Some(prefix) = cached(&path)? {
        if !rows.starts_with(&prefix) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if rows.len() == prefix.len() {
            return Ok(DAY);
        }
    }
    replace(&path, &bytes)?;
    Ok(DAY)
}

pub fn init(preview: bool) {
    let Ok(root) = model::local() else { return };
    let dir = root.join("Roundcheck");
    let active = ACTIVE.get_or_init(|| load(&dir.join("roster.json")));
    if !preview {
        let _ = std::thread::Builder::new().spawn(move || {
            loop {
                let delay = refresh(&dir, active, http::roster).unwrap_or(DAY);
                std::thread::sleep(delay);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn appended() -> Value {
        let mut data: Value = serde_json::from_slice(EMBEDDED).unwrap();
        let rows = data["characters"].as_array_mut().unwrap();
        rows.push(json!({"id":rows.len(),"name":"Example","dustloop":"Example One","slug":"ex1"}));
        data
    }

    #[test]
    fn accepts_contiguous_additions_with_optional_minis() {
        let base = embedded();
        for (i, &name) in roundcheck::CHARACTERS.iter().enumerate() {
            assert_eq!(packed(i), Some(name));
            assert_eq!(id(name), Some(i));
        }
        let mut data = appended();
        let rows = parse(&serde_json::to_vec(&data).unwrap(), &base).unwrap();
        assert_eq!(rows.len(), base.len() + 1);
        assert!(rows.last().unwrap().mini.is_none());
        data["characters"][base.len()]["mini"] = json!("ex_a");
        let changed = serde_json::to_vec(&data).unwrap();
        assert!(parse(&changed, &base).is_some());
        assert!(parse(&changed, &rows).is_none());
    }

    #[test]
    fn rejects_reordering_and_changes_to_existing_identities() {
        let base = embedded();
        let mut changed = appended();
        changed["characters"].as_array_mut().unwrap().swap(0, 1);
        assert!(parse(&serde_json::to_vec(&changed).unwrap(), &[]).is_none());
        changed["characters"][0]["id"] = json!(0);
        changed["characters"][1]["id"] = json!(1);
        assert!(parse(&serde_json::to_vec(&changed).unwrap(), &[]).is_none());
        let mut data = appended();
        data["characters"][0]["slug"] = json!("different");
        assert!(parse(&serde_json::to_vec(&data).unwrap(), &base).is_none());
    }

    #[test]
    fn rejects_unsafe_or_malformed_data() {
        let base = embedded();
        assert!(parse(b"{", &base).is_none());
        let mut padded = EMBEDDED.to_vec();
        padded.resize(LIMIT as usize + 1, b' ');
        assert!(parse(&padded, &base).is_none());
        let mut data = appended();
        data["version"] = json!(2);
        assert!(parse(&serde_json::to_vec(&data).unwrap(), &base).is_none());
        for (field, value) in [
            ("id", json!(0)),
            ("id", json!(256)),
            ("id", json!(base.len() + 1)),
            ("name", json!("sOl")),
            ("name", json!("")),
            ("name", json!("Bad\nName")),
            ("puddle", json!("SO")),
            ("puddle", json!("XYZ")),
            ("slug", json!("../ky")),
            ("slug", json!("con")),
            ("slug", json!("kyk")),
            ("mini", json!(r"..\ky")),
            ("mini", json!("a%2fb")),
            ("mini", json!("a".repeat(33))),
            ("dustloop", json!("Ky Kiske")),
            ("dustloop", json!("x' OR 'x")),
            ("dustloop", json!("A&B")),
            ("url", json!("https://example.invalid/")),
        ] {
            let mut data = appended();
            data["characters"][base.len()][field] = value;
            assert!(
                parse(&serde_json::to_vec(&data).unwrap(), &base).is_none(),
                "{field}"
            );
        }
    }

    #[test]
    fn cached_addition_is_usable_after_restart_without_network() {
        use std::{env, process};
        const CHILD: &str = "ROUNDCHECK_TEST_ROSTER_CHILD";
        let next = embedded().len();
        if env::var_os(CHILD).is_some() {
            init(true);
            assert_eq!(id("Example"), Some(next));
            let entry = json!({"id":"0", "replay":{"p1Character":next, "p2Character":1}});
            let slot = model::Slot::from_entry(&entry, None).unwrap();
            assert_eq!(slot.chars, ["Example", "Ky"]);
            let dir = model::local().unwrap().join("Roundcheck");
            for faces in [true, false] {
                assert_eq!(
                    crate::icons::asset(&dir, next, faces),
                    (dir.join("ex1.jpg"), true)
                );
            }
            let book = crate::moves::cached(next, &dir).unwrap();
            assert_eq!(book.rows[0].input, "5P");
            return;
        }
        let root = env::temp_dir().join(format!("roundcheck-restart-{}", process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join("Roundcheck");
        refresh(&dir, all(), || Ok(serde_json::to_vec(&appended()).unwrap())).unwrap();
        let book = dir.join(format!("dustloop-{next}.json"));
        fs::write(
            &book,
            br#"{"cargoquery":[{"title":{"chara":"Example One","input":"5P"}}]}"#,
        )
        .unwrap();
        let result = process::Command::new(env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("LOCALAPPDATA", &root)
            .args([
                "--exact",
                "roster::tests::cached_addition_is_usable_after_restart_without_network",
            ])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && output.contains("1 passed"),
            "{output}"
        );
        for path in [book, dir.join("roster.json"), dir.join("roster.checked")] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn daily_refresh_is_for_next_run_and_preserves_a_longer_cache_offline() {
        let dir = std::env::temp_dir().join(format!("roundcheck-roster-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("roster.json");
        let marker = dir.join("roster.checked");
        let active = load(&path);
        assert_eq!(active, embedded());
        fs::write(&path, b"broken").unwrap();
        assert_eq!(load(&path), active);
        let good = serde_json::to_vec(&appended()).unwrap();
        refresh(&dir, &active, || Ok(good.clone())).unwrap();
        assert_eq!(load(&path).len(), active.len() + 1);
        assert_eq!(all().len(), active.len());
        refresh(&dir, &active, || panic!("duplicate request")).unwrap();
        let mut changed = appended();
        changed["characters"][active.len()]["name"] = json!("Different");
        for reply in [
            Err(io::ErrorKind::TimedOut.into()),
            Ok(b"invalid".to_vec()),
            Ok(EMBEDDED.to_vec()),
            Ok(serde_json::to_vec(&changed).unwrap()),
        ] {
            File::options()
                .write(true)
                .open(&marker)
                .unwrap()
                .set_modified(SystemTime::now() - DAY - Duration::from_secs(5))
                .unwrap();
            assert!(refresh(&dir, &active, || reply).is_err());
            assert_eq!(fs::read(&path).unwrap(), good);
            refresh(&dir, &active, || panic!("retry before next day")).unwrap();
        }
        fs::remove_file(marker).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
