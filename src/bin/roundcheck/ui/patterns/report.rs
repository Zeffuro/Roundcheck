use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Row {
    pub examples: Vec<(usize, usize, u32)>,
    pub results: Vec<usize>,
    pub matches: usize,
    pub eligible_matches: usize,
    pub damage: usize,
    pub eligible: usize,
    pub follows: usize,
    pub kos: usize,
    pub split: [Slice; 2],
    pub(super) last_eligible: Option<(usize, usize, u32)>,
}

#[derive(Default)]
pub(super) struct Slice {
    n: usize,
    sum: usize,
    results: Vec<usize>,
    matches: usize,
}

impl Slice {
    pub(super) fn metric(&self, topic: Topic, total: usize) -> String {
        match topic {
            Rematches => record(&self.results),
            Replies | Defense if self.n > 0 => format!(
                "{:.1} HP mean in {}",
                self.sum as f64 / self.n as f64,
                self.n
            ),
            Replies | Defense => "No hits".into(),
            Conversions | Spacing => {
                format!("{} of {}   {}", self.sum, self.n, percent(self.sum, self.n))
            }
            _ => format!("{} of {total}   {}", self.n, percent(self.n, total)),
        }
    }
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

fn uncertainty(n: usize, total: usize) -> String {
    if total == 0 {
        return "No eligible windows".into();
    }
    let z = 1.96;
    let count = total as f64;
    let p = n as f64 / count;
    let center = p + z * z / (2. * count);
    let margin = z * ((p * (1. - p) + z * z / (4. * count)) / count).sqrt();
    let scale = 100. / (1. + z * z / count);
    format!(
        "95% Wilson {:.0} to {:.0}%",
        ((center - margin) * scale).max(0.),
        ((center + margin) * scale).min(100.)
    )
}

impl Row {
    fn push(&mut self, example: (usize, usize, u32), period: usize, value: Option<usize>) {
        if self.examples.last().is_none_or(|e| e.0 != example.0) {
            self.matches += 1
        }
        self.examples.push(example);
        if let Some(value) = value {
            if self.last_eligible.map(|e| e.0) != Some(example.0) {
                self.eligible_matches += 1;
                self.split[period].matches += 1;
            }
            self.last_eligible = Some(example);
            self.eligible += 1;
            self.split[period].n += 1;
            self.split[period].sum += value;
        }
    }

    pub(super) fn metrics(&self, topic: Topic, total: usize) -> [String; 2] {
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
            Rematches => [
                ["?", "Win", "Loss", "Draw"][self.results[0]].into(),
                record(&self.results[1..]),
            ],
            _ => [format!("{n} of {total}"), percent(n, total)],
        }
    }

    pub(super) fn headline(&self, topic: Topic, total: usize) -> String {
        let [a, b] = self.metrics(topic, total);
        let n = self.examples.len();
        match topic {
            Conversions | Spacing => format!("{a} eligible hits followed up    {b}"),
            Replies | Defense => format!("{a} HP across {n} hits    {b} HP mean"),
            Rematches => format!("First game   {a}     Later   {b}"),
            _ => format!("{a} {}    {b}", topic.unit()),
        }
    }

    pub(super) fn diagnostics(&self, topic: Topic) -> String {
        if matches!(topic, Conversions | Spacing) {
            let missing = self.examples.len() - self.eligible - self.kos;
            format!(
                "{} eligible matches    {} KO    {missing} incomplete    {}",
                self.eligible_matches,
                self.kos,
                uncertainty(self.follows, self.eligible)
            )
        } else {
            format!(
                "{} matches    {} observations",
                self.matches,
                self.examples.len()
            )
        }
    }
}

#[derive(Default)]
pub(super) struct Session {
    results: Vec<usize>,
    opened: usize,
    faced: usize,
    versions: BTreeSet<i64>,
}

#[derive(Default)]
pub(super) struct Report {
    pub rows: Vec<(String, Row)>,
    pub results: Vec<usize>,
    pub unknown_side: usize,
    pub selected: usize,
    pub verified: usize,
    pub scaled: usize,
    pub opened: usize,
    pub faced: usize,
    pub total: usize,
    pub periods: [usize; 2],
    pub games: [usize; 2],
    pub criteria: String,
    pub split: Option<u32>,
    pub(super) versions: BTreeSet<i64>,
    pub(super) dates: BTreeMap<u32, Session>,
    pub(super) clean: usize,
    pub(super) skipped: usize,
    pub(super) singles: usize,
}

impl Report {
    pub(super) fn build(a: &App) -> Self {
        let q = &a.patterns.query;
        Self::collect(
            a.patterns.topic,
            q,
            a.slots
                .iter()
                .enumerate()
                .filter(|(_, s)| q.scope_matches(s, a.slots.get(a.selected), &a.batch)),
            &a.facts,
        )
    }

