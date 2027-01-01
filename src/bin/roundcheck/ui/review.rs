use super::*;
pub(super) mod advantage;
mod flags;
pub(super) mod guard;
mod move_ref;
mod panel;
mod variants;
pub(super) use move_ref::MoveRef;
pub(super) use panel::paint;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Zoom {
    #[default]
    Match,
    Round,
    Exchange,
    Close,
}
#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Pane {
    #[default]
    Summary,
    Activity,
    Guard,
    Frame,
    Notes,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Back,
    Pin,
    Variants,
    Flags,
    Unresolved(bool),
    OnlyPins,
    Group,
    Expand(usize),
    Zoom(Zoom),
    Pane(Pane),
    Seat(usize),
    Source(usage::Source),
    Reference(MoveRef),
    LoadReference,
    Exchange(u32),
    Loop,
    Markers,
    Offset(i32),
    Reset,
    Next(i32),
}
#[derive(Default)]
pub(super) struct Session {
    pub back: Option<Section>,
    report_from: Option<Section>,
    exchange_from: Option<Section>,
    pub zoom: Zoom,
    pub anchor: usize,
    pub groups: bool,
    expanded: std::collections::HashSet<String>,
    pub only_pins: bool,
    pub looping: Option<(usize, Option<usize>)>,
    pub offset: i32,
    pub markers: Option<usize>,
    pub capture_locked: bool,
    pub source: &'static str,
    pane: Pane,
    variants: bool,
    flags: bool,
    unresolved_only: bool,
    pinned: Option<MoveRef>,
    seat: usize,
    first: usize,
}
fn rematch(a: &Slot, b: &Slot) -> bool {
    a.rival.is_some()
        && a.rival == b.rival
        && a.date > 0
        && b.date > 0
        && a.date.abs_diff(b.date) <= 900_000
        && a.version == b.version
        && [a, b]
            .iter()
            .all(|s| s.detected_side == Some(s.review.side))
}
fn head(slots: &[Slot], mut i: usize) -> usize {
    while i > 0 && rematch(&slots[i - 1], &slots[i]) {
        i -= 1;
    }
    i
}

fn series(slots: &[Slot], i: usize) -> Option<&[Slot]> {
    let tail = slots.get(i..)?;
    if tail.len() < 2 || head(slots, i) != i {
        return None;
    }
    let n = tail
        .windows(2)
        .take_while(|r| rematch(&r[0], &r[1]))
        .count();
    (n > 0).then_some(&tail[..=n])
}

pub(super) fn group_label(a: &App, i: usize) -> Option<String> {
    if !a.review.groups {
        return None;
    }
    let games = series(&a.slots, i)?;
    let mut tally = [0; 4];
    for s in games {
        tally[filters::result(s, a.facts.get(&s.id)).0] += 1;
    }
    let [unknown, wins, losses, draws] = tally;
    let mut label = if a.review.expanded.contains(&games[0].id) {
        format!(
            "▾   {}    {wins}W {losses}L",
            games[0].name.trim_end_matches(".sav")
        )
    } else {
        format!("▸   {} games   {wins}W {losses}L", games.len())
    };
    if draws > 0 {
        label.push_str(&format!(" {draws}D"));
    }
    if unknown > 0 {
        label.push_str(&format!(" {unknown}?"));
    }
    Some(label)
}
impl Session {
    pub fn enter(&mut self, from: Section) {
        self.back = Some(from);
        self.exchange_from = None;
        self.report_from = None;
    }

    pub fn remember_origin(&mut self, previous: Section) {
        if previous == Section::FrameLog || view::parent(previous) != Section::FrameLog {
            self.report_from = Some(previous);
        }
    }

    pub fn reset(&mut self, seat: usize) {
        *self = Self {
            seat,
            back: self.back,
            groups: self.groups,
            expanded: std::mem::take(&mut self.expanded),
            only_pins: self.only_pins,
            ..Default::default()
        };
    }
    pub fn includes(&self, a: &App, i: usize) -> bool {
        let Some(slot) = a.slots.get(i) else {
            return false;
        };
        (!self.only_pins || slot.review.pinned)
            && (!self.groups
                || i == 0
                || !rematch(&a.slots[i - 1], &a.slots[i])
                || self.expanded.contains(&a.slots[head(&a.slots, i)].id))
    }
    fn back_target(&mut self, current: Section) -> Section {
        match current {
            Section::FrameLog => self
                .exchange_from
                .take()
                .or_else(|| self.back.take())
                .unwrap_or(Section::Replays),
            Section::Usage | Section::Moves | Section::Feedback => {
                self.report_from.take().unwrap_or(Section::FrameLog)
            }
            _ => Section::Replays,
        }
    }

