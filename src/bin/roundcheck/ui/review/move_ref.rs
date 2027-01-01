use super::*;
use crate::moves::{Book, Move};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) struct MoveRef {
    pub capture: [u8; 32],
    pub seat: usize,
    pub index: u32,
}

pub(super) fn row_bounds(x: i32, y: i32, reference: bool) -> (Box2, Box2) {
    (
        [x, y, if reference { 258 } else { 320 }, 30],
        [x + 260, y + 1, 60, 26],
    )
}

impl Session {
    pub(super) fn close_reference(&mut self) -> bool {
        self.pinned.take().is_some()
    }
}

pub(super) fn seat_name(log: &log::Log, chars: &[String; 2], seat: usize) -> Option<&'static str> {
    let name = crate::roster::packed(usize::from(*log.characters?.get(seat)?))?;
    (chars[seat] == name).then_some(name)
}

impl MoveRef {
    pub(super) fn frame(log: &log::Log, seat: usize, index: usize) -> Option<Self> {
        let capture = log.capture?;
        let sample = log.samples.get(index)?;
        let action = sample.action.get(seat)?;
        log::moves::label(log.characters.map(|ids| ids[seat]), action)?;
        if !log::usage::consistent_action(&log.samples, seat, index) {
            return None;
        }
        // Keep the hit target stable while playback advances through this move.
        let start = log.samples[..=index]
            .windows(2)
            .rposition(|pair| {
                let (prev, next) = (&pair[0], &pair[1]);
                let adjacent = if prev.observed.is_none() && next.observed.is_none() {
                    next.frame.checked_sub(prev.frame) == Some(1)
                } else {
                    log::review::adjacent(prev, next)
                };
                !adjacent || prev.round != sample.round || prev.action[seat] != *action
            })
            .map_or(0, |i| i + 1);
        Some(Self {
            capture,
            seat,
            index: start as u32,
        })
    }

    fn matches(self, log: &log::Log) -> bool {
        log.capture == Some(self.capture)
            && self.seat < 2
            && log.samples.get(self.index as usize).is_some()
    }

    fn log(self, a: &App) -> Option<&log::Log> {
        a.linked_log().filter(|log| self.matches(log))
    }

    pub(super) fn fighter(self, a: &App) -> Option<&str> {
        seat_name(self.log(a)?, &a.slots[a.selected].chars, self.seat)
    }

    pub(super) fn resolve(
        self,
        log: &log::Log,
        meter: &usage::Meter,
        review: &Session,
        sample: usize,
    ) -> Option<Self> {
        if !self.matches(log) || review.pinned.is_some() {
            return None;
        }
        match review.pane {
            Pane::Activity
                if meter.source == usage::Source::Observed && review.seat == self.seat =>
            {
                let row = meter.data.moves[self.seat]
                    .rows
                    .iter()
                    .find(|row| row.indices.first() == Some(&self.index))?;
                let current = Self::frame(log, self.seat, sample)
                    .filter(|t| row.indices.binary_search(&t.index).is_ok());
                Some(current.unwrap_or(self))
            }
            Pane::Guard if self.seat != review.seat => {
                let exit = advantage::find(&meter.guards[review.seat], self.index as usize)?;
                (advantage::target(log, exit, self.seat) == Some(self)).then_some(self)
            }
            Pane::Frame if Self::frame(log, self.seat, sample) == Some(self) => Some(Self {
                index: sample as u32,
                ..self
            }),
            _ => None,
        }
    }

    pub(super) fn button(self, c: &mut Canvas, b: Box2, label: &str) {
        let action = Action::Review(Change::Reference(self));
        let over = inside(b, c.hover);
        if over {
            c.fill(b, HOVER);
        }
        c.center(b, "Data ›", -13, if over { TEXT } else { INFO });
        c.commands.push((
            format!("Move data    P{}    {label}", self.seat + 1),
            action,
            false,
        ));
        c.hits.push((b, action));
    }

