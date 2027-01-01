mod analysis;
#[cfg(test)]
mod tests;
use super::*;
pub(super) use analysis::Match;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Scope {
    #[default]
    Library,
    Matchup,
    Checked,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Topic {
    #[default]
    Conversions,
    Replies,
    Defense,
    Spacing,
    Resources,
    Rematches,
}

use Topic::*;

impl Topic {
    fn details(self) -> (&'static str, &'static str, [&'static str; 3]) {
        match self {
            Conversions => (
                "Conversions",
                "A follow-up needs a new move start and more damage within 60 frames of continuous hit reaction.",
                ["Your opening move", "Follow-ups", "Rate"],
            ),
            Replies => (
                "Habits",
                "They were guarding during your move and hit you as it ended. Check the footage before calling it a punish.",
                ["Your move during guard", "First hit HP", "Average"],
            ),
            Defense => (
                "Defense",
                "Their move was on screen when your HP fell and a hit reaction began. Damage counts only the first hit.",
                ["Their opening move", "First hit HP", "Average"],
            ),
            Spacing => (
                "Spacing",
                "Horizontal gap at your opening hit as a percentage of starting distance. Bars show frequency.",
                ["Gap at contact", "Follow-ups", "Rate"],
            ),
            Resources => (
                "Resources",
                "Your gauges just before confirmed round losses. A full gauge does not prove you could spend it.",
                ["Resources left", "Round losses", "Share"],
            ),
            Rematches => (
                "Rematches",
                "First and later results against the same anonymous profile in this selection. Unknown scores show as ?.",
                ["Opponent group", "First game", "Later games"],
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Scope(Scope),
    Topic(Topic),
    Open([u8; 32], usize, u32),
    Next(usize),
    Copy,
}

#[derive(Default)]
pub(super) struct Panel {
    scope: Scope,
    topic: Topic,
    offset: usize,
    examples: HashMap<String, usize>,
}

impl Panel {
    pub fn scroll(&mut self, delta: i32) {
        self.offset = self.offset.saturating_add_signed(delta as isize);
    }
}

#[derive(Default)]
struct Row {
    examples: Vec<(usize, usize, u32)>,
    damage: usize,
    follows: usize,
    eligible: usize,
    results: Vec<usize>,
}

fn record(results: &[usize]) -> String {
    let counts = results.iter().fold([0; 4], |mut n, &r| {
        n[r] += 1;
        n
    });
    let [unknown, w, l, d] = counts;
    let mut line = format!("{w}W   {l}L");
    if d > 0 {
        line.push_str(&format!("   {d}D"))
    }
    if unknown > 0 {
        line.push_str(&format!("   {unknown}?"))
    }
    line
}

fn percent(n: usize, total: usize) -> String {
    if total == 0 {
        "n.a.".into()
    } else {
        format!("{:.0}%", 100. * n as f64 / total as f64)
    }
}

impl Row {
    fn metrics(&self, topic: Topic, total: usize) -> [String; 2] {
        let n = self.examples.len();
        match topic {
            Conversions | Spacing => [
                format!("{} of {}", self.follows, self.eligible),
                percent(self.follows, self.eligible),
            ],
            Replies | Defense => [
                self.damage.to_string(),
                format!("{:.1}", self.damage as f64 / n as f64),
            ],
            Resources => [format!("{n} of {total}"), percent(n, total)],
            Rematches => [
                ["?", "Win", "Loss", "Draw"][self.results[0]].into(),
                record(&self.results[1..]),
            ],
        }
    }
}

#[derive(Default)]
struct Report {
    rows: Vec<(String, Row)>,
    results: Vec<usize>,
    unknown_side: usize,
    opened: usize,
    faced: usize,
    losses: usize,
}

fn pair(s: &Slot) -> [&str; 2] {
    let me = s.review.side;
    [&s.chars[me], &s.chars[1 - me]]
}

impl Report {
    fn build(a: &App) -> Self {
        let p = &a.patterns;
        let mut report = Self::default();
        let mut rows = BTreeMap::<String, Row>::new();
        let mut rivals = HashMap::<u64, usize>::new();
        let mut seen = HashSet::new();
        let mut slots: Vec<_> = a.slots.iter().enumerate().collect();
        slots.sort_by_key(|(_, s)| s.date);
        for (i, s) in slots {
            let Some(f) = a.facts.get(&s.id) else {
                continue;
            };
            if p.scope == Scope::Checked && !a.batch.checked(s) {
                continue;
            }
            if p.scope == Scope::Matchup
                && a.slots
                    .get(a.selected)
                    .is_none_or(|selected| !filters::same_matchup(&s.chars, &selected.chars))
            {
                continue;
            }
            if s.detected_side.is_none() && !s.review.manual_side {
                report.unknown_side += 1;
                continue;
            }
            let [mine, theirs] = pair(s);
            if p.scope == Scope::Matchup
                && a.slots.get(a.selected).map(pair) != Some([mine, theirs])
            {
                continue;
            }
            if !seen.insert(&s.id) {
                continue;
            }
            let side = s.review.side;
            let result = filters::result(s, Some(f)).0;
            report.results.push(result);
            let data = &f.patterns;
            report.opened += data.hits[side].len();
            report.faced += data.hits[1 - side].len();
            if p.topic == Rematches {
                if let Some(key) = s.rival.filter(|_| s.detected_side == Some(side)) {
                    let number = rivals.len() + 1;
                    let group = rivals.entry(key).or_insert(number);
                    let row = rows.entry(format!("Rival {group:02}")).or_default();
                    let (index, frame) = data
                        .hits
                        .iter()
                        .flatten()
                        .min_by_key(|h| h.index)
                        .map_or((0, data.first), |h| (h.index, h.frame));
                    row.examples.push((i, index, frame));
                    row.results.push(result);
                }
                continue;
            }
            if p.topic == Resources {
                for loss in &data.losses[side] {
                    let t = match loss.tension {
                        0..=4999 => "Under 50% Tension",
                        5000..=10000 => "50%+ Tension",
                        _ => continue,
                    };
                    let b = match loss.burst {
                        0..=14999 => "below full Burst",
                        15000 => "full Burst",
                        _ => continue,
                    };
                    rows.entry(format!("{t}, {b}"))
                        .or_default()
                        .examples
                        .push((i, loss.index, loss.frame));
                    report.losses += 1;
                }
                continue;
            }
            let attacker = if matches!(p.topic, Defense | Replies) {
                1 - side
            } else {
                side
            };
            for h in &data.hits[attacker] {
                let (key, j, frame) = match p.topic {
                    Replies => {
                        let Some((j, frame, label)) = &h.reply else {
                            continue;
                        };
                        (format!("{mine}   {label}"), *j, *frame)
                    }
                    Spacing => {
                        let Some(range) = h.range else { continue };
                        (analysis::RANGES[range].to_owned(), h.index, h.frame)
                    }
                    Defense => (format!("{theirs}   {}", h.label), h.index, h.frame),
                    Conversions => (format!("{mine}   {}", h.label), h.index, h.frame),
                    _ => unreachable!(),
                };
                let row = rows.entry(key).or_default();
                row.examples.push((i, j, frame));
                row.damage += usize::from(h.damage);
                row.eligible += usize::from(h.follow.is_some());
                row.follows += usize::from(h.follow == Some(true));
            }
        }
        report.rows = rows
            .into_iter()
            .filter(|(_, r)| p.topic != Rematches || r.examples.len() > 1)
            .collect();
        if p.topic == Spacing {
            report
                .rows
                .sort_by_key(|(name, _)| analysis::RANGES.iter().position(|v| v == name));
        } else {
            report
                .rows
                .sort_by_key(|(_, r)| std::cmp::Reverse(r.examples.len()));
        }
        report
    }

    fn header(&self) -> String {
        format!(
            "{} matches     {}     {} openings for you     {} against",
            self.results.len(),
            record(&self.results),
            self.opened,
            self.faced
        )
    }

    fn summary(&self, topic: Topic) -> String {
        let (title, details, [key, left, right]) = topic.details();
        let mut out = format!(
            "Roundcheck   {title}\n{}\n{details}\nVerified logs with chosen or detected sides. Counts are observations. ? means unknown. Follow-up rates exclude finishing hits and incomplete windows.\n\n{key}\tCount\t{left}\t{right}\n",
            self.header()
        );
        for (name, row) in &self.rows {
            let [a, b] = row.metrics(topic, self.losses);
            out.push_str(&format!("{name}\t{}\t{a}\t{b}\n", row.examples.len()));
        }
        out
    }
}

impl App {
    pub(super) fn change_pattern(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        match change {
            Change::Open(id, index, frame) => {
                let slot = self
                    .slots
                    .iter()
                    .position(|s| {
                        self.facts
                            .get(&s.id)
                            .is_some_and(|f| f.patterns.capture == Some(id))
                    })
                    .ok_or("Replay no longer available.")?;
                self.keep_draft();
                self.select(slot);
                if self.linked_log().is_some_and(|l| l.capture != Some(id)) {
                    let key = &self.slots[slot].id;
                    if let Some((path, log)) = self
                        .observations
                        .get(key)
                        .into_iter()
                        .flatten()
                        .find_map(|p| {
                            let log = observations::read_log(p).ok()?;
                            (log.capture == Some(id)).then(|| (p.clone(), log))
                        })
                    {
                        self.set_log(path, log);
                    }
                }
                let log = self
                    .linked_log()
                    .filter(|l| l.capture == Some(id))
                    .ok_or("Could not verify the original frame log. Refresh and retry.")?;
                if log.samples.get(index).is_none_or(|s| s.frame != frame) {
                    return Err("The frame log changed. Pick the example again.".into());
                }
                if self.recording_csv.is_some() && self.log_path != self.recording_csv {
                    self.jump_log(index as u32)?;
                    self.positioned = true;
                    self.sync_cursor();
                    self.status =
                        "Video is from a different capture. Showing the original frame log.".into();
                    return Ok(());
                }
                return self.click(hwnd, Action::LogJump(index as u32));
            }
            Change::Copy => {
                let report = Report::build(self);
                clipboard::write(hwnd, &report.summary(self.patterns.topic))?;
                self.status = "Copied pattern counts without profiles or notes.".into();
                return Ok(());
            }
            Change::Next(i) => {
                let report = Report::build(self);
                if let Some((key, row)) = report.rows.get(i) {
                    let n = self.patterns.examples.entry(key.clone()).or_default();
                    *n = (*n + 1) % row.examples.len();
                }
                return Ok(());
            }
            Change::Scope(s) => self.patterns.scope = s,
            Change::Topic(t) => self.patterns.topic = t,
        }
        self.patterns.examples.clear();
        self.patterns.offset = 0;
        Ok(())
    }
}

pub(super) fn paint(a: &mut App, c: &mut Canvas) {
    let r = Report::build(a);
    let p = &mut a.patterns;
    let action = Action::Pattern;
    let w = c.w - 48;
    c.label(24, 78, 152, "Patterns", -24, TEXT);
    let matchup = a.slots.get(a.selected).map_or("Matchup".to_string(), |s| {
        let [x, y] = pair(s);
        format!("{x} vs {y}")
    });
    let mut x = 176;
    for (scope, label, width) in [
        (Scope::Library, "Library", 92),
        (Scope::Matchup, matchup.as_str(), 193),
        (Scope::Checked, "Checked", 100),
    ] {
        c.segment(
            [x, 78, width, 33],
            label,
            action(Change::Scope(scope)),
            scope == p.scope,
        );
        x += width + 5;
    }
    if !r.rows.is_empty() {
        c.button(
            [c.w - 176, 77, 152, 35],
            "Copy summary",
            action(Change::Copy),
            true,
        );
    }
    c.panel([24, 124, w, 48], PANEL, LINE);
    c.label(40, 135, w - 230, &r.header(), -16, TEXT);
    let note = if r.unknown_side == 0 {
        "Verified logs".into()
    } else {
        format!("{} need a side", r.unknown_side)
    };
    c.center([c.w - 205, 124, 170, 48], &note, -14, LIME);
    let width = (w + 6) / 6;
    for (i, topic) in [Conversions, Replies, Defense, Spacing, Resources, Rematches]
        .into_iter()
        .enumerate()
    {
        c.segment(
            [24 + i as i32 * width, 186, width - 6, 34],
            topic.details().0,
            action(Change::Topic(topic)),
            topic == p.topic,
        );
    }
    let (_, help, [name, left, right]) = p.topic.details();
    c.label(25, 228, w, help, 15, DIM);
    if r.rows.is_empty() {
        let msg = if r.results.is_empty() {
            match p.scope {
                Scope::Checked => {
                    "Check replays with Space in Replays. Each needs a verified log and a known side."
                }
                _ => {
                    "Analyze a replay and confirm your side in Replays to start tracking patterns."
                }
            }
        } else if p.topic == Rematches {
            "No repeat opponent profiles found in this selection."
        } else {
            "No qualifying exchanges in these logs."
        };
        c.center([24, 300, w, 50], msg, -16, TEXT);
        return;
    }
    let cols = [
        40,
        24 + w * 34 / 100,
        24 + w * 47 / 100,
        24 + w * 61 / 100,
        c.w - 238,
        c.w - 90,
    ];
    for (i, text) in [name, "Count", left, right, "Example"]
        .into_iter()
        .enumerate()
    {
        c.label(cols[i], 262, cols[i + 1] - cols[i] - 4, text, -13, DIM);
    }
    let visible = ((c.h - 381) / 42).max(1) as usize;
    p.offset = p.offset.min(r.rows.len().saturating_sub(visible));
    let peak = r.rows.iter().map(|(_, x)| x.examples.len()).max().unwrap();
    for (i, (key, row)) in r.rows.iter().enumerate().skip(p.offset).take(visible) {
        let y = 290 + 42 * (i - p.offset) as i32;
        let n = row.examples.len();
        let at = p.examples.get(key).copied().unwrap_or_default() % n;
        let (slot, j, frame) = row.examples[at];
        let s = &a.slots[slot];
        let b = [24, y, w - 65, 39];
        c.fill(b, if inside(b, c.hover) { ACTIVE } else { PANEL });
        let [v1, v2] = row.metrics(p.topic, r.losses);
        let id = s.name.trim_end_matches(".sav");
        let example = if p.topic == Rematches {
            format!("{id}  vs {}", pair(s)[1])
        } else {
            format!("{id}    f{frame}")
        };
        for (k, v) in [key, &n.to_string(), &v1, &v2, &example]
            .into_iter()
            .enumerate()
        {
            c.label(
                cols[k],
                y + 7,
                cols[k + 1] - cols[k] - 6,
                v,
                -14,
                if k == 4 { LIME } else { TEXT },
            );
        }
        let bar = cols[2] - cols[1] - 16;
        c.fill([cols[1], y + 31, bar, 3], LINE);
        c.fill(
            [
                cols[1],
                y + 31,
                ((bar as usize * n) / peak).max(1) as i32,
                3,
            ],
            LILAC,
        );
        if let Some(hash) = a.facts[&s.id].patterns.capture {
            c.hits.push((b, action(Change::Open(hash, j, frame))));
        }
        if n > 1 {
            c.button(
                [c.w - 84, y + 2, 60, 35],
                "Next",
                action(Change::Next(i)),
                false,
            );
        }
    }
    let hint = if matches!(p.topic, Conversions | Spacing) {
        "Rates skip KOs on the opening hit and incomplete windows."
    } else {
        "Only detected or chosen sides count. Unknown results show as ?."
    };
    c.label(24, c.h - 87, w, hint, 14, DIM);
    c.label(24,c.h-65,w,&format!("Rows {} to {} of {}     Scroll for more. Click a row to open Frame log. Next cycles examples.",p.offset+1,(p.offset+visible).min(r.rows.len()),r.rows.len()),14,DIM);
}
