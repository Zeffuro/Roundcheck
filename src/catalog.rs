use serde_json::{Value, json};
use std::io::Cursor;

pub const CHARACTERS: [&str; 35] = [
    "Sol",
    "Ky",
    "May",
    "Axl",
    "Chipp",
    "Potemkin",
    "Faust",
    "Millia",
    "Zato",
    "Ramlethal",
    "Leo",
    "Nagoriyuki",
    "Giovanna",
    "Anji",
    "Ino",
    "Goldlewis",
    "Jacko",
    "HappyChaos",
    "Baiken",
    "Testament",
    "Bridget",
    "Sin",
    "Bedman?",
    "Asuka",
    "Johnny",
    "Elphelt",
    "A.B.A",
    "Slayer",
    "Dizzy",
    "Venom",
    "Unika",
    "Lucy",
    "Jam",
    "Robo-Ky",
    "Ragna",
];

fn character(v: &Value) -> Option<String> {
    if let Some(id) = v.as_u64().filter(|id| *id < 256) {
        return Some(
            CHARACTERS
                .get(id as usize)
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Character #{id}")),
        );
    }
    Some(v.as_str()?.to_owned())
}

fn row(v: &Value) -> Option<Value> {
    let (a, b, ca, cb, winner, time, floor) = if let Some(fields) = v.as_array() {
        if fields.len() != 13 {
            return None;
        }
        (&v[5], &v[6], &v[3], &v[4], &v[7], &v[8], &v[2])
    } else {
        let p = &v["players"];
        (
            &p[0],
            &p[1],
            &p[0]["character"],
            &p[1]["character"],
            &v["winner"],
            &v["timestamp"],
            &v["floor"],
        )
    };
    let winner = match (winner.as_u64(), winner.as_str()) {
        (Some(1), _) | (_, Some("Player1")) => 0,
        (Some(2), _) | (_, Some("Player2")) => 1,
        _ => return None,
    };
    let player = |p: &Value| {
        let (id, name) = if p.is_array() {
            (&p[0], &p[1])
        } else {
            (&p["id"], &p["name"])
        };
        let id = match id.as_u64() {
            Some(id) => id.to_string(),
            None => id.as_str()?.to_owned(),
        };
        let name = name.as_str()?;
        if id.is_empty()
            || id.len() > 24
            || !id.bytes().all(|n| n.is_ascii_digit())
            || name.len() > 160
        {
            return None;
        }
        Some(json!({"id":id,"name":name}))
    };
    let floor = match floor.as_u64() {
        Some(99) => "Celestial".into(),
        Some(n @ 1..=10) => format!("F{n}"),
        Some(n) => format!("Floor #{n}"),
        None => floor.as_str()?.to_owned(),
    };
    let chars = [character(ca)?, character(cb)?];
    let time = time.as_str()?;
    if time.len() > 36 || floor.len() > 24 || chars.iter().any(|c| c.is_empty() || c.len() > 48) {
        return None;
    }
    Some(
        json!({"players":[player(a)?,player(b)?],"chars":chars,"time":time,"floor":floor,"winner":winner}),
    )
}

pub fn decode(bytes: &[u8], is_json: bool) -> Option<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > 4_194_304 {
        return None;
    }
    let data: Value = if is_json {
        serde_json::from_slice(bytes).ok()?
    } else {
        if bytes.first() != Some(&0x92) {
            return None;
        }
        let mut reader = Cursor::new(bytes);
        let value: Value = rmp_serde::from_read(&mut reader).ok()?;
        if reader.position() != bytes.len() as u64 {
            return None;
        }
        value
    };
    if is_json && let Some(history) = data.get("history").and_then(Value::as_array) {
        if history.is_empty() || history.len() > 10000 {
            return None;
        }
        let rows = history
            .iter()
            .map(|r| {
                let time = r.get("timestamp")?.as_str()?;
                let opponent = r.get("opponent_character")?.as_str()?;
                let won = r.get("result_win")?.as_bool()?;
                let floor = r.get("floor")?.as_str()?;
                if time.len() > 36 || opponent.len() > 48 || floor.len() > 24 {
                    return None;
                }
                Some(json!({"time":time,"opponent":opponent,"floor":floor,"won":won}))
            })
            .collect::<Option<Vec<_>>>()?;
        return serde_json::to_vec(&json!({"history":rows})).ok();
    }
    let rows = if is_json {
        data.as_array()?
    } else {
        data.get(1)?.get(3)?.as_array()?
    };
    if rows.is_empty() || rows.len() > 10000 {
        return None;
    }
    let list = rows.iter().map(row).collect::<Option<Vec<_>>>()?;
    serde_json::to_vec(&list).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_excludes_personal_fields() {
        let value = json!({"history":[{"opponent_name":"private","timestamp":"2026-01-03 14:01:02",
          "opponent_character":"May","floor":"99","result_win":false}]});
        let out = decode(value.to_string().as_bytes(), true).unwrap();
        assert!(!String::from_utf8(out).unwrap().contains("private"));
    }
    #[test]
    fn reads_legacy_binary_and_ignores_header() {
        let p = json!(["123", "Example", "unused", "unused", 1]);
        let r = json!([
            123,
            0,
            99,
            1,
            18,
            p,
            p,
            2,
            "2022-01-02 12:00:00",
            0,
            0,
            0,
            0
        ]);
        let mut data = rmp_serde::to_vec(&json!([["private"], [0, 0, 1, [r]]])).unwrap();
        let out: Value = serde_json::from_slice(&decode(&data, false).unwrap()).unwrap();
        assert_eq!(out[0]["chars"], json!(["Ky", "Baiken"]));
        assert_eq!(out[0]["winner"], 1);
        assert_eq!(out[0]["floor"], "Celestial");
        assert!(!out.to_string().contains("private"));
        data.push(0);
        assert!(decode(&data, false).is_none());
    }
    #[test]
    fn keeps_large_json_ids_exact() {
        let p = json!({"name":"Example","character":"Sol","id":123456789012345678u64});
        let mut data = json!([{"players":[p,p],"winner":"Player1","timestamp":"2022-01-02T00:00:00Z","floor":"F9"}]);
        let out: Value =
            serde_json::from_slice(&decode(data.to_string().as_bytes(), true).unwrap()).unwrap();
        assert_eq!(out[0]["players"][0]["id"], "123456789012345678");
        data[0]["winner"] = json!("invalid");
        assert!(decode(data.to_string().as_bytes(), true).is_none());
    }
}
