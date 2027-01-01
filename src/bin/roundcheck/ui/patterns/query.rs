use super::*;
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
pub(in crate::ui) enum Scope {
    #[default]
    Library,
    Matchup,
    Checked,
    Pinned,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Patch {
    #[default]
    Latest,
    Version(i64),
    All,
}

#[derive(Default, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
enum Evidence {
    #[default]
    Logs,
    Video,
    Clean,
    Spacing,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Period {
    #[default]
    All,
    Day(u32),
    Split(u32),
}

pub(super) fn day(ms: u64) -> u32 {
    if ms == 0 {
        return 0;
    }
    library::local_time(ms).map_or(0, |t| {
        u32::from(t.wYear) * 10000 + u32::from(t.wMonth) * 100 + u32::from(t.wDay)
    })
}

pub(super) fn date(d: u32) -> String {
    format!("{:04}-{:02}-{:02}", d / 10000, d / 100 % 100, d % 100)
}

#[derive(Default, Clone)]
pub(super) struct Query {
    pub scope: Scope,
    pub period: Period,
    patch: Patch,
    result: Option<usize>,
    evidence: Evidence,
    you: Option<String>,
    opponent: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) enum Field {
    Set,
    Version,
    Session,
    Compare,
    You,
    Opponent,
    Score,
    Source,
    Usage,
}

use Field::*;

const SETS: [(Scope, &str); 4] = [
    (Scope::Library, "Library"),
    (Scope::Matchup, "Matchup"),
    (Scope::Checked, "Checked"),
    (Scope::Pinned, "Pinned"),
];
const SOURCES: [(Evidence, &str); 4] = [
    (Evidence::Logs, "Verified logs"),
    (Evidence::Video, "With video"),
    (Evidence::Clean, "Clean clocks"),
    (Evidence::Spacing, "Stable gap"),
];
const SCORES: [&str; 4] = ["Unknown", "Wins", "Losses", "Draws"];
const USAGE: [Topic; 4] = [Moves, Buttons, States, Health];

impl Field {
    pub(super) fn title(self) -> &'static str {
        match self {
            Set => "Choose a set of replays",
            Version => {
                "Battle version. Latest uses the highest version with usable logs in this set."
            }
            Session => "Session by local replay date. Picking one day clears date comparison.",
            Compare => "Compare dates before and from the selected day. Descriptive only.",
            You => "Your character",
            Opponent => "Opponent character",
            Score => "Match result",
            Source => "Verified logs only. Clean clocks exclude gaps, disagreements and conflicts.",
            Usage => "Your observed usage",
        }
    }

