use super::*;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Moment {
    pub index: u32,
    pub round: u32,
    pub first: u32,
    pub last: u32,
    pub loss: u32,
}

// Group nearby drops for review without treating them as one combo.
pub(super) fn moments(drops: &[log::health::DropEvent]) -> Vec<Moment> {
    let mut groups = Vec::<Moment>::new();
    for d in drops {
        if let Some(m) = groups.last_mut()
            && m.round == d.round
            && d.frame >= m.last
            && d.frame - m.first < 90
        {
            m.last = d.frame;
            m.loss += u32::from(d.amount);
        } else {
            groups.push(Moment {
                index: d.index,
                round: d.round,
                first: d.frame,
                last: d.frame,
                loss: u32::from(d.amount),
            });
        }
    }
    groups.sort_by_key(|m| std::cmp::Reverse(m.loss));
    groups
}

pub(super) fn ranked(rows: &[crate::matching::UsageRow]) -> Vec<&crate::matching::UsageRow> {
    let attack = |command: &str| command.contains(['P', 'K', 'S', 'H', 'D']);
    let mut ranked = rows
        .iter()
        .filter(|row| {
            row.buttons.as_deref().is_some_and(attack)
                || row.candidates.iter().any(|c| attack(&c.command))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|r| (std::cmp::Reverse(r.count), r.frames.first().copied()));
    ranked
}

pub(super) fn top_attempt(row: &crate::matching::UsageRow) -> String {
    if let Some(keys) = &row.buttons {
        return keys.clone();
    }
    let mut cmds = Vec::new();
    for choice in row.candidates.iter().take(6) {
        let command = choice
            .command
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || ".[]() +~>/".contains(*c))
            .take(28)
            .collect::<String>();
        let command = if let Some((first, next)) = command.split_once('/')
            && next.len() == 1
            && first.ends_with(['P', 'K', 'S', 'H', 'D'])
            && "PKSHD".contains(next)
        {
            format!("{first} or {}{next}", &first[..first.len() - 1])
        } else {
            command
        };
        if !cmds.contains(&command) && !command.is_empty() {
            cmds.push(command);
        }
    }
    if cmds.is_empty() {
        "Unclear input".into()
    } else {
        cmds.join(" or ")
    }
}

impl App {
    pub(super) fn copy_feedback(&mut self, hwnd: HWND, notes: bool) -> Outcome<()> {
        clipboard::write(hwnd, &brief::prompt(self, notes)?)?;
        self.status = "Coach summary copied.".into();
        Ok(())
    }
}

fn basis(log: &log::Log, count: &log::review::Conflicts) -> String {
    let status = if log.missing != 0
        || log
            .coverage
            .as_ref()
            .is_none_or(|pair| pair.iter().any(|c| c.missing != 0 || c.different != 0))
    {
        "Coverage gaps or unknown"
    } else {
        "Paired log"
    };
    if count.intro > 0 || count.uncertain > 0 {
        format!(
            "{status}    Conflicts    {} intro    {} uncertain",
            count.intro, count.uncertain
        )
    } else {
        status.into()
    }
}

fn players(slot: &Slot) -> [&'static str; 2] {
    match slot.local_side() {
        Some(0) => ["You", "Them"],
        Some(1) => ["Them", "You"],
        _ => ["P1", "P2"],
    }
}

fn summary(c: &mut Canvas, log: &log::Log, slot: &Slot, cache: &landmarks::Cache) {
    let side = slot.review.side;
    let labels = players(slot);
    use log::review;
    let kos = &cache.kos;
    let bursts = review::bursts(log);
    let result = if let Some(score) = cache.score {
        let outcome = if score[side] > score[1 - side] {
            "Win"
        } else {
            "Loss"
        };
        format!("Observed    {outcome}  {}-{}", score[side], score[1 - side])
    } else {
        super::review::score_label(cache, log, side)
    };
    let count = |seat| {
        if !review::has_names(log, seat) {
            return "?".to_owned();
        }
        bursts
            .iter()
            .filter(|&&i| review::burst_at(log, i, seat))
            .count()
            .to_string()
    };
    let uses = format!(
        "Burst starts    {} {}    {} {}",
        labels[side],
        count(side),
        labels[1 - side],
        count(1 - side)
    );
    c.fill([30, 159, 212, 61], PANEL);
    c.label(44, 164, 188, &result, -16, TEXT);
    c.label(44, 189, 190, &uses, 14, DIM);
    if kos.is_empty() {
        c.label(
            260,
            177,
            c.w - 300,
            "No confirmed KOs. Check meter in Review.",
            15,
            DIM,
        );
        return;
    }
    let width = (c.w - 272) / kos.len().min(3) as i32;
    for (n, &i) in kos.iter().take(3).enumerate() {
        let sample = &log.samples[i];
        let (Some(hp), Some(state)) = (sample.hp, &sample.observed) else {
            continue;
        };
        let (outcome, color) = if hp[side] > 0 {
            ("Win", LIME)
        } else {
            ("Loss", LILAC)
        };
        let title = format!(
            "R{}    {outcome}    KO f{}",
            review::round(log, i),
            sample.frame
        );
        let meter = units::meter(state.tension_raw[side], state.burst_raw[side]);
        let x = 252 + n as i32 * width;
        let b = [x, 159, width - 10, 61];
        c.fill(b, if inside(b, c.hover) { HOVER } else { PANEL });
        c.label(x + 13, 164, width - 45, &title, -16, color);
        c.label(x + 13, 189, width - 30, &meter, 14, TEXT);
        c.center([x + width - 39, 165, 24, 24], "›", -18, color);
        c.hits.push((b, Action::LogJump(i as u32)));
    }
}