    pub(super) fn paint(self, a: &App, c: &mut Canvas, x: i32, bottom: i32) -> bool {
        let Some(log) = self.log(a) else { return false };
        let back = match a.review.pane {
            Pane::Activity => "Back to Activity",
            Pane::Frame => "Back to Frame",
            Pane::Guard => "Back to Guard",
            _ => return false,
        };
        let i = self.index as usize;
        let seat = self.seat;
        let player = seat + 1;
        let fighter = self.fighter(a);
        let round = log::review::round(log, i);
        let frame = log.samples[i].frame;
        let color = if seat == 0 { LIME } else { LILAC };
        c.button(
            [x + 194, 155, 126, 31],
            back,
            Action::Review(Change::Back),
            false,
        );
        c.label(
            x,
            158,
            188,
            &format!("P{player}  {}  R{round}  f{frame}", fighter.unwrap_or("?")),
            -15,
            color,
        );

        if fighter.is_none() {
            c.label(x, 193, 320, "Move reference unavailable", -18, TEXT);
            c.label(x, 224, 320, "Character could not be verified.", 15, WARNING);
            return true;
        }
        if a.review.pane == Pane::Guard {
            return advantage::detail(a, log, self, c, x);
        }
        let detail = landmarks::meter(a, log, seat, i);
        let book = a.reference.book(seat);
        let row = lookup(book, &detail.label, detail.has_reference);
        let title = match row {
            Ok(m) if !m.name.is_empty() => format!("{}    {}", m.input, m.name),
            _ => detail.label,
        };
        c.label(x, 193, 320, &title, -19, TEXT);
        let version = a.slots[a.selected].version;
        let patch = if version > 0 {
            format!("Replay v{version}")
        } else {
            "Replay patch unknown".into()
        };
        c.label(
            x,
            224,
            320,
            &format!("{patch}    {}", freshness(book)),
            14,
            DIM,
        );
        match row {
            Ok(m) => {
                c.label(
                    x,
                    247,
                    320,
                    "Reference patch may differ from this replay.",
                    14,
                    WARNING,
                );
                let pitch = ((bottom - 277) / 5).clamp(28, 38);
                for (j, (key, value)) in fields(m).into_iter().enumerate() {
                    let y = 277 + j as i32 * pitch;
                    c.fill([x, y, 320, 1], LINE);
                    c.label(x + 4, y + (pitch - 23) / 2, 94, key, 15, DIM);
                    c.label(x + 104, y + (pitch - 24) / 2, 212, value, -16, TEXT);
                }
            }
            Err(reason) => {
                c.label(x, 267, 320, reason, -15, WARNING);
                if book.is_none()
                    && let Some(label) = a.reference.lookup_label()
                {
                    if label == "Loading…" {
                        c.label(x, 306, 320, label, 15, DIM);
                    } else {
                        c.button(
                            [x, 306, 192, 34],
                            "Load matchup data",
                            Action::Review(Change::LoadReference),
                            false,
                        );
                    }
                } else if let Some(context) = detail.context {
                    c.label(x, 294, 320, &context, 14, DIM);
                }
            }
        }
        true
    }
}

pub(super) fn freshness(book: Option<&Book>) -> &'static str {
    match book {
        None => "No reference loaded",
        Some(b) if b.expired => "Dustloop (stale cache)",
        Some(b) if b.cached => "Dustloop (cached)",
        Some(_) => "Dustloop (current)",
    }
}

fn lookup<'a>(
    book: Option<&'a Book>,
    label: &str,
    confirmed: bool,
) -> Result<&'a Move, &'static str> {
    let rows = &book.ok_or("Move list unavailable.")?.rows;
    let command = label.split("  ").next().unwrap_or_default();
    let Some(row) = brief::unique(rows, label) else {
        return Err(if rows.iter().any(|m| m.input == command) {
            "Multiple variants match this command."
        } else {
            "No matching command in this move list."
        });
    };
    if !confirmed || command.is_empty() {
        return Err("Move variant could not be verified.");
    }
    Ok(row)
}

