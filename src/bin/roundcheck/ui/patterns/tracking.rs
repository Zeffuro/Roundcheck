use super::*;
use query::DrillScope;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) struct Target {
    pub slot: usize,
    pub capture: [u8; 32],
    pub index: usize,
    pub frame: u32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) struct Tracking {
    scope: DrillScope,
    topic: Topic,
    key: String,
    day: u32,
    baseline: Counts,
    #[serde(default)]
    revision: u32,
    replays: std::collections::BTreeMap<String, usize>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Counts {
    games: usize,
    matched: usize,
    events: usize,
    value: usize,
}

impl Counts {
    fn new(t: Topic, r: &Report, row: &Row) -> Self {
        Self {
            games: r.results.len(),
            matched: row.eligible_matches,
            events: row.eligible,
            value: match t {
                Conversions | Spacing => row.follows,
                Replies | Defense => row.damage,
                _ => r.total,
            },
        }
    }

    fn detail(&self, t: Topic) -> String {
        let n = self.events;
        let value = self.value;
        let metric = match t {
            Conversions | Spacing => format!("Follow-ups    {value} of {n}"),
            Replies | Defense if n > 0 => {
                format!("Hits    {n}    Mean HP    {:.1}", value as f64 / n as f64)
            }
            _ => format!("{n} of {value} {}", t.unit()),
        };
        format!("{metric}    Games    {} of {}", self.matched, self.games)
    }
}

pub(in crate::ui) struct Comparison {
    pub title: String,
    pub scope: String,
    pub baseline: String,
    pub later: String,
    pub example: Option<Target>,
}

struct Library<'a> {
    slots: &'a [Slot],
    facts: &'a filters::Facts,
    batch: &'a batch::Batch,
}

impl<'a> From<&'a App> for Library<'a> {
    fn from(a: &'a App) -> Self {
        Self {
            slots: &a.slots,
            facts: &a.facts,
            batch: &a.batch,
        }
    }
}

impl Library<'_> {
    fn scoped(&self, q: &Query) -> impl Iterator<Item = (usize, &Slot)> {
        self.slots.iter().enumerate().filter(|(_, s)| {
            // The saved player pair already fixes the direction of Matchup.
            q.scope == Scope::Matchup || q.scope_matches(s, None, self.batch)
        })
    }

    fn baseline(&self, q: &Query, topic: Option<Topic>, target: Target) -> Option<Tracking> {
        let Target {
            slot,
            capture,
            index,
            frame,
        } = target;
        let s = self.slots.get(slot)?;
        let day = query::day(s.date);
        let data = &self.facts.get(&s.id)?.patterns;
        if day == 0 || data.capture != Some(capture) {
            return None;
        }
        let scope = DrillScope::new(q, s)?;
        let side = s.review.side;
        let hit = data.hits[side]
            .iter()
            .find(|h| h.index == index && h.frame == frame);
        let t = topic.or_else(|| {
            if hit.is_some() {
                Some(Conversions)
            } else if data.hits[1 - side]
                .iter()
                .any(|h| h.index == index && h.frame == frame)
            {
                Some(Defense)
            } else if data.losses[side]
                .iter()
                .any(|l| l.index == index && l.frame == frame)
            {
                Some(Resources)
            } else {
                None
            }
        })?;
        if t == Rematches || matches!(t, Conversions | Spacing) && hit?.follow.is_none() {
            return None;
        }
        let mut query = scope.query();
        query.period = Period::Day(day);
        let mut report = Report::default();
        let selected = query.select(self.scoped(&query), self.facts, &mut report);
        let replays = selected
            .iter()
            .map(|(_, slot, ..)| (slot.id.clone(), slot.review.side))
            .collect();
        let r = report.aggregate(t, selected);
        let (key, row) = r
            .rows
            .iter()
            .find(|(_, row)| row.examples.contains(&(slot, index, frame)))?;
        Some(Tracking {
            scope,
            topic: t,
            key: key.clone(),
            day,
            baseline: Counts::new(t, &r, row),
            revision: crate::move_data::active().revision,
            replays,
        })
    }

    fn compare(&self, track: &Tracking) -> Comparison {
        let q = track.scope.query();
        let t = track.topic;
        let mut result = Comparison {
            title: format!("{}    {}", track.title(), track.key),
            scope: track.scope.label(),
            baseline: format!(
                "Baseline    {}    {}",
                query::date(track.day),
                track.baseline.detail(t)
            ),
            later: "No later verified games in this scope.".into(),
            example: None,
        };
        if track.revision != crate::move_data::active().revision {
            result.later = "Move data changed. Save a new baseline from Trends.".into();
            return result;
        }
        if self.slots.iter().any(|s| {
            track
                .replays
                .get(&s.id)
                .is_some_and(|&side| side != s.review.side)
        }) {
            result.later = "A baseline side changed. Check your side and save a new drill.".into();
            return result;
        }
        let slots = self
            .scoped(&q)
            .filter(|(_, s)| query::day(s.date) > track.day && !track.replays.contains_key(&s.id));
        let r = Report::collect(t, &q, slots, self.facts);
        if r.results.is_empty() {
            return result;
        }
        let Some((_, row)) = r
            .rows
            .iter()
            .find(|(k, row)| k == &track.key && row.eligible > 0)
        else {
            result.later = format!(
                "Later games    {}    No matching eligible examples.",
                r.results.len()
            );
            return result;
        };
        result.later = format!("Later    {}", Counts::new(t, &r, row).detail(t));
        if let Some((slot, index, frame)) = row.last_eligible
            && let Some(capture) = self.facts[&self.slots[slot].id].patterns.capture
        {
            result.example = Some(Target {
                slot,
                capture,
                index,
                frame,
            });
        }
        result
    }
}