    fn characters(slots: &[Slot]) -> Vec<String> {
        slots
            .iter()
            .flat_map(|s| &s.chars)
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn dates(slots: &[Slot]) -> Vec<u32> {
        slots
            .iter()
            .map(|s| day(s.date))
            .filter(|&d| d != 0)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    fn versions(slots: &[Slot]) -> Vec<i64> {
        slots
            .iter()
            .map(|s| s.version)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    pub(super) fn options(self, slots: &[Slot]) -> Vec<String> {
        let mut items = vec![];
        match self {
            Version => {
                items.extend(["Latest patch".into(), "All patches".into()]);
                items.extend(
                    Self::versions(slots)
                        .into_iter()
                        .map(|v| format!("Patch v{v}")),
                );
            }
            Session | Compare => {
                items.push(
                    if self == Session {
                        "All dates"
                    } else {
                        "No comparison"
                    }
                    .into(),
                );
                items.extend(Self::dates(slots).into_iter().map(|d| {
                    if self == Compare {
                        format!("From {}", date(d))
                    } else {
                        date(d)
                    }
                }));
            }
            You | Opponent => {
                items.push(
                    if self == You {
                        "Any character"
                    } else {
                        "Any opponent"
                    }
                    .into(),
                );
                items.extend(Self::characters(slots));
            }
            Score => {
                items.push("All results".into());
                items.extend(SCORES.map(str::to_string));
            }
            Source => items.extend(SOURCES.map(|(_, s)| s.to_owned())),
            Set => items.extend(SETS.map(|(_, s)| s.to_owned())),
            Usage => items.extend(USAGE.map(|t| t.details().0.to_owned())),
        }
        items
    }

    pub(super) fn apply(self, i: usize, p: &mut Panel, slots: &[Slot]) {
        let q = &mut p.query;
        let index = i.checked_sub(1);
        match self {
            Version => {
                q.patch = match i {
                    0 => Patch::Latest,
                    1 => Patch::All,
                    _ => {
                        if let Some(&v) = Self::versions(slots).get(i - 2) {
                            Patch::Version(v)
                        } else {
                            return;
                        }
                    }
                }
            }
            Session | Compare => {
                q.period = match index {
                    None => Period::All,
                    Some(j) => {
                        if let Some(&d) = Self::dates(slots).get(j) {
                            if self == Session {
                                Period::Day(d)
                            } else {
                                Period::Split(d)
                            }
                        } else {
                            return;
                        }
                    }
                };
            }
            You | Opponent => {
                let v = index.and_then(|j| Self::characters(slots).get(j).cloned());
                if self == You {
                    q.you = v
                } else {
                    q.opponent = v
                }
            }
            Score => q.result = index.filter(|&j| j < SCORES.len()),
            Source => {
                if let Some(&(v, _)) = SOURCES.get(i) {
                    q.evidence = v
                }
            }
            Set => {
                if let Some(&(v, _)) = SETS.get(i) {
                    q.scope = v
                }
            }
            Usage => {
                if let Some(&t) = USAGE.get(i) {
                    p.topic = t
                }
            }
        }
    }

    pub(super) fn choice(self, i: usize) -> Change {
        if self == Set {
            Change::Scope(SETS[i].0)
        } else {
            Change::Apply(self, i)
        }
    }

    pub(super) fn selected(self, p: &Panel) -> String {
        match self {
            Usage => p.topic.details().0.into(),
            Compare if !matches!(p.query.period, Period::Split(_)) => "No comparison".into(),
            You if p.query.you.is_none() => "Any character".into(),
            Opponent if p.query.opponent.is_none() => "Any opponent".into(),
            _ => p.query.label(self),
        }
    }
}

impl Query {
    pub(super) fn label(&self, field: Field) -> String {
        match field {
            Set => SETS.iter().find(|r| r.0 == self.scope).unwrap().1.into(),
            Version => match self.patch {
                Patch::Latest => "Latest patch".into(),
                Patch::All => "All patches".into(),
                Patch::Version(v) => format!("Patch v{v}"),
            },
            Session => {
                if let Period::Day(d) = self.period {
                    date(d)
                } else {
                    "All dates".into()
                }
            }
            Compare => {
                if let Period::Split(d) = self.period {
                    format!("From {}", date(d))
                } else {
                    "Compare dates".into()
                }
            }
            You => self.you.as_deref().unwrap_or("You").into(),
            Opponent => self.opponent.as_deref().unwrap_or("Opponent").into(),
            Score => self
                .result
                .and_then(|i| SCORES.get(i).copied())
                .unwrap_or("All results")
                .into(),
            Source => SOURCES
                .iter()
                .find(|r| r.0 == self.evidence)
                .unwrap()
                .1
                .into(),
            Usage => "Usage".into(),
        }
    }

    pub(super) fn scope_matches(
        &self,
        s: &Slot,
        selected: Option<&Slot>,
        batch: &batch::Batch,
    ) -> bool {
        match self.scope {
            Scope::Library => true,
            Scope::Checked => batch.checked(s),
            Scope::Pinned => s.review.pinned,
            Scope::Matchup => selected.is_some_and(|selected| {
                known(selected)
                    && if known(s) {
                        pair(selected) == pair(s)
                    } else {
                        filters::same_matchup(&s.chars, &selected.chars)
                    }
            }),
        }
    }

    fn includes(&self, s: &Slot, f: &filters::Fact) -> bool {
        let [mine, theirs] = pair(s);
        self.you.as_deref().is_none_or(|v| v == mine)
            && self.opponent.as_deref().is_none_or(|v| v == theirs)
            && self
                .result
                .is_none_or(|v| v == filters::result(s, Some(f)).0)
            && match self.evidence {
                Evidence::Logs => true,
                Evidence::Video => f.video,
                Evidence::Clean => f.patterns.clean_clocks,
                Evidence::Spacing => f.patterns.scaled,
            }
    }

    pub(super) fn select<'a>(
        &self,
        slots: impl Iterator<Item = (usize, &'a Slot)>,
        facts: &'a filters::Facts,
        report: &mut Report,
    ) -> Vec<(usize, &'a Slot, &'a filters::Fact, u32)> {
        let mut seen = HashSet::new();
        let mut eligible = vec![];
        for (i, s) in slots {
            if !seen.insert(&s.id) {
                continue;
            }
            report.selected += 1;
            let Some(f) = facts.get(&s.id).filter(|f| f.patterns.capture.is_some()) else {
                continue;
            };
            report.verified += 1;
            if !known(s) {
                report.unknown_side += 1;
                continue;
            }
            let d = day(s.date);
            if !self.includes(s, f)
                || match self.period {
                    Period::All => false,
                    Period::Day(v) => d != v,
                    Period::Split(_) => d == 0,
                }
            {
                continue;
            }
            eligible.push((i, s, f, d));
        }
        let newest = eligible.iter().map(|(_, s, ..)| s.version).max();
        let version = match self.patch {
            Patch::Latest => newest,
            Patch::Version(v) => Some(v),
            Patch::All => None,
        };
        eligible.retain(|(_, s, ..)| version.is_none_or(|v| v == s.version));
        eligible.sort_by_key(|(_, s, ..)| s.date);
        report.criteria = format!(
            "{}    {}    {}    {}    {}    You {}    Opponent {}",
            self.label(Set),
            self.label(Version),
            self.label(Source),
            self.label(Score),
            if matches!(self.period, Period::Split(_)) {
                self.label(Compare)
            } else {
                self.label(Session)
            },
            self.you.as_deref().unwrap_or("any"),
            self.opponent.as_deref().unwrap_or("any")
        );
        eligible
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DrillScope {
    players: [String; 2],
    version: i64,
    scope: Scope,
    result: Option<usize>,
    evidence: Evidence,
}

impl DrillScope {
    pub(super) fn new(q: &Query, s: &Slot) -> Option<Self> {
        (known(s) && s.version > 0).then(|| Self {
            players: pair(s).map(str::to_owned),
            version: s.version,
            scope: q.scope,
            result: q.result,
            evidence: q.evidence,
        })
    }

    pub(super) fn query(&self) -> Query {
        Query {
            scope: self.scope,
            period: Period::All,
            patch: Patch::Version(self.version),
            result: self.result,
            evidence: self.evidence,
            you: Some(self.players[0].clone()),
            opponent: Some(self.players[1].clone()),
        }
    }

    pub(super) fn label(&self) -> String {
        let q = self.query();
        let [mine, theirs] = &self.players;
        let mut label = format!("{mine} vs {theirs}    v{}", self.version);
        if matches!(self.scope, Scope::Checked | Scope::Pinned) {
            label.push_str(&format!("    {}", q.label(Set)));
        }
        if self.evidence != Evidence::Logs {
            label.push_str(&format!("    {}", q.label(Source)));
        }
        if self.result.is_some() {
            label.push_str(&format!("    {}", q.label(Score)));
        }
        label
    }
}

fn known(s: &Slot) -> bool {
    s.detected_side.is_some() || s.review.manual_side
}
