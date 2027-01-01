mod analysis;
mod evidence;
mod layout;
mod query;
mod report;
mod session;
#[cfg(test)]
mod tests;
mod tracking;

use super::*;
pub(super) use analysis::Match;
pub(super) use layout::paint;
pub(super) use query::{Field, Scope};
use query::{Period, Query};
use report::{Report, Row};
use std::collections::{HashMap, HashSet};
pub(super) use tracking::{Target, Tracking};

#[derive(Default, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Topic {
    #[default]
    Conversions,
    Replies,
    Defense,
    Spacing,
    Resources,
    Rematches,
    Moves,
    Buttons,
    States,
    Health,
}

use Topic::*;

impl Topic {
    fn usage(self) -> Option<usize> {
        match self {
            Moves => Some(0),
            Buttons => Some(1),
            States => Some(2),
            Health => Some(3),
            _ => None,
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Resources => "lost rounds",
            Moves => "move starts",
            Buttons => "attack presses",
            States => "state starts",
            Health => "HP drops",
            _ => "observations",
        }
    }

    fn question(self) -> &'static str {
        match self {
            Conversions => "What happens after my opening hit?",
            Replies => "How did they respond after guarding?",
            Defense => "What opened my defense?",
            Spacing => "How often did I follow up at this gap?",
            Resources => "What was available before a round loss?",
            Rematches => "What changed in later games?",
            Moves => "Which moves did I use?",
            Buttons => "Which attacks did I press?",
            States => "Which states did I enter?",
            Health => "How large were my HP drops?",
        }
    }

    fn details(self) -> (&'static str, &'static str, [&'static str; 3]) {
        match self {
            Conversions => (
                "Conversions",
                "Follow-up requires a new move and more damage within 60 frames of continuous hit reaction.",
                ["Your opening move", "Follow-ups", "Rate"],
            ),
            Replies => (
                "Habits",
                "They guarded during your move and hit as it ended. Check footage before calling it a punish.",
                ["Your move during guard", "First hit HP", "Mean HP"],
            ),
            Defense => (
                "Defense",
                "Their move was on screen when your HP fell and hit reaction began. Only the first drop counts.",
                ["Their opening move", "First hit HP", "Mean HP"],
            ),
            Spacing => (
                "Spacing",
                "Horizontal gap at the opening hit relative to starting distance. Bars show observation counts.",
                ["Gap at contact", "Follow-ups", "Rate"],
            ),
            Resources => (
                "Resources",
                "Gauges just before confirmed round losses. A full gauge does not prove you could spend it.",
                ["Resources left", "Losses", "Share"],
            ),
            Rematches => (
                "Rematches",
                "First and later games against the same anonymous profile in this set. Unknown results show as ?.",
                ["Opponent group", "First game", "Later games"],
            ),
            Moves => (
                "Moves",
                "Identified move starts in verified logs. Other state changes are outside the denominator.",
                ["Your move", "Starts", "Share"],
            ),
            Buttons => (
                "Presses",
                "New attack button presses on observed clocks. Simultaneous presses count once. Execution is unconfirmed.",
                ["Your input", "Presses", "Share"],
            ),
            States => (
                "States",
                "Observed transitions with a known state. Conflicting readings at the same clock are omitted.",
                ["Your state", "Starts", "Share"],
            ),
            Health => (
                "HP lost",
                "HP decreases on adjacent samples. Each drop counts once, including follow-ups and guard damage.",
                ["Your HP drop", "Drops", "Share"],
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    LatestSession,
    Scope(Scope),
    Topic(Topic),
    Choose(Field),
    Apply(Field, usize),
    Clear,
    Focus(usize),
    Open([u8; 32], usize, u32),
    Drill(Topic, [u8; 32], usize, u32),
    Next(usize),
    Previous(usize),
    Pin(usize),
    Unpin,
    Recipe(usize),
    Copy,
}

struct Pin {
    key: String,
    capture: [u8; 32],
    index: usize,
    frame: u32,
}

#[derive(Default)]
pub(super) struct Panel {
    session: bool,
    query: Query,
    topic: Topic,
    offset: usize,
    examples: HashMap<String, usize>,
    focus: Option<String>,
    pin: Option<Pin>,
    picker: Option<Field>,
    picker_offset: usize,
    books: HashMap<usize, Option<crate::moves::Book>>,
}

impl Panel {
    pub fn scroll(&mut self, delta: i32) {
        let offset = if self.picker.is_some() {
            &mut self.picker_offset
        } else {
            &mut self.offset
        };
        *offset = offset.saturating_add_signed(delta as isize);
    }

    fn current(&self, key: &str, row: &Row) -> usize {
        self.examples.get(key).copied().unwrap_or_default() % row.examples.len()
    }

    fn active(&self, report: &Report) -> usize {
        self.focus
            .as_ref()
            .and_then(|k| report.rows.iter().position(|(name, _)| name == k))
            .unwrap_or_default()
    }

    fn focus_example(&mut self, report: &Report, target: (usize, usize, u32)) {
        for (key, row) in &report.rows {
            if let Some(at) = row.examples.iter().position(|&e| e == target) {
                self.focus = Some(key.clone());
                self.examples.insert(key.clone(), at);
                break;
            }
        }
    }

    fn reset_rows(&mut self) {
        self.examples.clear();
        self.offset = 0;
        self.focus = None;
        self.pin = None;
        self.picker = None;
    }
}

fn pair(s: &Slot) -> [&str; 2] {
    let me = s.review.side;
    [&s.chars[me], &s.chars[1 - me]]
}

impl App {
    pub(super) fn show_latest_session(&mut self) {
        self.close_player();
        self.patterns.picker = None;
        self.patterns.session = true;
        self.tab = Section::Patterns;
    }

    pub(super) fn change_pattern(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        match change {
            Change::LatestSession => {
                self.show_latest_session();
                return Ok(());
            }
            Change::Open(id, index, frame) => {
                self.open_example(hwnd, id, index, frame)?;
                return Ok(());
            }
            Change::Drill(topic, id, index, frame) => {
                let tracking = self.drill_tracking(Some(topic), id, index, frame);
                self.open_example(hwnd, id, index, frame)?;
                self.save_drill(index, tracking)?;
                if self.patterns.session {
                    self.close_player();
                    self.tab = Section::Practice;
                }
                return Ok(());
            }
            Change::Copy => {
                let report = Report::build(self);
                let topic = self.patterns.topic;
                let mut summary = report.summary(topic);
                if let Some((key, row)) = report.rows.get(self.patterns.active(&report)) {
                    let headline = row.headline(topic, report.total);
                    summary.push_str(&format!(
                        "\nFocus    {key}    {headline}\nWhich example should I check first, and what should I test in training?\n"
                    ));
                }
                clipboard::write(hwnd, &summary)?;
                self.status = "Copied Trends for coach without profiles or notes.".into();
                return Ok(());
            }
            Change::Focus(i)
            | Change::Next(i)
            | Change::Previous(i)
            | Change::Pin(i)
            | Change::Recipe(i) => {
                let report = Report::build(self);
                let (key, row) = report
                    .rows
                    .get(i)
                    .ok_or("Selection changed. Choose an example again.")?;
                let at = self.patterns.current(key, row);
                let (slot, index, frame) = row.examples[at];
                let s = &self.slots[slot];
                let data = &self.facts[&s.id].patterns;
                match change {
                    Change::Recipe(_) => {
                        let text = evidence::recipe(s, data, self.patterns.topic, index, frame)?;
                        clipboard::write(hwnd, &text)?;
                        self.status =
                            "Copied training setup with observed lead-in and frame window.".into();
                    }
                    Change::Pin(_) => {
                        self.patterns.pin = Some(Pin {
                            key: key.clone(),
                            capture: data.capture.ok_or("Missing verified log.")?,
                            index,
                            frame,
                        });
                    }
                    Change::Next(_) | Change::Previous(_) => {
                        let n = row.examples.len();
                        let step = if matches!(change, Change::Next(_)) {
                            1
                        } else {
                            n - 1
                        };
                        self.patterns.examples.insert(key.clone(), (at + step) % n);
                    }
                    _ => {}
                }
                self.patterns.focus = Some(key.clone());
                return Ok(());
            }
            Change::Choose(field) => {
                let p = &mut self.patterns;
                p.picker = (p.picker != Some(field)).then_some(field);
                p.picker_offset = 0;
                return Ok(());
            }
            Change::Unpin => {
                self.patterns.pin = None;
                return Ok(());
            }
            Change::Clear => self.patterns.query = Query::default(),
            Change::Scope(s) => self.patterns.query.scope = s,
            Change::Topic(t) => {
                self.patterns.session = false;
                self.patterns.topic = t;
            }
            Change::Apply(field, i) => {
                if matches!(field, Field::Usage | Field::Session | Field::Compare) {
                    self.patterns.session = false;
                }
                field.apply(i, &mut self.patterns, &self.slots);
            }
        }
        self.patterns.reset_rows();
        Ok(())
    }

    fn open_example(&mut self, hwnd: HWND, id: [u8; 32], index: usize, frame: u32) -> Outcome<()> {
        let slot = self
            .slots
            .iter()
            .position(|s| {
                self.facts
                    .get(&s.id)
                    .is_some_and(|f| f.patterns.capture == Some(id))
            })
            .ok_or("Replay no longer available.")?;
        if self.tab == Section::Patterns && !self.patterns.session {
            let report = Report::build(self);
            self.patterns.focus_example(&report, (slot, index, frame));
        }
        self.open_capture(hwnd, slot, id, index, frame)
    }
    pub(super) fn open_capture(
        &mut self,
        hwnd: HWND,
        slot: usize,
        id: [u8; 32],
        index: usize,
        frame: u32,
    ) -> Outcome<()> {
        if self.selected != slot || self.linked_log().is_none() {
            self.keep_draft();
            self.select(slot);
        }
        if self.linked_log().is_none_or(|l| l.capture != Some(id)) && self.input_error.is_none() {
            let key = &self.slots[slot].id;
            if let Some((path, log)) =
                self.observations
                    .get(key)
                    .into_iter()
                    .flatten()
                    .find_map(|p| {
                        let log = observations::read_log(p).ok()?;
                        (log.capture == Some(id)).then(|| (p.clone(), log))
                    })
            {
                let fact = self.facts.remove(key);
                self.set_log(path, log);
                if let Some(fact) = fact {
                    self.facts.insert(self.slots[slot].id.clone(), fact);
                }
            }
        }
        let log = self
            .linked_log()
            .ok_or("Could not verify the original frame log. Refresh and retry.")?;
        evidence::validate(log, id, index, frame)?;
        self.review.capture_locked = true;
        if self.recording_csv.is_some() && self.log_path != self.recording_csv {
            self.jump_log(index as u32)?;
            self.positioned = true;
            self.sync_cursor();
            self.status =
                "Video is from a different capture. Showing the original frame log.".into();
            return Ok(());
        }
        self.click(hwnd, Action::LogJump(index as u32))
    }
}