impl Tracking {
    pub(in crate::ui) fn title(&self) -> &'static str {
        if self.topic == Replies {
            "Guard replies"
        } else {
            self.topic.details().0
        }
    }

    pub(in crate::ui) fn compare(&self, a: &App) -> Comparison {
        Library::from(a).compare(self)
    }
}

impl App {
    pub(in crate::ui) fn drill_tracking(
        &self,
        topic: Option<Topic>,
        capture: [u8; 32],
        index: usize,
        frame: u32,
    ) -> Option<Tracking> {
        let (slot, q) = if topic.is_some() {
            let slot = self.slots.iter().position(|s| {
                self.facts.get(&s.id).and_then(|f| f.patterns.capture) == Some(capture)
            })?;
            (slot, &self.patterns.query)
        } else {
            (self.selected, &Query::default())
        };
        Library::from(self).baseline(
            q,
            topic,
            Target {
                slot,
                capture,
                index,
                frame,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{HIT, STAND, cohort, fixture, opening};
    use super::*;

    const FIRST: Target = Target {
        slot: 0,
        capture: [0; 32],
        index: 1,
        frame: 2,
    };

    #[test]
    fn saved_baseline_survives_rotation_and_matches_player_perspective_not_seat() {
        let switched = fixture(&[
            (1, 1, 420, 420, STAND, "NmlAtk5A"),
            (1, 2, 380, 420, HIT, "NmlAtk5A"),
            (1, 3, 380, 420, STAND, STAND),
        ]);
        let (mut slots, mut facts) = cohort(vec![
            opening(),
            opening(),
            switched,
            opening(),
            opening(),
            opening(),
            opening(),
            opening(),
        ]);
        slots[1].date = slots[0].date;
        slots[2].chars.reverse();
        slots[2].review.side = 1;
        slots[2].detected_side = Some(1);
        slots[3].version = 42;
        slots[4].review.side = 1;
        slots[4].review.manual_side = true;
        slots[5].detected_side = None;
        slots[6].date = 0;
        facts.get_mut(&slots[7].id).unwrap().patterns.capture = None;
        slots.push(slots[2].clone());
        let batch = batch::Batch::default();
        let lib = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        };
        let mut q = Query::default();
        q.scope = Scope::Matchup;
        let track = lib.baseline(&q, Some(Conversions), FIRST).unwrap();
        let bytes = serde_json::to_vec(&track).unwrap();
        let saved: Tracking = serde_json::from_slice(&bytes).unwrap();
        assert!(track == saved);
        let mut updated = saved.clone();
        updated.baseline.events += 1;
        assert!(updated != saved);
        let mut legacy = serde_json::to_value(&track).unwrap();
        legacy.as_object_mut().unwrap().remove("revision");
        let legacy: Tracking = serde_json::from_value(legacy).unwrap();
        assert!(legacy != saved);
        let stale = lib.compare(&legacy);
        assert!(stale.example.is_none() && stale.later.contains("Move data changed"));
        facts.remove(&slots[0].id);
        slots[1].date = slots[2].date;
        let result = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        }
        .compare(&saved);
        assert!(result.scope.contains("Ky vs Sol") && result.scope.contains("v41"));
        assert!(
            result
                .baseline
                .contains("Follow-ups    2 of 2    Games    2 of 2")
        );
        assert!(
            result
                .later
                .contains("Follow-ups    0 of 1    Games    1 of 1")
        );
        let target = result.example.unwrap();
        assert_eq!(
            (target.slot, target.capture, target.index, target.frame),
            (2, [2; 32], 1, 2)
        );
    }

    #[test]
    fn correcting_a_mirror_side_invalidates_the_old_baseline_even_when_labels_match() {
        let (mut slots, facts) = cohort(vec![opening(), opening()]);
        for s in &mut slots {
            s.chars[1] = "Ky".into();
        }
        let batch = batch::Batch::default();
        let lib = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        };
        let track = lib.baseline(&Query::default(), None, FIRST).unwrap();
        assert!(lib.compare(&track).example.is_some());
        slots[0].review.select_side(1);
        slots[0].review.manual_side = true;
        let result = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        }
        .compare(&track);
        assert!(result.later.contains("side changed"));
        assert!(result.example.is_none());
    }

    #[test]
    fn event_must_be_exact_and_eligible_and_later_windows_cannot_be_inferred() {
        let mut incomplete = opening();
        incomplete.samples.pop();
        let (mut slots, facts) = cohort(vec![opening(), incomplete, opening()]);
        slots[2].date = slots[0].date - 172_800_000;
        let batch = batch::Batch::default();
        let lib = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        };
        let q = Query::default();
        let track = lib.baseline(&q, None, FIRST).unwrap();
        assert!(track.topic == Conversions);
        for target in [
            Target {
                index: 0,
                frame: 1,
                ..FIRST
            },
            Target { frame: 7, ..FIRST },
            Target {
                capture: [1; 32],
                ..FIRST
            },
            Target {
                capture: [1; 32],
                slot: 1,
                ..FIRST
            },
        ] {
            assert!(lib.baseline(&q, None, target).is_none());
        }
        assert!(lib.baseline(&q, Some(Rematches), FIRST).is_none());
        let later = lib.compare(&track);
        assert!(later.later.contains("No matching eligible examples"));
        assert!(later.example.is_none());
        slots[0].date = 0;
        assert!(
            Library {
                slots: &slots,
                facts: &facts,
                batch: &batch
            }
            .baseline(&q, None, FIRST)
            .is_none()
        );
    }

    #[test]
    fn comparison_keeps_source_result_and_set_filters_and_usage_denominators() {
        let (mut slots, mut facts) = cohort((0..5).map(|_| opening()).collect());
        let mut p = Panel::default();
        p.query.scope = Scope::Pinned;
        Field::Score.apply(2, &mut p, &slots);
        Field::Source.apply(1, &mut p, &slots);
        for (i, s) in slots.iter_mut().enumerate() {
            s.review.pinned = i != 3;
            s.review.result = if i == 2 { 2 } else { 1 };
            facts.get_mut(&s.id).unwrap().video = i != 1;
        }
        let batch = batch::Batch::default();
        let lib = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        };
        let track = lib
            .baseline(
                &p.query,
                Some(Moves),
                Target {
                    index: 0,
                    frame: 1,
                    ..FIRST
                },
            )
            .unwrap();
        let c = lib.compare(&track);
        assert!(
            c.scope.contains("Pinned")
                && c.scope.contains("Wins")
                && c.scope.contains("With video")
        );
        assert!(c.baseline.contains("1 of 2 move starts"));
        assert!(c.later.contains("1 of 2 move starts"));
        assert_eq!(c.example.unwrap().slot, 4);
        slots[4].review.pinned = false;
        let c = Library {
            slots: &slots,
            facts: &facts,
            batch: &batch,
        }
        .compare(&track);
        assert!(c.later.contains("No later verified games"));
        assert!(c.example.is_none());
    }
}
