use super::super::{library, model::*};
use std::{
    ffi::OsString,
    fs::File,
    io::Write,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        UI::Controls::Dialogs::*,
    },
    w,
};

pub enum Kind {
    Replay,
    Folder,
    History,
    Log,
}

pub fn choose(hwnd: HWND, kind: Kind) -> Option<PathBuf> {
    let mut name = vec![0u16; 32768];
    let (title, filter) = match kind {
        Kind::Replay => (
            w!("Open a numbered replay"),
            w!("Replay slot\0REP???.sav\0"),
        ),
        Kind::Folder => (
            w!("Select any replay in the folder to load all slots"),
            w!("Replay slot\0REP???.sav\0"),
        ),
        Kind::Log => (w!("Open a frame log"), w!("Frame logs\0*.csv;*.jsonl\0")),
        Kind::History => (
            w!("Import match history"),
            w!("Match history\0*.json;*.msgpack;*.mpack;*.bin\0"),
        ),
    };
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrTitle: title,
        lpstrFilter: filter,
        lpstrFile: name.as_mut_ptr(),
        nMaxFile: name.len() as u32,
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut info) } == 0 {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(
        &name[..name.iter().position(|&x| x == 0)?],
    )))
}

pub fn date(ms: u64) -> String {
    if ms == 0 {
        return "Preview".into();
    }
    let Some(t) = ms
        .checked_mul(10000)
        .and_then(|v| v.checked_add(116444736000000000))
    else {
        return String::new();
    };
    let raw = FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&raw, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return String::new();
        }
    }
    format!(
        "{:04}-{:02}-{:02}   {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}

pub fn short_date(ms: u64) -> String {
    let stamp = date(ms);
    let Some((ymd, time)) = stamp.split_once("   ") else {
        return stamp;
    };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = ymd.rsplit('-');
    let day = parts.next().unwrap_or_default();
    let month = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|m| months.get(m.saturating_sub(1)))
        .unwrap_or(&"");
    format!("{month} {day}  {time}")
}
pub fn folder(root: &Path) -> Outcome<(Vec<Slot>, usize)> {
    let (dir, report) = library::scan(root)?;
    let mut skipped = report["skipped"].as_u64().unwrap_or_default() as usize;
    let mut slots = vec![];
    for v in report["slots"].as_array().ok_or("Missing library")? {
        let path = dir.join(v["name"].as_str().ok_or("Missing filename")?);
        match Slot::from_entry(v, Some(path)) {
            Ok(s) => slots.push(s),
            Err(_) => skipped += 1,
        }
    }
    if slots.is_empty() && skipped > 0 {
        return Err(format!(
            "No readable replays ({skipped} skipped). Choose a numbered save with Open."
        ));
    }
    Ok((slots, skipped))
}

pub fn export(data: &impl serde::Serialize, kind: &str) -> Outcome<String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dir = local()?.join("Roundcheck/Exports");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = dir.join(format!("{kind}-{time}.json"));
    let mut file = std::io::BufWriter::new(File::create_new(&path).map_err(|e| e.to_string())?);
    serde_json::to_writer(&mut file, data).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    Ok(format!("Saved {}", path.display()))
}

pub fn history(path: &Path) -> Outcome<Vec<[String; 4]>> {
    fn label(name: &str) -> &str {
        name.strip_prefix("Character #")
            .and_then(|s| s.parse().ok())
            .and_then(crate::roster::packed)
            .unwrap_or(name)
    }
    let json = path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"));
    let data = roundcheck::decode_catalog(&read(path, 4 << 20)?, json)
        .ok_or("Unsupported or empty history.")?;
    let value: serde_json::Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    let rows = value
        .as_array()
        .or_else(|| value["history"].as_array())
        .ok_or("Invalid match history")?;
    Ok(rows
        .iter()
        .map(|r| {
            let matchup = if let Some(opponent) = r["opponent"].as_str() {
                format!("vs {}", label(opponent))
            } else {
                format!(
                    "{}    vs    {}",
                    label(r["chars"][0].as_str().unwrap_or("?")),
                    label(r["chars"][1].as_str().unwrap_or("?"))
                )
            };
            let result = if let Some(won) = r["won"].as_bool() {
                if won { "Win" } else { "Loss" }
            } else if r["winner"] == 0 {
                "P1 won"
            } else {
                "P2 won"
            };
            [
                r["time"].as_str().unwrap_or("").into(),
                matchup,
                r["floor"].as_str().unwrap_or("").into(),
                result.into(),
            ]
        })
        .collect())
}