fn fields(m: &Move) -> [(&'static str, &str); 5] {
    [
        ("Startup", &m.startup),
        ("Active", &m.active),
        ("Recovery", &m.recovery),
        ("On block", &m.on_block),
        ("Damage", &m.damage),
    ]
    .map(|(key, value)| {
        (
            key,
            if value.trim().is_empty() {
                "Unknown"
            } else {
                value.as_str()
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed() -> log::Log {
        let states = [
            "Stand", "NmlAtk5B", "NmlAtk5B", "Stand", "NmlAtk5B", "NmlAtk5B",
        ];
        log::Log {
            capture: Some([3; 32]),
            characters: Some([1, 1]),
            samples: states
                .into_iter()
                .enumerate()
                .map(|(i, name)| log::Sample {
                    frame: i as u32,
                    round: 1,
                    action: ["NmlAtk5A".into(), name.into()],
                    masks: [None; 2],
                    observed: None,
                    hp: None,
                    seconds: i as f64 / 60.,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn activity_separates_next_occurrence_from_inspecting_the_current_move() {
        let log = observed();
        let meter = usage::Meter::new(&log);
        let frames = &meter.data.moves[1].rows[0].indices;
        let mut r = Session {
            pane: Pane::Activity,
            seat: 1,
            first: 7,
            anchor: 3,
            zoom: Zoom::Exchange,
            back: Some(Section::Patterns),
            looping: Some((1, Some(5))),
            offset: -9,
            ..Default::default()
        };
        let button = MoveRef {
            capture: [3; 32],
            seat: 1,
            index: frames[0],
        };
        assert_eq!(usage::jump_frame(frames, 4), 1);
        assert_eq!(button.resolve(&log, &meter, &r, 0).unwrap().index, 1);
        r.pinned = button.resolve(&log, &meter, &r, 5);
        assert_eq!(r.pinned.unwrap().index, 4);
        r.scroll(-3);
        assert!(r.close_reference());
        assert!(!r.close_reference());
        assert!(r.pane == Pane::Activity && r.back == Some(Section::Patterns));
        assert!(r.zoom == Zoom::Exchange);
        assert_eq!((r.seat, r.first, r.anchor, r.offset), (1, 7, 3, -9));
        assert_eq!(r.looping, Some((1, Some(5))));
    }

    #[test]
    fn targets_reject_other_captures_sources_seats_and_unidentified_states() {
        let mut log = observed();
        let mut meter = usage::Meter::new(&log);
        let mut r = Session {
            pane: Pane::Activity,
            ..Default::default()
        };
        let target = MoveRef::frame(&log, 1, 1).unwrap();
        assert!(target.resolve(&log, &meter, &r, 1).is_none());
        r.seat = 1;
        meter.source = usage::Source::Actions;
        assert!(target.resolve(&log, &meter, &r, 1).is_none());
        r.pane = Pane::Frame;
        assert!(MoveRef::frame(&log, 1, 0).is_none());
        assert!(MoveRef::frame(&log, 1, 2) == Some(target));
        let pin = target.resolve(&log, &meter, &r, 2).unwrap();
        assert_eq!((pin.seat, pin.index), (1, 2));
        assert!(target.resolve(&log, &meter, &r, 4).is_none());
        r.pinned = Some(pin);
        r.follow(&log, 5);
        assert!(r.pinned == Some(pin));
        r.reset(0);
        assert!(r.pinned.is_none());
        r.pane = Pane::Frame;
        log.capture = Some([4; 32]);
        assert!(!pin.matches(&log));
        assert!(target.resolve(&log, &meter, &r, 1).is_none());
        log.capture = None;
        assert!(MoveRef::frame(&log, 1, 1).is_none());
        log.capture = Some([3; 32]);
        log.samples[2].frame = 7;
        assert_eq!(MoveRef::frame(&log, 1, 2).unwrap().index, 2);
        assert!(target.resolve(&log, &meter, &r, 2).is_none());
        log.samples[2].frame = 1;
        log.samples[2].action[1] = "Stand".into();
        assert!(MoveRef::frame(&log, 1, 1).is_none());
    }

    #[test]
    fn player_identity_requires_the_same_roster_entry_on_the_selected_seat() {
        let mut log = observed();
        let chars = ["Ky".to_string(), "Ky".to_string()];
        assert_eq!(seat_name(&log, &chars, 1), Some("Ky"));
        log.characters = Some([1, 5]);
        assert_eq!(seat_name(&log, &chars, 1), None);
        assert_eq!(seat_name(&log, &chars, 0), Some("Ky"));
        log.characters = None;
        assert_eq!(seat_name(&log, &chars, 0), None);
    }

    #[test]
    fn reference_keeps_raw_values_and_withholds_unconfirmed_or_duplicate_variants() {
        let row = || Move {
            input: "236K".into(),
            name: "Example".into(),
            startup: "6+2".into(),
            active: "3(4)2".into(),
            recovery: String::new(),
            on_block: "-7/-4".into(),
            damage: "24, 28".into(),
        };
        let mut book = Book {
            rows: vec![row()],
            cached: false,
            expired: false,
        };
        let label = "236K  Example";
        assert_eq!(freshness(Some(&book)), "Dustloop (current)");
        assert_eq!(
            fields(lookup(Some(&book), label, true).unwrap()),
            [
                ("Startup", "6+2"),
                ("Active", "3(4)2"),
                ("Recovery", "Unknown"),
                ("On block", "-7/-4"),
                ("Damage", "24, 28"),
            ]
        );
        assert!(lookup(None, label, true).is_err());
        assert!(lookup(Some(&book), label, false).is_err());
        assert!(lookup(Some(&book), "236P", true).is_err());
        book.cached = true;
        assert_eq!(freshness(Some(&book)), "Dustloop (cached)");
        book.expired = true;
        assert_eq!(freshness(Some(&book)), "Dustloop (stale cache)");
        book.rows.push(row());
        assert!(lookup(Some(&book), label, true).is_err());
    }

    #[test]
    fn reference_hit_area_is_separate_and_other_activity_rows_keep_full_width() {
        let x = 940 - 342;
        let (jump, button) = row_bounds(x, 255, true);
        assert!(inside(jump, (x + 202, 270)));
        assert!(inside(button, (x + 270, 270)));
        assert!(jump[0] + jump[2] <= button[0]);
        assert!(button[0] + button[2] <= x + 320);
        assert!(button[1] + button[3] < 255 + 31);
        assert_eq!(row_bounds(x, 255, false).0, [x, 255, 320, 30]);
    }
}