pub(super) fn nearby(log: &log::Log, moves: &log::usage::Meter, m: Moment) -> Option<String> {
    let (index, label) = moves
        .rows
        .iter()
        .filter_map(|row| {
            let at = row
                .indices
                .partition_point(|&i| i <= m.index)
                .checked_sub(1)?;
            Some((row.indices[at] as usize, &row.label))
        })
        .max()?;
    let frame = log.samples[index].frame;
    if log::review::round(log, index) != m.round || m.first.checked_sub(frame)? > 30 {
        return None;
    }
    let short = label.split("  ").next()?;
    Some(format!("{short} f{frame}"))
}

pub(super) fn lead_in(log: &log::Log, m: Moment) -> Option<u32> {
    let frame = m.first.checked_sub(30)?;
    let index = log.samples[..m.index as usize]
        .iter()
        .rposition(|s| s.frame <= frame)?;
    let sample = log.samples.get(index)?;
    (sample.frame == frame && log::review::round(log, index) == m.round).then_some(index as u32)
}

fn losses(a: &App, c: &mut Canvas, s: &Slot, log: &log::Log) {
    let side = s.review.side;
    let data = &a.meter.data;
    let h = &data.health[side];
    let groups = moments(&h.drops);
    let w = c.w - 60;
    let mut totals = format!(
        "{} attack presses    {} recognized moves",
        usage::player(a, s, side).attack_presses,
        data.moves[side].total
    );
    if h.available {
        let _ = write!(totals, "    {} HP lost", h.lost);
    }
    let labels = players(s);
    let title = if s.local_side().is_some() {
        "Your largest HP losses"
    } else {
        "Largest HP losses"
    };
    c.label(30, 225, 270, title, -17, TEXT);
    c.label(300, 227, w - 270, &totals, 14, DIM);
    if groups.is_empty() {
        let label = if h.available {
            "No HP drops observed."
        } else {
            "HP is unavailable in this log."
        };
        c.label(30, 282, w, label, -17, DIM);
        c.label(
            30,
            315,
            w,
            "Inspect the move or input examples below. Use footage to check contact and timing.",
            15,
            TEXT,
        );
    }
    for (j, &m) in groups.iter().take(3).enumerate() {
        let y = 257 + j as i32 * 49;
        let clip = a.recording_csv.is_some();
        let room = if clip { 80 } else { 0 };
        let main = [30, y, w - 96 - room, 42];
        let over = inside(main, c.hover);
        if over {
            c.fill(main, HOVER);
        }
        c.fill([30, y + 42, w, 1], LINE);
        c.label(44, y + 8, 78, &format!("−{} HP", m.loss), -17, LILAC);
        let range = if m.first == m.last {
            format!("f{}", m.first)
        } else {
            format!("f{} to {}", m.first, m.last)
        };
        c.label(
            130,
            y + 9,
            172,
            &format!("R{}    {range}", m.round),
            -15,
            TEXT,
        );
        let mut tags = Vec::new();
        for seat in [side, 1 - side] {
            let who = labels[seat];
            if let Some(label) = nearby(log, &data.moves[seat], m) {
                tags.push(format!("{who}  {label}"));
            }
        }
        if let Some(mask) = log.samples[m.index as usize].masks[side]
            && let Some(input) = log.input_frame(&s.id, m.index as usize)
            && log.facing(&s.id, side, input).is_some()
        {
            tags.push(format!(
                "Input at drop  {}",
                timeline::Notation::Numpad.observed(mask)
            ));
        }
        c.label(309, y + 9, w - 456 - room, &tags.join("      "), 15, DIM);
        if clip {
            c.quiet([c.w - 198, y, 74, 42], "Clip 8s", Action::ClipAt(m.index));
        }
        c.center([c.w - 195 - room, y, 62, 42], "View  ›", -14, LIME);
        c.hits
            .push((main, Action::Review(review::Change::Exchange(m.index))));
        if let Some(index) = lead_in(log, m) {
            c.quiet(
                [c.w - 118, y, 88, 42],
                "30f earlier",
                Action::Review(review::Change::Exchange(index)),
            );
        }
    }
}

