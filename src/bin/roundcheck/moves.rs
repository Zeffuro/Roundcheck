use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

const ROSTER: [&str; 35] = [
    "Sol Badguy",
    "Ky Kiske",
    "May",
    "Axl Low",
    "Chipp Zanuff",
    "Potemkin",
    "Faust",
    "Millia Rage",
    "Zato-1",
    "Ramlethal Valentine",
    "Leo Whitefang",
    "Nagoriyuki",
    "Giovanna",
    "Anji Mito",
    "I-No",
    "Goldlewis Dickinson",
    "Jack-O",
    "Happy Chaos",
    "Baiken",
    "Testament",
    "Bridget",
    "Sin Kiske",
    "Bedman",
    "Asuka R",
    "Johnny",
    "Elphelt Valentine",
    "A.B.A",
    "Slayer",
    "Queen Dizzy",
    "Venom",
    "Unika",
    "Lucy",
    "Jam Kuradoberi",
    "Robo-Ky",
    "Ragna the Bloodedge",
];
const TTL: Duration = Duration::from_secs(7 * 86400);
const MAX_BYTES: usize = 2 << 20;

#[derive(Debug)]
pub struct Book {
    pub rows: Vec<Move>,
    pub cached: bool,
}

#[derive(Debug)]
pub struct Move {
    pub input: String,
    pub name: String,
    pub startup: String,
    pub active: String,
    pub recovery: String,
    pub on_block: String,
    pub damage: String,
}

fn parse(bytes: &[u8], character: &str) -> Result<Vec<Move>, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Dustloop response too large.".into());
    }
    let response: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid Dustloop JSON.")?;
    let entries = response["cargoquery"]
        .as_array()
        .filter(|entries| entries.len() <= 500 && response.get("error").is_none())
        .ok_or("Invalid Dustloop response.")?;
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        let title = &entry["title"];
        if title["chara"] != character {
            return Err("Unexpected Dustloop character.".into());
        }
        let field = |key: &str| match &title[key] {
            Value::String(s) => Ok(s.trim().to_owned()),
            Value::Number(n) => Ok(n.to_string()),
            Value::Null => Ok(String::new()),
            _ => Err(format!("Invalid Dustloop field {key}.")),
        };
        let input = field("input")?;
        let name = field("name")?;
        if input.is_empty() && name.is_empty() {
            continue;
        }
        rows.push(Move {
            input,
            name,
            startup: field("startup")?,
            active: field("active")?,
            recovery: field("recovery")?,
            on_block: field("onBlock")?,
            damage: field("damage")?,
        });
    }
    if rows.is_empty() {
        return Err(format!("No Dustloop moves for {character}."));
    }
    Ok(rows)
}

fn read_cache(path: &Path, character: &str) -> Option<(Book, bool)> {
    let file = fs::File::open(path).ok()?;
    let fresh = file
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .is_ok_and(|age| age < TTL);
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let rows = parse(&bytes, character).ok()?;
    Some((Book { rows, cached: true }, fresh))
}

fn save_cache(dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let written = io::Write::write_all(&mut file, bytes);
    drop(file);
    let result = written.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn cached(id: usize, dir: &Path) -> Option<Book> {
    read_cache(&dir.join(format!("dustloop-{id}.json")), ROSTER.get(id)?).map(|(book, _)| book)
}

pub fn load(id: usize, dir: &Path, force: bool) -> Result<Book, String> {
    load_with(id, dir, force, crate::http::dustloop)
}

fn load_with(
    id: usize,
    dir: &Path,
    force: bool,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>, String>,
) -> Result<Book, String> {
    let character = *ROSTER.get(id).ok_or("Unknown character ID.")?;
    let path = dir.join(format!("dustloop-{id}.json"));
    let fallback = match read_cache(&path, character) {
        Some((book, true)) if !force => return Ok(book),
        Some((book, _)) => Some(book),
        None => None,
    };
    let query = format!(
        "/wiki/api.php?action=cargoquery&tables=MoveData_GGST&fields=chara%2Cinput%2Cname%2Cstartup%2Cactive%2Crecovery%2ConBlock%2Cdamage&where=chara%3D%27{}%27&limit=500&format=json",
        character.replace(' ', "%20")
    );
    fetch(&query)
        .and_then(|bytes| {
            let rows = parse(&bytes, character)?;
            let _ = save_cache(dir, &path, &bytes);
            Ok(Book {
                rows,
                cached: false,
            })
        })
        .or_else(|error| fallback.ok_or(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KY: &[u8] = br#"{"cargoquery":[{"title":{"chara":"Ky Kiske","input":"214K",
        "name":"Foudre Arc","startup":"24","active":"11","recovery":"6",
        "onBlock":"-2~+7 [+5~+12]","damage":"40 [44]"}}]}"#;

    #[test]
    fn preserves_frame_variants_and_rejects_bad_responses() {
        let rows = parse(KY, "Ky Kiske").unwrap();
        let row = &rows[0];
        assert_eq!(row.input, "214K");
        assert_eq!(row.name, "Foudre Arc");
        assert_eq!(row.startup, "24");
        assert_eq!(row.active, "11");
        assert_eq!(row.recovery, "6");
        assert_eq!(row.on_block, "-2~+7 [+5~+12]");
        assert_eq!(row.damage, "40 [44]");
        assert!(parse(KY, "May").is_err());
        assert!(parse(br#"{"cargoquery":[]}"#, "May").is_err());
        assert!(parse(br#"{"error":{}}"#, "May").is_err());
    }

    #[test]
    fn rejects_unknown_ids_before_fetch() {
        for id in [35, usize::MAX] {
            assert!(load_with(id, Path::new(""), false, |_| panic!()).is_err());
        }
    }

    #[test]
    fn cache_expiry_refresh_and_failure() {
        let dir = std::env::temp_dir().join(format!("roundcheck-moves-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let first = load_with(1, &dir, false, |query| {
            assert!(query.ends_with("where=chara%3D%27Ky%20Kiske%27&limit=500&format=json"));
            Ok(KY.to_vec())
        })
        .unwrap();
        assert!(!first.cached);
        assert_eq!(cached(1, &dir).unwrap().rows[0].input, "214K");
        assert!(cached(20, &dir).is_none());
        assert!(load_with(1, &dir, false, |_| panic!()).unwrap().cached);
        assert!(
            load_with(1, &dir, true, |_| Ok(b"invalid".to_vec()))
                .unwrap()
                .cached
        );
        let path = dir.join("dustloop-1.json");
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - TTL - Duration::from_secs(60))
            .unwrap();
        assert!(
            load_with(1, &dir, false, |_| Err("offline".into()))
                .unwrap()
                .cached
        );
        assert!(
            !load_with(1, &dir, false, |_| Ok(KY.to_vec()))
                .unwrap()
                .cached
        );
        fs::write(&path, b"broken").unwrap();
        assert_eq!(
            load_with(1, &dir, false, |_| Err("offline".into())).unwrap_err(),
            "offline"
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
