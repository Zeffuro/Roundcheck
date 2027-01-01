use super::*;
use std::collections::HashMap;
pub(super) type Facts = HashMap<String, Fact>;

#[derive(Default)]
pub(super) struct Fact {
    pub video: bool,
    pub bars: Vec<[u8; 2]>,
    pub patterns: patterns::Match,
    score: Option<[u32; 2]>,
}
impl Fact {
    pub fn new(log: &log::Log, video: bool) -> Self {
        Self::with_usage(log, video, &log::usage::analyze(log))
    }
    pub fn with_usage(log: &log::Log, video: bool, usage: &log::usage::Summary) -> Self {
        Self {
            video,
            bars: automatic::expected(log),
            patterns: patterns::Match::read(log, usage),
            score: log::review::score(log),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Key {
    Matchup(Option<usize>),
    Result(Option<usize>),
    Version(Option<i64>),
    Status(Status),
    Reset,
}
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Status {
    #[default]
    All,
    Log,
    Video,
    Inputs,
}
impl Status {
    pub fn choices() -> [(Self, &'static str); 4] {
        [
            (Self::All, "All"),
            (Self::Log, "Has log"),
            (Self::Video, "Has video"),
            (Self::Inputs, "Inputs only"),
        ]
    }
}

#[derive(Default)]
pub(super) struct Filters {
    pub pair: Option<[String; 2]>,
    pub result: Option<usize>,
    pub version: Option<i64>,
    pub status: Status,
}

pub(super) fn result(slot: &Slot, fact: Option<&Fact>) -> (usize, Option<[u32; 2]>) {
    if slot.review.hide_result {
        return (0, None);
    }
    if slot.review.result != 0 {
        return (slot.review.result, None);
    }
    let Some(score) = fact.and_then(|f| f.score) else {
        return (0, None);
    };
    let Some(side) = slot.local_side() else {
        return (0, None);
    };
    let [a, b] = [score[side], score[1 - side]];
    (
        if a > b {
            1
        } else if a < b {
            2
        } else {
            3
        },
        Some([a, b]),
    )
}
pub(super) fn badge(slot: &Slot, fact: Option<&Fact>, long: bool) -> String {
    let (value, score) = result(slot, fact);
    if let Some([a, b]) = score {
        format!(
            "{} {a}-{b}{}",
            ["", "W", "L", "D"][value],
            if long { "   Auto" } else { "" }
        )
    } else if long {
        format!(
            "Result  {}",
            if value == 0 && !slot.review.hide_result {
                "Auto"
            } else {
                RESULTS[value]
            }
        )
    } else if value == 0 {
        String::new()
    } else {
        RESULTS[value].to_owned()
    }
}

pub(super) fn same_matchup(pair: &[String; 2], chars: &[String; 2]) -> bool {
    pair == chars || pair[1] == chars[0] && pair[0] == chars[1]
}
impl Filters {
    fn matches(&self, s: &Slot, fact: Option<&Fact>, live: bool) -> bool {
        self.version.is_none_or(|v| s.version == v)
            && self.pair.as_ref().is_none_or(|p| same_matchup(p, &s.chars))
            && match self.status {
                Status::All => true,
                Status::Log => fact.is_some(),
                Status::Video => live || fact.is_some_and(|f| f.video),
                Status::Inputs => !live && fact.is_none(),
            }
            && self.result.is_none_or(|r| result(s, fact).0 == r)
    }
}

impl App {
    pub(super) fn filtered(&self) -> Vec<usize> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                (self.review.includes(self, i)
                    && self.filters.matches(
                        s,
                        self.facts.get(&s.id),
                        matches!(self.filters.status, Status::Video | Status::Inputs)
                            && self.auto.has_clip(&s.id),
                    ))
                .then_some(i)
            })
            .collect()
    }
    pub(super) fn neighbor(&self, delta: isize) -> Option<usize> {
        let rows = self.filtered();
        if let Some(i) = rows.iter().position(|&s| s == self.selected) {
            rows.get(i.saturating_add_signed(delta)).copied()
        } else {
            rows.first().copied()
        }
    }
    pub(super) fn reveal(&mut self) {
        if let Some(row) = self.filtered().iter().position(|&i| i == self.selected) {
            self.first = self
                .first
                .min(row)
                .max((row + 1).saturating_sub(self.visible));
        }
    }
    pub(super) fn refilter(&mut self) {
        self.first = 0;
        let rows = self.filtered();
        if let Some(&first) = rows.first()
            && !rows.contains(&self.selected)
        {
            self.keep_draft();
            self.select(first);
        }
        self.reveal();
    }
    pub(super) fn change_filter(&mut self, key: Key) {
        self.review.groups = false;
        let f = &mut self.filters;
        match key {
            Key::Matchup(i) => f.pair = i.and_then(|i| self.slots.get(i)).map(|s| s.chars.clone()),
            Key::Result(r) => f.result = r,
            Key::Version(v) => f.version = v,
            Key::Status(status) => f.status = status,
            Key::Reset => {
                *f = Default::default();
                self.review.groups = false;
                self.review.only_pins = false;
            }
        }
        self.refilter();
        if !self.playback.running() {
            self.status = if self.batch.count() > 0 {
                self.queue_status()
            } else {
                "Filters updated.".into()
            };
        }
    }
}
pub(super) fn bar(a: &App, c: &mut Canvas, count: usize) {
    use menu::Kind::*;
    let f = &a.filters;
    let pair = f
        .pair
        .as_ref()
        .map_or_else(|| "Matchup".to_owned(), |p| p.join(" vs "));
    let version = f
        .version
        .map_or_else(|| "Patch".to_owned(), |v| format!("v{v}"));
    let result = f.result.map_or("Result", |i| RESULTS[i]);
    let status = if f.status == Status::All {
        "Status"
    } else {
        Status::choices()
            .into_iter()
            .find(|r| r.0 == f.status)
            .unwrap()
            .1
    };
    let split = view::SIDEBAR - 158;
    c.dropdown([12, 74, split - 18, 29], &pair, Action::Menu(Matchup));
    c.dropdown([split, 74, 104, 29], result, Action::Menu(Result));
    c.button([split + 110, 74, 36, 29], "⋯", Action::Menu(Library), false);
    c.dropdown([12, 109, split - 18, 29], status, Action::Menu(State));
    c.dropdown([split, 109, 78, 29], &version, Action::Menu(Patch));
    c.center(
        [split + 80, 109, 67, 29],
        &format!("{count} of {}", a.slots.len()),
        -12,
        DIM,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn side_and_manual_result_control_filters() {
        let mut slot = crate::model::preview().unwrap().remove(0);
        slot.review.side = 0;
        slot.review.result = 0;
        let fact = Fact {
            video: true,
            bars: vec![],
            score: Some([2, 0]),
            ..Default::default()
        };
        let f = Filters {
            version: Some(slot.version),
            pair: Some([slot.chars[1].clone(), slot.chars[0].clone()]),
            result: Some(2),
            status: Status::Video,
        };
        assert_eq!(slot.local_side(), None);
        assert_eq!(badge(&slot, Some(&fact), false), "");
        slot.choose_side(Some(0)).unwrap();
        assert_eq!(badge(&slot, Some(&fact), false), "W 2-0");
        assert!(!f.matches(&slot, Some(&fact), false));
        slot.choose_side(Some(1)).unwrap();
        assert!(f.matches(&slot, Some(&fact), false));
        assert_eq!(badge(&slot, Some(&fact), false), "L 0-2");
        assert!(!f.matches(&slot, None, false));
        let inputs = Filters {
            status: Status::Inputs,
            ..Default::default()
        };
        assert!(inputs.matches(&slot, None, false));
        assert!(!inputs.matches(&slot, Some(&fact), false));
        slot.review.hide_result = true;
        assert_eq!(badge(&slot, Some(&fact), false), "");
        slot.review.hide_result = false;
        slot.review.result = 1;
        assert!(!f.matches(&slot, Some(&fact), false));
        assert_eq!(badge(&slot, Some(&fact), false), "Win");
    }
}
