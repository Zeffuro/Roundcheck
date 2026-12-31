use std::str::Lines;

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const MAX_COLUMNS: usize = 256;
const WIN_TAIL: usize = 60;
const TIMING: [&str; 4] = ["qpc", "qpc_freq", "call", "dt"];

#[derive(Debug)]
pub struct Stats {
    pub rows: usize,
    pub first: u32,
    pub last: u32,
    pub rounds: usize,
    pub seconds: f64,
    pub match_end: bool,
}

struct Csv<'a> {
    header: Vec<&'a str>,
    lines: Lines<'a>,
}

impl<'a> Csv<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Frame log exceeds 64 MiB".into());
        }
        if !bytes.ends_with(b"\n") {
            return Err("Frame log lacks a final newline".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "Frame log is not UTF-8")?;
        let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
        let mut header = Vec::new();
        for field in lines.next().unwrap_or_default().split(',') {
            if header.len() == MAX_COLUMNS
                || field.is_empty()
                || field.trim() != field
                || field.contains(char::is_control)
                || header.contains(&field)
            {
                return Err("Invalid, duplicate or excessive CSV columns".into());
            }
            header.push(field);
        }
        Ok(Self { header, lines })
    }

    fn column(&self, name: &str) -> Result<usize, String> {
        self.header
            .iter()
            .position(|field| *field == name)
            .ok_or_else(|| format!("Missing CSV column {name}"))
    }

    fn inspect(&self) -> Result<Stats, String> {
        let clock = self.column("qpc")?;
        let frequency = self.column("qpc_freq")?;
        let round = self.column("round")?;
        let frame = self.column("game_frame")?;
        let players = [Player::new(self, "p1")?, Player::new(self, "p2")?];
        let mut stats = Stats {
            rows: 0,
            first: 0,
            last: 0,
            rounds: 1,
            seconds: 0.0,
            match_end: false,
        };
        let (mut start, mut previous, mut hz, mut last_round) = (0, 0, 0, 0);
        let mut win_row = None;
        let mut cells = Vec::with_capacity(self.header.len());
        for (i, line) in self.lines.clone().enumerate() {
            if i >= MAX_ROWS {
                return Err("Frame log exceeds 100,000 rows".into());
            }
            let number = i + 2;
            cells.clear();
            cells.extend(line.split(',').take(self.header.len() + 1));
            if cells.len() != self.header.len() || line.contains(['\r', '\0']) {
                return Err(format!("Malformed CSV at line {number}"));
            }
            let row = Row {
                cells: &cells,
                header: &self.header,
                number,
            };
            let tick = row.integer(clock, 0, MAX_SAFE)?;
            let rate = row.integer(frequency, 1, MAX_SAFE)?;
            let segment = row.integer(round, 0, u32::MAX.into())?;
            let current = row.integer(frame, 0, u32::MAX.into())? as u32;
            if i == 0 {
                if current > 1 {
                    return Err(format!("Missing start: first game frame is {current}"));
                }
                stats.first = current;
                start = tick;
                hz = rate;
            } else {
                if tick <= previous || hz != rate {
                    return Err(format!(
                        "Clock reset, duplicate or frequency change at line {number}"
                    ));
                }
                if !(0..=1).contains(&(segment - last_round)) {
                    return Err(format!("Round reset or skip at line {number}"));
                }
                if stats.last.checked_add(1) != Some(current) {
                    return Err(format!(
                        "Discontinuous game frames {} to {current} at line {number}",
                        stats.last
                    ));
                }
                if segment != last_round {
                    stats.rounds += 1;
                    win_row = None;
                }
            }
            for player in &players {
                if player.validate(&row)? {
                    win_row = Some(i);
                }
            }
            previous = tick;
            last_round = segment;
            stats.last = current;
            stats.rows += 1;
        }
        if stats.rows == 0 {
            return Err("Frame log has no rows".into());
        }
        stats.seconds = (previous - start) as f64 / hz as f64;
        stats.match_end = win_row.is_some_and(|i| stats.rows - i <= WIN_TAIL);
        Ok(stats)
    }
}

const MAX_SAFE: i64 = (1 << 53) - 1;

struct Row<'a> {
    cells: &'a [&'a str],
    header: &'a [&'a str],
    number: usize,
}