fn frequent(a: &App, c: &mut Canvas, s: &Slot, seat: usize, x: i32, w: i32) {
    let mine = seat == s.review.side;
    let who = match s.local_side() {
        None => players(s)[seat],
        Some(i) if seat == i => "Your",
        _ => "Their",
    };
    let color = if mine { LIME } else { LILAC };
    let observed = a
        .linked_log()
        .and_then(|log| Some((log, a.meter.data.moves[seat].rows.first()?)));
    let (title, frames, current) = if let Some((_, row)) = observed {
        (
            format!(
                "{who} top move    {}    {} uses",
                row.label,
                row.indices.len()
            ),
            &row.indices,
            a.sample as u32,
        )
    } else if let Some(row) = ranked(&usage::player(a, s, seat).rows).first() {
        (
            format!(
                "{who} top input    {}    {} presses",
                top_attempt(row),
                row.count
            ),
            &row.frames,
            a.frame,
        )
    } else {
        c.label(
            x,
            432,
            w,
            &format!("{who} attack presses are unavailable."),
            15,
            DIM,
        );
        return;
    };
    if frames.is_empty() {
        return;
    }
    let jump = |i| {
        if observed.is_some() {
            Action::LogJump(i)
        } else {
            Action::Jump(i)
        }
    };
    c.fill([x, 409, w, 1], LINE);
    c.label(x + 14, 414, w - 108, &title, -16, color);
    if frames.len() > 1 {
        c.quiet(
            [x + w - 85, 416, 72, 25],
            "Next  ›",
            jump(usage::jump_frame(frames, current)),
        );
    }
    let step = ((w - 20) / 5).min(106);
    for (j, &i) in frames.iter().take(5).enumerate() {
        let f = observed.map_or(i, |(log, _)| log.samples[i as usize].frame);
        c.quiet(
            [x + 13 + j as i32 * step, 448, step - 6, 32],
            &format!("f{f}"),
            jump(i),
        );
    }
}

fn input_only(a: &App, c: &mut Canvas, s: &Slot) {
    let w = c.w - 60;
    let seconds = s.frames.div_ceil(60);
    let status = if let Some(error) = &a.input_error {
        error.clone()
    } else if a.preview {
        "Preview only. Open a replay from Library.".into()
    } else {
        format!(
            "Analyze in Strive for moves and HP. About {}:{:02} plus loading.",
            seconds / 60,
            seconds % 60
        )
    };
    c.fill([30, 174, w, 210], PANEL);
    c.label(52, 192, w - 44, "Inputs only", -20, TEXT);
    c.label(
        52,
        231,
        w - 44,
        "Button presses alone cannot confirm moves, hits or the result.",
        15,
        DIM,
    );
    c.label(52, 267, w - 44, &status, 15, TEXT);
    c.button(
        [52, 319, 226, 40],
        "Open an existing frame log",
        Action::Log,
        false,
    );
}

