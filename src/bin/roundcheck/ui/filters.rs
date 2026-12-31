use super::*;
use std::collections::HashMap;
pub(super) type Facts = HashMap<String, Fact>;

#[derive(Default)]
pub(super) struct Fact {
    pub video: bool,
    score: Option<[u32; 2]>,
}
impl Fact {
    pub fn new(log: &log::Log, video: bool) -> Self {
        Self {
            video,
            score: log::review::score(log),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Key {
    Matchup,
    Result,
    Version,
    Log,
    Video,
    Reset,
}

#[derive(Default)]
pub(super) struct Filters {
    pair: Option<[String; 2]>,
    result: Option<usize>,
    version: Option<i64>,
    log: bool,
    video: bool,
}

fn result(slot: &Slot, fact: Option<&Fact>) -> (usize, Option<[u32; 2]>) {
    if slot.review.result != 0 {
        return (slot.review.result, None);
    }
    let Some(score) = fact.and_then(|f| f.score) else {
        return (0, None);
    };
    let side = slot.review.side;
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
        format!("Result   {}", RESULTS[value])
    } else if value == 0 {
        String::new()
    } else {
        RESULTS[value].to_owned()
    }
}

impl Filters {
    fn matches(&self, s: &Slot, fact: Option<&Fact>) -> bool {
        self.version.is_none_or(|v| s.version == v)
            && self.pair.as_ref().is_none_or(|pair| {
                pair == &s.chars || pair[1] == s.chars[0] && pair[0] == s.chars[1]
            })
            && (!self.log || fact.is_some())
            && (!self.video || fact.is_some_and(|f| f.video))
            && self.result.is_none_or(|r| result(s, fact).0 == r)
    }
}

impl App {
    pub(super) fn filtered(&self) -> Vec<usize> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| self.filters.matches(s, self.facts.get(&s.id)).then_some(i))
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
        let Some(slot) = self.slots.get(self.selected) else {
            return;
        };
        let latest = self.slots.iter().map(|s| s.version).max();
        let f = &mut self.filters;
        match key {
            Key::Matchup => {
                f.pair = if f.pair.is_some() {
                    None
                } else {
                    Some(slot.chars.clone())
                }
            }
            Key::Result => {
                f.result = match f.result {
                    None => Some(2),
                    Some(2) => Some(0),
                    Some(0) => Some(1),
                    Some(1) => Some(3),
                    _ => None,
                }
            }
            Key::Version => f.version = if f.version.is_some() { None } else { latest },
            Key::Log => f.log = !f.log,
            Key::Video => f.video = !f.video,
            Key::Reset => *f = Default::default(),
        }
        self.refilter();
        if self.playback.running() {
            return;
        }
        self.status = if self.batch.count() > 0 {
            self.queue_status()
        } else {
            match key {
                Key::Version => "Highest battle version in this library. Check compatibility with your installed build.",
                Key::Result => "Cycle losses, unset, wins and draws. Select the score to override the result for your side.",
                Key::Matchup => "Matchup includes both seating orders.",
                _ => "Filters only change the list. Checked matches stay queued.",
            }.into()
        };
    }
}
pub(super) fn bar(a: &App, c: &mut Canvas) {
    let f = &a.filters;
    let v = f
        .version
        .or_else(|| a.slots.iter().map(|s| s.version).max())
        .unwrap_or_default();
    let count = a.slots.iter().filter(|s| s.version == v).count();
    let version = format!("v{v}   {count}");
    let res = match f.result {
        Some(1) => "Wins",
        Some(2) => "Losses",
        Some(0) => "Unset",
        Some(3) => "Draws",
        _ => "Result",
    };
    for (x, y, w, text, key, on) in [
        (14, 111, 98, "Matchup", Key::Matchup, f.pair.is_some()),
        (118, 111, 75, res, Key::Result, f.result.is_some()),
        (199, 111, 90, &version, Key::Version, f.version.is_some()),
        (14, 146, 98, "Has log", Key::Log, f.log),
        (118, 146, 92, "Has video", Key::Video, f.video),
        (216, 146, 73, "Reset", Key::Reset, false),
    ] {
        c.button([x, y, w, 29], text, Action::Filter(key), on)
    }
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
            score: Some([2, 0]),
        };
        let f = Filters {
            version: Some(slot.version),
            pair: Some([slot.chars[1].clone(), slot.chars[0].clone()]),
            result: Some(2),
            video: true,
            log: true,
        };
        assert_eq!(badge(&slot, Some(&fact), false), "W 2-0");
        assert!(!f.matches(&slot, Some(&fact)));
        slot.review.side = 1;
        assert!(f.matches(&slot, Some(&fact)));
        assert_eq!(badge(&slot, Some(&fact), false), "L 0-2");
        assert!(!f.matches(&slot, None));
        slot.review.result = 1;
        assert!(!f.matches(&slot, Some(&fact)));
        assert_eq!(badge(&slot, Some(&fact), false), "Win");
    }
}