impl Row<'_> {
    fn integer(&self, column: usize, min: i64, max: i64) -> Result<i64, String> {
        let value = self.cells[column];
        value
            .parse::<i64>()
            .ok()
            .filter(|n| !value.starts_with('+') && (min..=max).contains(n))
            .ok_or_else(|| format!("Invalid {} at line {}", self.header[column], self.number))
    }
}

struct Player {
    mask: usize,
    action: usize,
    hp: usize,
    position: [usize; 3],
    meters: Vec<usize>,
}

impl Player {
    fn new(csv: &Csv<'_>, prefix: &str) -> Result<Self, String> {
        let column = |suffix| csv.column(&format!("{prefix}_{suffix}"));
        Ok(Self {
            mask: column("rec")?,
            action: column("act")?,
            hp: column("hp")?,
            position: [column("face")?, column("x")?, column("y")?],
            meters: ["tension", "burst", "risc"]
                .into_iter()
                .filter_map(|s| column(s).ok())
                .collect(),
        })
    }

    fn validate(&self, row: &Row<'_>) -> Result<bool, String> {
        row.integer(self.mask, 0, 65535)?;
        row.integer(self.hp, 0, 420)?;
        for index in self.position {
            row.integer(index, -MAX_SAFE, MAX_SAFE)?;
        }
        for &index in &self.meters {
            if !row.cells[index].is_empty() {
                row.integer(index, -MAX_SAFE, MAX_SAFE)?;
            }
        }
        let action = row.cells[self.action].trim();
        if action.is_empty()
            || action.encode_utf16().count() > 256
            || action.contains(char::is_control)
        {
            return Err(format!(
                "Invalid {} at line {}",
                row.header[self.action], row.number
            ));
        }
        let digits = action.strip_prefix('-').unwrap_or(action);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            row.integer(self.action, -MAX_SAFE, MAX_SAFE)?;
        }
        Ok(action == "CmnActMatchWin")
    }
}

pub fn inspect(bytes: &[u8]) -> Result<Stats, String> {
    Csv::open(bytes)?.inspect()
}

