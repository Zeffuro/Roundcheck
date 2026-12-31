use super::*;
use serde_json::{Value, json};

fn fixture() -> Value {
    let mut data: Value = serde_json::from_slice(EMBEDDED).unwrap();
    data["revision"] = json!(embedded().revision + 1);
    data
}

fn bytes(data: &Value) -> Vec<u8> {
    serde_json::to_vec(data).unwrap()
}

#[test]
fn rejects_malformed_ambiguous_and_unsafe_data() {
    assert!(parse(b"{").is_none());
    let mut padded = EMBEDDED.to_vec();
    padded.resize(LIMIT as usize + 1, b' ');
    assert!(parse(&padded).is_none());
    let mut data = fixture();
    for (field, value) in [
        ("version", json!(2)),
        ("revision", json!(0)),
        ("link", json!("example")),
        ("moves", json!([])),
        ("variants", json!([["5A", "6H", ["Ky"]]])),
        ("variants", json!([["5A_Moroha", "6H", ["A.B.A"]]])),
        ("variants", json!([["5X", "6H", ["Ky", "Ky"]]])),
        ("variants", json!([["5X", "6H", ["Unknown"]]])),
    ] {
        let mut bad = data.clone();
        bad[field] = value;
        assert!(parse(&bytes(&bad)).is_none(), "{field}");
    }
    for (col, value) in [
        (0, "A"),
        (1, "bad name"),
        (1, "GiveUp_exe"),
        (1, "CmnActStand"),
        (1, "NmlAtk5CNear"),
        (1, "NmlAtkAir5C_Moroha"),
        (1, "NmlAtkThrow"),
        (2, "bad\nname"),
        (2, "5H  bad\0name"),
        (2, "5H  bad  name"),
        (2, "  Missing"),
        (2, "5H  bad\u{202e}name"),
    ] {
        let mut bad = data.clone();
        bad["moves"][0][col] = json!(value);
        assert!(parse(&bytes(&bad)).is_none(), "{value}");
    }
    let mut duplicate = data.clone();
    duplicate["moves"][1] = duplicate["moves"][0].clone();
    assert!(parse(&bytes(&duplicate)).is_none());
    data["hints"] = data["moves"].clone();
    assert!(parse(&bytes(&data)).is_none());
    data["hints"] = json!([]);
    data["moves"].as_array_mut().unwrap().swap(0, 1);
    assert!(parse(&bytes(&data)).is_none());
}