pub(super) fn paint(a: &App, c: &mut Canvas) {
    let w = c.w - 60;
    let Some(s) = a.slots.get(a.selected) else {
        c.label(30, 93, w, "Choose a replay for feedback", -27, TEXT);
        c.button(
            [30, 153, 172, 40],
            "Open Library",
            Action::Tab(Section::Replays),
            true,
        );
        return;
    };
    let side = s.review.side;
    let linked = a.linked_log();
    let lookup = a.reference.lookup_label();
    if let Some(label) = lookup {
        c.button([c.w - 310, 75, 142, 35], label, Action::LoadMatchup, false);
    }
    c.label(
        30,
        75,
        if lookup.is_some() { w - 373 } else { w - 231 },
        &format!("{} vs {}", s.chars[0], s.chars[1]),
        -26,
        TEXT,
    );
    c.dropdown(
        [c.w - 158, 75, 128, 35],
        "Export & files",
        Action::Menu(menu::Kind::Files),
    );
    c.label(30, 122, 75, "My side", -16, DIM);
    for (seat, character) in s.chars.iter().enumerate() {
        c.segment(
            [109 + seat as i32 * 167, 118, 158, 33],
            &format!("P{}    {character}", seat + 1),
            Action::Side(seat),
            s.local_side() == Some(seat),
        );
    }
    let source = if s.local_side().is_none() {
        let basis = if s.path.is_none() {
            "Preview"
        } else if linked.is_some() {
            "Frame log"
        } else {
            "Inputs"
        };
        format!("{basis}    Viewing P{}. Pick your side.", side + 1)
    } else {
        linked
            .map(|log| basis(log, &a.landmarks.conflicts))
            .unwrap_or_else(|| "Replay inputs only".into())
    };
    c.label(
        455,
        123,
        w - 425,
        &format!("{}    {source}", s.name.trim_end_matches(".sav")),
        -14,
        DIM,
    );
    if let Some(log) = linked {
        losses(a, c, s, log);
        summary(c, log, s, &a.landmarks);
    } else {
        input_only(a, c, s);
    }
    let width = (w - 12) / 2;
    frequent(a, c, s, side, 30, width);
    frequent(a, c, s, 1 - side, 42 + width, width);
    c.fill([30, 510, w, 1], LINE);
    c.label(30, 532, w - 605, "Coach summary", -16, TEXT);
    c.label(30, 553, w - 605, "Names and profiles excluded", 14, DIM);
    c.button(
        [c.w - 574, 531, 235, 38],
        if a.search.question.is_empty() {
            "Add a coach question"
        } else {
            &a.search.question
        },
        Action::Search(search::Mode::Question),
        false,
    );
    if !s.review.notes.is_empty() {
        c.button(
            [c.w - 326, 531, 140, 38],
            "Copy with notes",
            Action::CopyFeedback(true),
            false,
        );
    }
    c.button(
        [c.w - 176, 531, 146, 38],
        "Copy for coach",
        Action::CopyFeedback(false),
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::health::DropEvent;
    #[test]
    fn lead_in_and_nearby_states_must_belong_to_the_loss_round() {
        let csv = b"qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,1,12,100,100,NmlAtk2C,Stand
2,60,2,42,99,100,Stand,Stand";
        let mut log = log::parse(csv, true).unwrap();
        let m = Moment {
            index: 1,
            round: 2,
            first: 42,
            last: 42,
            loss: 1,
        };
        let moves = &log::usage::analyze(&log).moves[0];
        assert_eq!(lead_in(&log, m), None);
        assert_eq!(nearby(&log, moves, m), None);
        log.samples[0].round = 2;
        assert_eq!(lead_in(&log, m), Some(0));
        assert_eq!(nearby(&log, moves, m).as_deref(), Some("2S f12"));
        log.samples[0].frame = 11;
        assert_eq!(lead_in(&log, m), None);
        assert_eq!(nearby(&log, moves, m), None);
    }
    #[test]
    fn feedback_excludes_directions_and_neutral() {
        let usage = crate::matching::usage(
            &vec![(0, 100, 5), (100, 103, 6), (103, 105, 0x25), (105, 108, 5)],
            None,
            |_| None,
        );
        let mut rows = usage.rows;
        for key in ["5", "6", "236"] {
            rows.push(crate::matching::UsageRow {
                buttons: Some(key.into()),
                candidates: vec![],
                count: 50,
                percent: 0.,
                frames: vec![0],
            });
        }
        let ranked = ranked(&rows);
        assert_eq!(ranked.len(), 1);
        assert_eq!(top_attempt(ranked[0]), "K");
    }
    #[test]
    fn prompt_orders_by_frequency_and_preserves_alternatives() {
        use crate::matching::{Choice, UsageRow};
        let rows = [
            UsageRow {
                candidates: vec![Choice {
                    command: "214S/H".into(),
                    name: "Special".into(),
                }],
                buttons: None,
                count: 1,
                percent: 25.,
                frames: vec![10],
            },
            UsageRow {
                candidates: vec![],
                buttons: Some("P".into()),
                count: 3,
                percent: 75.,
                frames: vec![6, 12, 16],
            },
        ];
        let sorted = ranked(&rows);
        assert_eq!(top_attempt(sorted[0]), "P");
        assert_eq!(top_attempt(sorted[1]), "214S or 214H");
    }
    #[test]
    fn review_windows_are_bounded_and_do_not_mix_rounds() {
        let drops = [(1, 10, 5), (1, 99, 15), (1, 100, 11), (2, 102, 12)]
            .into_iter()
            .enumerate()
            .map(|(i, (round, frame, amount))| DropEvent {
                index: i as u32,
                round,
                raw_round: round,
                frame,
                amount,
            })
            .collect::<Vec<_>>();
        let grouped = moments(&drops);
        assert_eq!(
            grouped
                .iter()
                .map(|m| (m.index, m.loss))
                .collect::<Vec<_>>(),
            [(0, 20), (3, 12), (2, 11)]
        );
    }
}