pub fn equivalent(a: &[u8], b: &[u8]) -> Result<(), String> {
    let a = Csv::open(a)?;
    let b = Csv::open(b)?;
    if a.inspect()?.rows != b.inspect()?.rows {
        return Err("Frame counts differ".into());
    }
    let mut pairs = Vec::new();
    for (index, field) in a.header.iter().enumerate() {
        if !TIMING.contains(field) {
            pairs.push((index, b.column(field)?));
        }
    }
    if pairs.len()
        != b.header
            .iter()
            .filter(|name| !TIMING.contains(name))
            .count()
    {
        return Err("Gameplay columns differ".into());
    }
    let mut left = Vec::with_capacity(a.header.len());
    let mut right = Vec::with_capacity(b.header.len());
    for (i, (x, y)) in a.lines.zip(b.lines).enumerate() {
        left.clear();
        right.clear();
        left.extend(x.split(','));
        right.extend(y.split(','));
        for &(j, k) in &pairs {
            if left[j] != right[k] {
                return Err(format!("{} differs at line {}", a.header[j], i + 2));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "qpc,qpc_freq,call,dt,round,game_frame,p1_rec,p2_rec,p1_act,p1_face,p1_x,p1_y,p1_hp,p2_act,p2_face,p2_x,p2_y,p2_hp,p1_sprite,p2_sprite,objs,p1_hitby,p2_hitby";
    const FIRST: &str = "100,240,2,0,1,1,65535,0,NmlAtk5P,1,-10,20,420,17,0,50,0,315,sol,kyk,,,";
    const SECOND: &str =
        "104,240,3,4,2,2,0,37,CmnActStand,1,-10,20,0,CmnActMatchWin,0,50,0,315,sol,kyk,,,";

    fn example() -> String {
        format!("\u{feff}{HEADER}\r\n{FIRST}\r\n{SECOND}\r\n")
    }

    #[test]
    fn accepts_windows_rows_and_counts_observed_rounds() {
        let stats = inspect(example().as_bytes()).unwrap();
        assert_eq!(
            (stats.rows, stats.first, stats.last, stats.rounds),
            (2, 1, 2, 2)
        );
        assert_eq!(stats.seconds, 4.0 / 240.0);
        assert!(stats.match_end);
        let zero = format!("{HEADER}\n{}\n", FIRST.replace(",1,1,65535", ",1,0,65535"));
        let stats = inspect(zero.as_bytes()).unwrap();
        assert_eq!(stats.first, 0);
        assert!(!stats.match_end);
    }

    #[test]
    fn rejects_lost_or_repeated_frames_even_across_rounds() {
        for (old, new) in [
            (",1,1,65535", ",1,2,65535"),
            (",2,2,0,37", ",2,0,0,37"),
            (",2,2,0,37", ",2,1,0,37"),
            (",2,2,0,37", ",2,3,0,37"),
            (",2,2,0,37", ",1,3,0,37"),
            (",2,2,0,37", ",3,2,0,37"),
            (",2,2,0,37", ",0,2,0,37"),
            ("104,240", "100,240"),
            ("104,240", "99,240"),
            ("104,240", "104,241"),
            ("100,240", "100,0"),
        ] {
            assert!(
                inspect(example().replace(old, new).as_bytes()).is_err(),
                "{new}"
            );
        }
    }

    #[test]
    fn optional_meters_are_safe_for_review() {
        let valid = format!("{HEADER},p1_risc,p2_risc\n{FIRST},-42,0\n");
        assert!(inspect(valid.as_bytes()).is_ok());
        assert!(inspect(valid.replace("-42", "NaN").as_bytes()).is_err());
        assert!(inspect(valid.replace("-42", "9007199254740992").as_bytes()).is_err());
    }

    #[test]
    fn rejects_truncation_and_invalid_player_data() {
        assert!(inspect(example().trim_end().as_bytes()).is_err());
        assert!(inspect(format!("{HEADER}\n").as_bytes()).is_err());
        for (old, new) in [
            ("p2_rec", "p1_rec"),
            ("p1_face", "unknown"),
            ("kyk,,,", "kyk,,"),
            ("kyk,,,", "kyk,,,,"),
            ("65535", "-1"),
            (",37,", ",65536,"),
            ("NmlAtk5P", " "),
            (",17,", ",,"),
            (",420,", ",421,"),
            (",315,", ",-1,"),
            ("-10", "0.5"),
            ("17,0,50", "17,,50"),
            ("17,0,50", "17,0,9007199254740992"),
            ("CmnActMatchWin,0,50", "CmnActMatchWin,0,NaN"),
        ] {
            assert!(
                inspect(example().replace(old, new).as_bytes()).is_err(),
                "{new}"
            );
        }
    }

    #[test]
    fn only_a_recent_exact_win_in_the_final_round_counts() {
        let mut log = example()
            .replace("NmlAtk5P", "CmnActMatchWin")
            .replace(",CmnActMatchWin,0", ",CmnActMatchWinPose,0");
        assert!(!inspect(log.as_bytes()).unwrap().match_end);
        log = log.replace(",2,2,0,37", ",1,2,0,37");
        assert!(inspect(log.as_bytes()).unwrap().match_end);
        for frame in 3..=61 {
            let row = FIRST
                .replace("100,240", &format!("{},240", 100 + 4 * frame))
                .replace(",1,1,65535", &format!(",1,{frame},65535"));
            log.push_str(&row);
            log.push('\n');
        }
        assert!(!inspect(log.as_bytes()).unwrap().match_end);
    }

    #[test]
    fn comparison_ignores_only_timing_and_rejects_invalid_identical_logs() {
        let log = example();
        let fast = log
            .replace("100,240,2,0", "1,480,5,0.1")
            .replace("104,240,3,4", "2,480,7,0.2")
            .replace("\r\n", "\n");
        equivalent(log.as_bytes(), fast.as_bytes()).unwrap();
        for (old, new) in [
            (",37,", ",38,"),
            ("-10", "-11"),
            ("kyk,,,", "kyk,obj,,"),
            ("p1_hitby", "other"),
            ("315", "314"),
            ("CmnActStand", "CmnActJump"),
        ] {
            assert!(equivalent(log.as_bytes(), fast.replace(old, new).as_bytes()).is_err());
        }
        let short = format!("{HEADER}\n{FIRST}\n");
        assert!(equivalent(log.as_bytes(), short.as_bytes()).is_err());
        let invalid = log.replace("65535", "-1");
        assert!(equivalent(invalid.as_bytes(), invalid.as_bytes()).is_err());
    }
}