#[test]
fn accepts_new_keys_and_hint_promotions_without_losing_verified_moves() {
    let base = embedded();
    let mut data = fixture();
    data["moves"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Zato", "zzNew", "214P  Example"]));
    let candidate = parse(&bytes(&data)).unwrap();
    assert!(candidate.extends(&base));
    assert_eq!(candidate.verified("Zato", "zzNew"), Some("214P  Example"));
    data["revision"] = json!(base.revision);
    assert!(!parse(&bytes(&data)).unwrap().extends(&base));
    let mut data = fixture();
    let promoted = data["hints"].as_array_mut().unwrap().remove(0);
    let moves = data["moves"].as_array_mut().unwrap();
    moves.push(promoted);
    moves.sort_by(|a, b| (a[0].as_str(), a[1].as_str()).cmp(&(b[0].as_str(), b[1].as_str())));
    assert!(parse(&bytes(&data)).unwrap().extends(&base));
    let mut data = fixture();
    data["moves"][0][2] = json!("214H  Wrong");
    assert!(!parse(&bytes(&data)).unwrap().extends(&base));
    let mut data = fixture();
    data["moves"].as_array_mut().unwrap().remove(0);
    assert!(!parse(&bytes(&data)).unwrap().extends(&base));
    let mut data = fixture();
    data["variants"].as_array_mut().unwrap().remove(0);
    assert!(!parse(&bytes(&data)).unwrap().extends(&base));
}

#[test]
fn cached_moves_follow_new_roster_names_on_restart() {
    use std::{env, process};
    const CHILD: &str = "ROUNDCHECK_TEST_MOVE_UPDATE_CHILD";
    if env::var_os(CHILD).is_some() {
        roster::init(true);
        init(true);
        let id = roster::id("ZzzExample").unwrap() as u8;
        assert_eq!(
            moves::label(Some(id), "NewState").as_deref(),
            Some("214P  Example")
        );
        assert_eq!(moves::hint(Some(id), "Tentative"), Some("236K  Possible"));
        assert_eq!(moves::label(Some(id), "Tentative"), None);
        assert_eq!(moves::label(Some(id), "NmlAtk6B").as_deref(), Some("6K"));
        assert_eq!(moves::label(Some(1), "NewState"), None);
        return;
    }
    let root = env::temp_dir().join(format!("roundcheck-move-restart-{}", process::id()));
    let dir = root.join("Roundcheck");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&dir).unwrap();
    let mut roster: Value =
        serde_json::from_slice(include_bytes!("../../../../data/roster.json")).unwrap();
    let fighters = roster["characters"].as_array_mut().unwrap();
    fighters.push(
        json!({"id":fighters.len(),"name":"ZzzExample","dustloop":"Zzz Example","slug":"zzz"}),
    );
    fs::write(dir.join("roster.json"), bytes(&roster)).unwrap();
    let mut data = fixture();
    data["moves"]
        .as_array_mut()
        .unwrap()
        .push(json!(["ZzzExample", "NewState", "214P  Example"]));
    data["hints"].as_array_mut().unwrap().push(json!([
        "ZzzExample",
        "Tentative",
        "236K  Possible"
    ]));
    let variant = data["variants"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row[0] == "6B")
        .unwrap();
    variant[2].as_array_mut().unwrap().push(json!("ZzzExample"));
    assert!(parse(&bytes(&data)).is_none());
    fs::write(dir.join("moves.json"), bytes(&data)).unwrap();
    let output = process::Command::new(env::current_exe().unwrap())
        .env(CHILD, "1")
        .env("LOCALAPPDATA", &root)
        .args([
            "--exact",
            "move_data::tests::cached_moves_follow_new_roster_names_on_restart",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}"
    );
    for file in ["roster.json", "moves.json"] {
        fs::remove_file(dir.join(file)).unwrap();
    }
    fs::remove_dir(dir).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn daily_cache_is_atomic_monotone_and_applies_next_session() {
    let dir = std::env::temp_dir().join(format!("roundcheck-move-update-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("moves.json");
    let marker = dir.join("moves.checked");
    let age = || {
        File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(SystemTime::now() - DAY - Duration::from_secs(2))
            .unwrap()
    };
    let base = load(&path);
    fs::write(&path, b"broken").unwrap();
    assert_eq!(load(&path), base);
    let updated = bytes(&fixture());
    refresh(&dir, &base, || Ok(updated.clone())).unwrap();
    assert_eq!(load(&path).revision, base.revision + 1);
    assert_eq!(active(), &base);
    refresh(&dir, &base, || panic!("duplicate fetch")).unwrap();
    let mut changed = fixture();
    changed["moves"][0][2] = json!("214H  Wrong");
    for reply in [
        Err(io::ErrorKind::TimedOut.into()),
        Ok(EMBEDDED.to_vec()),
        Ok(b"{}".to_vec()),
        Ok(bytes(&changed)),
    ] {
        age();
        assert!(refresh(&dir, &base, || reply).is_err());
        assert_eq!(fs::read(&path).unwrap(), updated);
        refresh(&dir, &base, || panic!("failure retry")).unwrap();
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, b"other").unwrap();
    let mut newer = fixture();
    newer["revision"] = json!(base.revision + 2);
    age();
    assert!(refresh(&dir, &base, || Ok(bytes(&newer))).is_err());
    assert_eq!(fs::read(&path).unwrap(), updated);
    assert_eq!(fs::read(&tmp).unwrap(), b"other");
    for file in [tmp, marker, path] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}
