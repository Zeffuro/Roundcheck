use super::*;
use crate::moves::Move;
use log::guard::{Exit, History};
use serde::Serialize;

pub(super) fn find(history: &History, i: usize) -> Option<&Exit> {
    let n = history.exits.binary_search_by_key(&i, |e| e.last).ok()?;
    history.exits.get(n)
}

pub(super) fn target(log: &log::Log, exit: &Exit, seat: usize) -> Option<MoveRef> {
    let i = exit.last;
    let s = log.samples.get(i)?;
    log::moves::label(log.characters.map(|ids| ids[seat]), &s.action[seat])?;
    log::usage::consistent_action(&log.samples, seat, i).then_some(MoveRef {
        capture: log.capture?,
        seat,
        index: i as u32,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Reading {
    pub command: String,
    pub on_block: Option<String>,
    pub listed_attacker_advantage: Option<i32>,
    pub stale: Option<bool>,
    pub movement_frames: Option<[u32; 2]>,
}

fn single(value: &str) -> Option<i32> {
    let value = value.trim().replace('−', "-");
    let digits = value.strip_prefix(['+', '-']).unwrap_or(&value);
    if digits.len() > 3 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn movement(log: &log::Log, exit: &Exit) -> Option<[u32; 2]> {
    let [Some(a), Some(b)] = exit.next else {
        return None;
    };
    if exit
        .loss
        .is_some_and(|(i, _)| log.samples[i].frame <= log.samples[a.max(b)].frame)
    {
        return None;
    }
    for (p, i) in [a, b].into_iter().enumerate() {
        let s = &log.samples[i];
        if !log::guard::movement(&s.action[p])
            || s.observed.as_ref()?.y[p] != 0
            || !log::usage::consistent_action(&log.samples, p, i)
        {
            return None;
        }
    }
    Some([log.samples[a].frame, log.samples[b].frame])
}

pub(super) fn read(
    log: &log::Log,
    exit: &Exit,
    seat: usize,
    slot: &Slot,
    books: &reference::Reference,
) -> Option<Reading> {
    move_ref::seat_name(log, &slot.chars, seat)?;
    target(log, exit, seat)?;
    let book = books.book(seat);
    let rows = book.map(|b| b.rows.as_slice());
    let (command, on_block) = landmarks::block_command(log, seat, exit.last, rows)?;
    Some(Reading {
        command,
        listed_attacker_advantage: on_block.as_deref().and_then(single),
        on_block,
        stale: book.map(|b| b.expired),
        movement_frames: movement(log, exit),
    })
}

impl Reading {
    pub(super) fn title(&self, attacker: usize) -> String {
        let player = attacker + 1;
        let command = &self.command;
        let value = match self.listed_attacker_advantage {
            Some(0) => "Even".into(),
            Some(n) => format!(
                "P{} +{}f",
                if n > 0 { player } else { 2 - attacker },
                n.abs()
            ),
            None => self.on_block.clone().unwrap_or_else(|| "Unknown".into()),
        };
        let stale = if self.stale == Some(true) {
            " (stale)"
        } else {
            ""
        };
        format!("P{player} {command}    If blocked  {value}{stale}")
    }

    fn comparison(&self) -> String {
        match self.movement_frames {
            None => "No reliable movement comparison".into(),
            Some([a, b]) if a == b => format!("Both changed state on f{a}"),
            Some([a, b]) => format!(
                "P1 f{a}    P2 f{b}    P{} first by {}f",
                if a < b { 1 } else { 2 },
                a.abs_diff(b)
            ),
        }
    }
}

fn grounded(log: &log::Log, exit: &Exit, def: usize) -> bool {
    let last = &log.samples[exit.last];
    log.samples[..=exit.last]
        .iter()
        .rev()
        .take_while(|s| s.round == last.round && s.frame == last.frame)
        .all(|s| {
            matches!(
                s.action[def].as_str(),
                "CmnActHighGuardLoop" | "CmnActMidGuardLoop" | "CmnActCrouchGuardLoop"
            ) && s.observed.as_ref().is_some_and(|o| o.y[def] == 0)
        })
}

fn candidates(rows: &[Move], disadvantage: i32) -> Vec<(i32, &str)> {
    let mut replies = Vec::new();
    for input in [
        "5P", "2P", "5K", "2K", "c.S", "f.S", "2S", "6P", "5H", "2H", "2D",
    ] {
        if let Some(row) = brief::unique(rows, input)
            && row.startup.bytes().all(|b| b.is_ascii_digit())
            && let Some(n) = single(&row.startup)
            && (1..=disadvantage).contains(&n)
        {
            replies.push((n, input));
        }
    }
    replies.sort_by_key(|r| r.0);
    replies
}

pub(super) fn normal_lead([a, b]: [u32; 2]) -> String {
    if a == b {
        "Even".into()
    } else {
        format!("P{} +{}f", if a < b { 1 } else { 2 }, a.abs_diff(b))
    }
}

pub(super) fn detail(a: &App, log: &log::Log, pin: MoveRef, c: &mut Canvas, x: i32) -> bool {
    let atk = pin.seat;
    let def = 1 - atk;
    let Some(exit) = find(&a.meter.guards[def], pin.index as usize) else {
        return false;
    };
    let slot = &a.slots[a.selected];
    let Some(row) = read(log, exit, atk, slot, &a.reference) else {
        return false;
    };
    let book = a.reference.book(atk);
    let patch = if slot.version > 0 {
        format!("Replay v{}", slot.version)
    } else {
        "Unknown patch".into()
    };
    c.label(
        x,
        191,
        320,
        &format!(
            "{}    On block {}",
            row.command,
            row.on_block.as_deref().unwrap_or("unknown")
        ),
        -18,
        TEXT,
    );
    c.label(
        x,
        217,
        320,
        &format!("{patch}    {}", move_ref::freshness(book)),
        14,
        DIM,
    );
    let side = match row.listed_attacker_advantage {
        Some(0) => "Even on block".into(),
        Some(n) => format!(
            "Listed    P1 {:+}f     P2 {:+}f",
            if atk == 0 { n } else { -n },
            if atk == 1 { n } else { -n }
        ),
        None if row.on_block.is_some() => "Depends on the variant or situation".into(),
        _ => "No single matching block value".into(),
    };
    c.label(x, 242, 320, &side, -16, INFO);
    c.label(
        x,
        265,
        320,
        "Patch, contact and cancels can change this.",
        14,
        DIM,
    );
    c.fill([x, 292, 320, 1], LINE);
    if let Some([one, two]) = exit.normal_frames {
        c.label(
            x,
            298,
            320,
            &format!("Normal attacks    {}", normal_lead([one, two])),
            -15,
            TEXT,
        );
        c.label(
            x,
            320,
            320,
            &format!("P1 enabled f{one}    P2 enabled f{two}"),
            15,
            INFO,
        );
        c.label(
            x,
            343,
            320,
            "Other actions and cancels can differ.",
            14,
            DIM,
        );
    } else {
        c.label(
            x,
            298,
            320,
            "Recorded return to movement or idle",
            -15,
            TEXT,
        );
        c.label(x, 320, 320, &row.comparison(), 15, INFO);
        c.label(x, 343, 320, "Normal attack timing unavailable.", 14, DIM);
    }
    c.fill([x, 368, 320, 1], LINE);
    let reply_book = a.reference.book(def);
    let margin = exit
        .normal_frames
        .map(|f| f[def] as i32 - f[atk] as i32)
        .or(row.listed_attacker_advantage);
    if (book.is_none() || reply_book.is_none())
        && let Some(label) = a.reference.lookup_label()
    {
        if label == "Loading…" {
            c.label(x, 390, 320, label, 15, DIM);
        } else {
            c.button(
                [x, 388, 190, 34],
                "Load matchup data",
                Action::Review(Change::LoadReference),
                false,
            );
        }
    } else if !grounded(log, exit, def) {
        c.label(
            x,
            381,
            320,
            "Grounded guard could not be verified.",
            15,
            DIM,
        );
        c.label(
            x,
            405,
            320,
            "Check the landing before testing a reply.",
            14,
            DIM,
        );
    } else if let Some(n) = margin.filter(|&n| n < 0)
        && let Some(replies) = reply_book
        && !replies.expired
        && row.stale == Some(false)
        && move_ref::seat_name(log, &slot.chars, def).is_some()
    {
        let options = candidates(&replies.rows, -n);
        c.label(
            x,
            375,
            320,
            &format!("Test P{} normals with startup ≤ {}f", def + 1, -n),
            -15,
            TEXT,
        );
        let text = options
            .iter()
            .take(3)
            .map(|(f, k)| format!("{k}  {f}f"))
            .collect::<Vec<_>>()
            .join("     ");
        c.label(
            x,
            399,
            320,
            if text.is_empty() {
                "No matching startup in the list"
            } else {
                &text
            },
            -15,
            INFO,
        );
        c.label(
            x,
            425,
            320,
            "Check range and cancels in training mode.",
            14,
            DIM,
        );
        c.label(
            x,
            446,
            320,
            "Startup alone cannot confirm a punish.",
            14,
            DIM,
        );
    } else {
        c.label(x, 381, 320, "No timing-based reply to suggest.", 15, DIM);
        c.label(x, 405, 320, "Check current move data and spacing.", 14, DIM);
    }
    true
}

pub(in crate::ui) fn report(app: &brief::Match, log: &log::Log) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for def in 0..2 {
        let seat = 1 - def;
        for exit in &app.meter.guards[def].exits {
            let row = read(log, exit, seat, app.slot, app.reference);
            if row.is_some() || exit.normal_frames.is_some() {
                let s = &log.samples[exit.last];
                out.push(serde_json::json!({"round":s.round,"lastGuardFrame":s.frame,
                    "sampleIndex":exit.last,"guardingPlayer":def+1,"opponent":seat+1,"normalAttackFrames":exit.normal_frames,"reference":row}));
            }
        }
    }
    out.sort_by_key(|r| r["sampleIndex"].as_u64());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signs_follow_the_attacker_and_ranges_stay_conditional() {
        let mut row = Reading {
            command: "6P".into(),
            on_block: Some("-14".into()),
            listed_attacker_advantage: single("−14"),
            stale: Some(false),
            movement_frames: None,
        };
        assert!(row.title(1).contains("P1 +14f"));
        assert!(row.title(0).contains("P2 +14f"));
        row.listed_attacker_advantage = single("+3");
        assert!(row.title(0).contains("P1 +3f"));
        assert_eq!(single("0"), Some(0));
        for v in [
            "-5 [-3]",
            "+2~+4",
            "-4 or -8",
            "-",
            "++1",
            "-2.0",
            "2147483648",
            "",
        ] {
            assert_eq!(single(v), None);
        }
    }

    #[test]
    fn reply_search_uses_only_unique_ground_normals_with_simple_startup() {
        let row = |name: &str, startup: &str| Move {
            input: name.into(),
            name: String::new(),
            on_block: String::new(),
            startup: startup.into(),
            active: String::new(),
            recovery: String::new(),
            damage: String::new(),
        };
        let rows = [
            row("5P", "5"),
            row("2P", "4"),
            row("2K", "5"),
            row("2K", "3"),
            row("5K", "4~6"),
            row("2H", "6"),
            row("j.P", "3"),
            row("623S", "4"),
            row("2S", "0"),
        ];
        assert_eq!(candidates(&rows, 5), [(4, "2P"), (5, "5P")]);
        assert!(candidates(&rows, 3).is_empty());
    }

    #[test]
    fn walking_times_are_independent_of_advantage_and_stop_at_damage() {
        let csv="round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs
1,5,5,5,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActMidGuardLoop,NmlAtk6A
1,6,6,6,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActBWalk,NmlAtk6A
1,7,7,7,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActBWalk,CmnActFWalk";
        let mut log = log::parse(csv.as_bytes(), true).unwrap();
        let mut exit = Exit {
            last: 0,
            next: [Some(1), Some(2)],
            through: 2,
            normal_frames: None,
            loss: None,
        };
        assert_eq!(movement(&log, &exit), Some([6, 7]));
        assert!(grounded(&log, &exit, 0));
        log.samples[0].observed.as_mut().unwrap().y[0] = 1;
        assert!(!grounded(&log, &exit, 0));
        log.samples[0].observed.as_mut().unwrap().y[0] = 0;
        log.samples[0].action[0] = "CmnActAirGuardLoop".into();
        assert!(!grounded(&log, &exit, 0));
        exit.loss = Some((2, [7, 0]));
        assert!(movement(&log, &exit).is_none());
        exit.loss = None;
        log.samples[2].observed.as_mut().unwrap().y[1] = 7;
        assert!(movement(&log, &exit).is_none());
        log.samples[2].observed.as_mut().unwrap().y[1] = 0;
        log.samples[1].action[0] = "CmnActJumpPre".into();
        assert!(movement(&log, &exit).is_none());
    }
}