    pub(super) fn collect<'a>(
        topic: Topic,
        q: &Query,
        slots: impl Iterator<Item = (usize, &'a Slot)>,
        facts: &'a filters::Facts,
    ) -> Self {
        let mut r = Self::default();
        if let Period::Split(d) = q.period {
            r.split = Some(d)
        }
        let selected = q.select(slots, facts, &mut r);
        r.aggregate(topic, selected)
    }

    pub(super) fn aggregate<'a>(
        self,
        topic: Topic,
        selected: impl IntoIterator<Item = (usize, &'a Slot, &'a filters::Fact, u32)>,
    ) -> Self {
        let mut r = self;
        let mut rows = BTreeMap::<String, Row>::new();
        let mut rivals = HashMap::<u64, usize>::new();
        for (i, s, f, d) in selected {
            let period = usize::from(r.split.is_some_and(|cut| d >= cut));
            r.games[period] += 1;
            r.versions.insert(s.version);
            let side = s.review.side;
            let [mine, theirs] = pair(s);
            let result = filters::result(s, Some(f)).0;
            r.results.push(result);
            let data = &f.patterns;
            if d != 0 {
                let session = r.dates.entry(d).or_default();
                session.results.push(result);
                session.opened += data.hits[side].len();
                session.faced += data.hits[1 - side].len();
                session.versions.insert(s.version);
            }
            r.scaled += usize::from(data.scaled);
            r.clean += usize::from(data.clean_clocks);
            r.opened += data.hits[side].len();
            r.faced += data.hits[1 - side].len();
            if topic == Rematches {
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
                    row.push((i, index, frame), period, Some(0));
                    row.results.push(result);
                    row.split[period].results.push(result);
                } else {
                    r.skipped += 1
                }
                continue;
            }
            if topic == Resources {
                r.skipped += data.missing_meter[side];
                for loss in &data.losses[side] {
                    if loss.tension > 10000 || loss.burst > 15000 {
                        r.skipped += 1;
                        continue;
                    }
                    let t = if loss.tension < 5000 {
                        "Under 50%"
                    } else {
                        "50%+"
                    };
                    let b = if loss.burst == 15000 {
                        "full Burst"
                    } else {
                        "below full Burst"
                    };
                    rows.entry(format!("{t} Tension, {b}")).or_default().push(
                        (i, loss.index, loss.frame),
                        period,
                        Some(0),
                    );
                }
                continue;
            }
            if let Some(kind) = topic.usage() {
                let groups = &data.usage[side][kind];
                if groups.is_empty() {
                    r.skipped += 1
                }
                for g in groups {
                    let row = rows.entry(format!("{mine}   {}", g.label)).or_default();
                    for &(j, frame) in &g.events {
                        row.push((i, j, frame), period, Some(0));
                    }
                }
                continue;
            }
            let attacker = if matches!(topic, Defense | Replies) {
                1 - side
            } else {
                side
            };
            if topic != Spacing {
                r.skipped += data.drops[1 - attacker].saturating_sub(data.hits[attacker].len());
            }
            for h in &data.hits[attacker] {
                let (key, j, frame) = match topic {
                    Replies => {
                        let Some((j, frame, label)) = &h.reply else {
                            r.singles += 1;
                            continue;
                        };
                        (format!("{mine}   {label}"), *j, *frame)
                    }
                    Spacing => {
                        let Some(range) = h.range else {
                            r.skipped += 1;
                            continue;
                        };
                        (analysis::RANGES[range].to_owned(), h.index, h.frame)
                    }
                    Defense => (format!("{theirs}   {}", h.label), h.index, h.frame),
                    Conversions => (format!("{mine}   {}", h.label), h.index, h.frame),
                    _ => unreachable!(),
                };
                let row = rows.entry(key).or_default();
                let value = if matches!(topic, Conversions | Spacing) {
                    row.kos += usize::from(h.ko);
                    row.follows += usize::from(h.follow == Some(true));
                    h.follow.map(usize::from)
                } else {
                    Some(usize::from(h.damage))
                };
                row.damage += usize::from(h.damage);
                row.push((i, j, frame), period, value);
            }
        }
        for (name, row) in rows {
            if topic == Rematches && row.examples.len() == 1 {
                r.singles += 1;
                continue;
            }
            if row.examples.is_empty() {
                continue;
            }
            r.total += row.examples.len();
            for (n, slice) in r.periods.iter_mut().zip(&row.split) {
                *n += slice.n
            }
            r.rows.push((name, row));
        }
        if topic == Spacing {
            r.rows
                .sort_by_key(|(name, _)| analysis::RANGES.iter().position(|v| v == name));
        } else {
            r.rows
                .sort_by_key(|(_, r)| std::cmp::Reverse((r.eligible, r.examples.len())));
        }
        r
    }

    pub(super) fn mixed(&self) -> bool {
        self.versions.len() > 1
    }

    pub(super) fn patch(&self) -> String {
        let list = self
            .versions
            .iter()
            .map(|v| format!("v{v}"))
            .collect::<Vec<_>>()
            .join(", ");
        if self.mixed() {
            format!("Mixed patches   {list}")
        } else if list.is_empty() {
            "No patch in use".into()
        } else {
            format!("Patch {list}")
        }
    }

    pub(super) fn header(&self) -> String {
        format!(
            "{} matches    {}    {} openings for you    {} against    {} dates",
            self.results.len(),
            record(&self.results),
            self.opened,
            self.faced,
            self.dates.len()
        )
    }

    pub(super) fn session_header(&self) -> String {
        format!(
            "{}    Openings    {} for you    {} against    Most common example per topic",
            record(&self.results).replace('?', " unknown"),
            self.opened,
            self.faced
        )
    }

    pub(super) fn coverage(&self) -> String {
        let filtered = self
            .verified
            .saturating_sub(self.unknown_side + self.results.len());
        format!(
            "{} in set    {} verified logs    {} need logs    {} need a side    {filtered} filtered out    {} clean clocks    {} stable gap    Move data r{}",
            self.selected,
            self.verified,
            self.selected - self.verified,
            self.unknown_side,
            self.clean,
            self.scaled,
            crate::move_data::active().revision
        )
    }

    pub(super) fn exclusions(&self, topic: Topic) -> String {
        let n = self.skipped;
        match topic {
            Rematches => format!(
                "{n} missing reliable rival IDs    {} single games excluded",
                self.singles
            ),
            Resources => format!("{n} round losses without valid gauges excluded"),
            Replies => format!(
                "{} openings without guard reply    {n} other HP drops excluded",
                self.singles
            ),
            Spacing => format!("{n} openings without stable gap excluded"),
            Conversions | Defense => format!("{n} HP drops outside identified openings excluded"),
            _ => format!("{n} matches without qualifying events"),
        }
    }

    pub(super) fn compare(&self, row: &Row, t: Topic) -> Option<[String; 2]> {
        self.split.map(|d| {
            [0, 1].map(|i| {
                let label = if i == 0 { "Before" } else { "From" };
                format!(
                    "{label} {}    {} of {} games    {}",
                    query::date(d),
                    row.split[i].matches,
                    self.games[i],
                    row.split[i].metric(t, self.periods[i])
                )
            })
        })
    }

    pub(super) fn summary(&self, topic: Topic) -> String {
        let (title, details, [key, left, right]) = topic.details();
        let mut out = format!(
            "{title}    {}\n{}\n{}\n{}\n{}\n{details}\n{}\nVerified logs with chosen or detected sides. Move labels use current mapping. Unknown results show as ?. Local replay dates, descriptive only.\n",
            self.patch(),
            self.criteria,
            self.header(),
            self.coverage(),
            topic.question(),
            self.exclusions(topic)
        );
        if matches!(topic, Conversions | Spacing) {
            out.push_str("Rates exclude finishing hits and incomplete windows. Wilson intervals assume independent observations. Repeated examples may be correlated.\n");
        }
        out.push_str(&format!(
            "\n{key}\tCount\t{left}\t{right}\tMatches\tEvidence"
        ));
        if self.split.is_some() {
            out.push_str("\tBefore\tFrom")
        }
        out.push('\n');
        for (name, row) in &self.rows {
            let [a, b] = row.metrics(topic, self.total);
            out.push_str(&format!(
                "{name}\t{}\t{a}\t{b}\t{}\t{}",
                row.examples.len(),
                row.matches,
                row.diagnostics(topic)
            ));
            if let Some([a, b]) = self.compare(row, topic) {
                out.push_str(&format!("\t{a}\t{b}"))
            }
            out.push('\n');
        }
        if !self.dates.is_empty() {
            out.push_str(
                "\nLocal replay date\tBattle versions\tGames\tResults\tOpenings for\tAgainst\n",
            );
            for (day, s) in &self.dates {
                let versions = s
                    .versions
                    .iter()
                    .map(|v| format!("v{v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "{}\t{versions}\t{}\t{}\t{}\t{}\n",
                    query::date(*day),
                    s.results.len(),
                    record(&s.results),
                    s.opened,
                    s.faced
                ));
            }
        }
        out
    }
}