    pub fn exchange(&mut self, i: usize, from: Section) {
        self.pinned = None;
        if from != Section::FrameLog {
            if view::parent(from) == Section::FrameLog {
                self.exchange_from = Some(from);
            } else {
                self.enter(from);
            }
        }
        self.anchor = i;
        self.zoom = Zoom::Exchange;
    }
    pub fn bounds(&self, log: &log::Log) -> (usize, usize) {
        let last = log.samples.len().saturating_sub(1);
        let at = self.anchor.min(last);
        if self.zoom == Zoom::Match || last == 0 {
            return (0, last);
        }
        let sample = &log.samples[at];
        let radius = match self.zoom {
            Zoom::Close => 45,
            Zoom::Exchange => 90,
            _ => u32::MAX,
        };
        let keep =
            |s: &log::Sample| s.round == sample.round && s.frame.abs_diff(sample.frame) <= radius;
        let first = log.samples[..at]
            .iter()
            .rposition(|s| !keep(s))
            .map_or(0, |i| i + 1);
        let end = at + log.samples[at + 1..].iter().take_while(|s| keep(s)).count();
        (first, end)
    }
    pub fn follow(&mut self, log: &log::Log, i: usize) {
        let (a, b) = self.bounds(log);
        if !(a..=b).contains(&i) {
            self.anchor = i;
        }
    }
    pub fn choose_player(&mut self, seat: usize) {
        self.pinned = None;
        self.unresolved_only = false;
        self.seat = seat;
        self.first = 0;
    }
    pub fn scroll(&mut self, n: i32) {
        if self.pinned.is_none() {
            self.first = self.first.saturating_add_signed(n as isize)
        }
    }
    pub fn video_time(&self, t: f64) -> f64 {
        (t + f64::from(self.offset) / 60.).max(0.)
    }
}
impl App {
    pub(super) fn review_frame(&self) -> Option<u32> {
        if self.log.is_none() && self.slots.get(self.selected).is_some() {
            Some(self.frame)
        } else {
            self.cursor_frame()
        }
    }
    pub(super) fn review_action(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        use Change::*;
        let r = &mut self.review;
        match change {
            Back => {
                if self.tab == Section::FrameLog && r.variants {
                    r.variants = false;
                    r.first = 0;
                    return Ok(());
                }
                if self.tab == Section::FrameLog && r.close_reference() {
                    return Ok(());
                }
                let tab = r.back_target(self.tab);
                return self.click(hwnd, Action::ReturnTo(tab));
            }
            Expand(i) => {
                let games = series(&self.slots, i)
                    .filter(|_| r.groups)
                    .ok_or("This set changed. Select it again.")?;
                let key = &games[0].id;
                if !r.expanded.remove(key) {
                    r.expanded.insert(key.clone());
                } else if (i + 1..i + games.len()).contains(&self.selected) {
                    self.keep_draft();
                    self.select(i);
                    self.reveal();
                }
            }
            Group | OnlyPins => {
                if change == Group {
                    r.groups = !r.groups;
                    r.only_pins = false;
                    if r.groups {
                        self.filters = Default::default();
                        r.expanded.clear();
                        if self.selected < self.slots.len() {
                            let first = head(&self.slots, self.selected);
                            if first != self.selected {
                                r.expanded.insert(self.slots[first].id.clone());
                            }
                        }
                        self.status =
                            "Select a set score to see each game. ? means the result is unknown."
                                .into();
                    }
                } else {
                    r.only_pins = !r.only_pins;
                    r.groups = false;
                }
                self.refilter()
            }
            Pin => {
                let slot = self
                    .slots
                    .get_mut(self.selected)
                    .ok_or("Select a replay.")?;
                slot.update(|v| v.pinned = !v.pinned)?;
                self.status = if slot.review.pinned {
                    "Pinned for comparison in Trends."
                } else {
                    "Removed from pinned replays."
                }
                .into();
                self.refilter()
            }
            Zoom(z) => {
                r.anchor = self.sample;
                r.zoom = z;
            }
            Pane(p) => {
                if r.close_reference() && p == r.pane {
                    return Ok(());
                }
                r.variants = false;
                r.pane = p;
                r.first = 0
            }
            Seat(i) => r.choose_player(i),
            Unresolved(only) => {
                if r.variants {
                    r.unresolved_only = only;
                    r.first = 0;
                }
            }
            Flags => {
                if r.pane == self::Pane::Frame {
                    r.flags = !r.flags;
                }
            }
            Variants => {
                if r.pane == self::Pane::Activity {
                    r.variants = !r.variants;
                    r.unresolved_only = false;
                    r.first = 0;
                    r.pinned = None;
                }
            }
            Source(s) => {
                r.variants = false;
                r.pinned = None;
                self.meter.source = s;
                r.first = 0
            }
            Reference(target) => {
                let log = self
                    .linked_log()
                    .filter(|_| self.tab == Section::FrameLog)
                    .ok_or("Select a replay with a verified frame log.")?;
                let pin = target
                    .resolve(log, &self.meter, &self.review, self.sample)
                    .ok_or("Select the move again.")?;
                self.review.pinned = Some(pin);
            }
            LoadReference => {
                let target = r.pinned.ok_or("Select a move first.")?;
                if self.tab != Section::FrameLog || target.fighter(self).is_none() {
                    return Err("The capture no longer matches this replay.".into());
                }
                self.reference.matchup(hwnd)?;
                self.status =
                    "Looking up move lists on Dustloop. Only character names are sent.".into();
            }
            Next(n) => r.scroll(n),
            Exchange(i) => {
                let from = self.tab;
                self.click(hwnd, Action::LogJump(i))?;
                self.review.exchange(self.sample, from);
            }
            Markers => {
                r.markers = match r.markers {
                    None => Some(0),
                    Some(0) => Some(1),
                    _ => None,
                };
            }
            Loop => {
                r.looping = match r.looping {
                    None => Some((self.sample, None)),
                    Some((start, None)) if start < self.sample => Some((start, Some(self.sample))),
                    Some((_, None)) => {
                        return Err("Choose a later frame for the end of the loop.".into());
                    }
                    _ => None,
                }
            }
            Offset(_) | Reset => {
                let offset = match change {
                    Offset(d) => (r.offset + d).clamp(-300, 300),
                    _ => 0,
                };
                let capture = self
                    .linked_log()
                    .and_then(|l| l.capture)
                    .ok_or("Select a verified recording.")?;
                self.slots[self.selected].update(|v| v.set_offset(capture, offset))?;
                self.review.offset = offset;
                self.seek_player();
            }
        }
        Ok(())
    }
}
pub(super) fn score_label(cache: &landmarks::Cache, log: &log::Log, seat: usize) -> String {
    if let Some(s) = cache.score {
        return format!("Verified   {}-{}", s[seat], s[1 - seat]);
    }
    let mut wins = [0, 0];
    for &i in &cache.kos {
        if let Some([a, b]) = log.samples[i].hp {
            if a > 0 && b == 0 {
                wins[0] += 1
            } else if b > 0 && a == 0 {
                wins[1] += 1
            }
        }
    }
    if wins == [0, 0] {
        "No verified result".into()
    } else {
        format!("KO count {}-{}   Partial", wins[seat], wins[1 - seat])
    }
}
pub(super) fn highlights(a: &App, c: &mut Canvas, x: i32, w: i32) {
    let Some(log) = a.linked_log() else { return };
    let slot = &a.slots[a.selected];
    let side = slot.review.side;
    let title = if slot.local_side().is_none() {
        format!("P{} HP losses", side + 1)
    } else {
        "Largest HP losses".into()
    };
    c.label(x, 218, w - 217, &title, -18, TEXT);
    c.label(
        x + w - 208,
        220,
        208,
        &score_label(&a.landmarks, log, side),
        -15,
        WARNING,
    );
    c.label(
        x,
        245,
        w,
        &format!(
            "{} missing frames    {} conflicting inputs",
            log.missing, a.landmarks.conflicts.uncertain
        ),
        14,
        DIM,
    );
    let list = feedback::moments(&a.meter.data.health[side].drops);
    if list.is_empty() {
        c.label(
            x,
            301,
            w,
            "No confirmed health drops. Open Review for inputs and state changes.",
            15,
            DIM,
        );
    }
    for (i, &m) in list.iter().take(3).enumerate() {
        let y = 274 + i as i32 * 53;
        let b = [x, y, w, 49];
        if inside(b, c.hover) {
            c.fill(b, HOVER);
        }
        c.fill([x, y + 48, w, 1], LINE);
        let longest = list[0].loss.max(1);
        c.fill(
            [
                x + 10,
                y + 41,
                (80 * u64::from(m.loss) / u64::from(longest)) as i32,
                2,
            ],
            LILAC,
        );
        c.label(x + 10, y + 11, 92, &format!("−{} HP", m.loss), -17, LILAC);
        c.label(
            x + 105,
            y + 11,
            145,
            &format!("R{}    f{}", m.round, m.first),
            15,
            TEXT,
        );
        let near = feedback::nearby(log, &a.meter.data.moves[1 - side], m)
            .unwrap_or_else(|| "Move unknown".into());
        c.label(x + 250, y + 11, w - 392, &near, 15, DIM);
        c.hits.push((b, Action::Review(Change::Exchange(m.index))));
        if let Some(j) = feedback::lead_in(log, m) {
            c.quiet(
                [x + w - 132, y + 7, 82, 34],
                "−30f",
                Action::Review(Change::Exchange(j)),
            )
        }
        c.center([x + w - 48, y, 48, 49], "›", -23, INFO);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_navigation_retains_the_original_view() {
        let mut r = Session::default();
        r.remember_origin(Section::Replays);
        r.remember_origin(Section::Feedback);
        assert!(r.report_from == Some(Section::Replays));
        r.remember_origin(Section::FrameLog);
        r.remember_origin(Section::Usage);
        assert!(r.report_from == Some(Section::FrameLog));
        r.reset(0);
        assert!(r.report_from.is_none());
    }

    #[test]
    fn exchange_returns_through_feedback_without_losing_the_entry_point() {
        use Section::*;
        for origin in [Replays, FrameLog] {
            let mut r = Session {
                back: Some(Practice),
                ..Session::default()
            };
            r.remember_origin(origin);
            r.exchange(15, Feedback);
            r.exchange(16, FrameLog);
            assert!(r.back_target(FrameLog) == Feedback);
            assert!(r.back_target(Feedback) == origin);
            if origin == FrameLog {
                assert!(r.back_target(FrameLog) == Practice);
            }
            r.exchange(17, Usage);
            r.enter(Replays);
            assert!(r.back_target(FrameLog) == Replays);
        }
    }

    #[test]
    fn consecutive_rematches_have_one_header_and_respect_identity() {
        let mut slots = crate::model::preview().unwrap();
        for (i, s) in slots.iter_mut().enumerate() {
            s.date = 1_000_000 + i as u64 * 900_000;
            s.rival = Some(7);
            s.version = 41;
            s.detected_side = Some(s.review.side);
        }
        let n = slots.len();
        assert_eq!(series(&slots, 0).unwrap().len(), n);
        assert!(series(&slots, 1).is_none());
        assert_eq!(head(&slots, n - 1), 0);
        slots[2].rival = None;
        assert_eq!(series(&slots, 0).unwrap().len(), 2);
        slots[1].version = 42;
        assert!(series(&slots, 0).is_none());
        slots[1].version = 41;
        slots[1].date += 1;
        assert!(series(&slots, 0).is_none());
    }
    #[test]
    fn zoom_stops_at_round_reset_and_tracks_an_outside_jump() {
        let mut log = log::Log::default();
        for i in 0..400 {
            log.samples.push(log::Sample {
                round: i / 200 + 1,
                frame: i % 200,
                action: Default::default(),
                masks: [None, None],
                observed: None,
                hp: None,
                seconds: i as f64 / 60.,
            });
        }
        let mut r = Session {
            zoom: Zoom::Close,
            anchor: 191,
            ..Default::default()
        };
        assert_eq!(r.bounds(&log), (146, 199));
        r.follow(&log, 201);
        assert_eq!(r.bounds(&log), (200, 246));
        r.zoom = Zoom::Round;
        assert_eq!(r.bounds(&log), (200, 399));
        r.offset = -60;
        assert_eq!(r.video_time(0.5), 0.);
        r.reset(1);
        assert_eq!(r.seat, 1);
        assert_eq!(r.video_time(2.), 2.);
    }
}
