use super::{Action, App, draw::*, log, timeline::index};

mod background;
mod data;
mod notes;
mod phase;
pub(super) use phase::{block_command, meter};
#[cfg(test)]
mod tests;

const PLAYERS: [u32; 2] = [LIME, LILAC];
const KO: u32 = 0xff8989;
const BURST: u32 = 0x78deff;
const WALL: u32 = 0xffda73;
const SUPER: u32 = 0xffa7e8;
const LOSS: u32 = 0xffaa78;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Ko,
    Burst,
    Wall,
    Super,
    Install,
    Loss(u16),
}

#[derive(Clone, Copy, Debug)]
struct Pin {
    index: usize,
    seat: usize,
    kind: Kind,
}

impl Pin {
    fn style(self) -> (&'static str, u32) {
        match self.kind {
            Kind::Ko => ("KO", KO),
            Kind::Burst => ("B", BURST),
            Kind::Wall => ("W", WALL),
            Kind::Super => ("S", SUPER),
            Kind::Install => ("DI", SUPER),
            Kind::Loss(_) => ("HP", LOSS),
        }
    }

    fn description(self) -> String {
        let player = self.seat + 1;
        match self.kind {
            Kind::Ko => format!("P{player} wins by KO"),
            Kind::Burst => format!("P{player} Burst"),
            Kind::Wall => format!("P{player} Wall Break"),
            Kind::Super => format!("P{player} Super"),
            Kind::Install => format!("P{player} Dragon Install"),
            Kind::Loss(n) => format!("P{player} lost {n} HP"),
        }
    }
}

struct Band {
    samples: [usize; 2],
    frames: Option<[usize; 2]>,
    label: u32,
}

#[derive(Default)]
pub(super) struct Cache {
    background: background::Background,
    pub(super) conflicts: log::review::Conflicts,
    pub(super) kos: Vec<usize>,
    pub(super) score: Option<[u32; 2]>,
    rounds: Vec<Band>,
    shades: Vec<Band>,
    pins: Vec<Pin>,
    moves: [Vec<(usize, Option<String>)>; 2],
}

impl Cache {
    pub(super) fn new(log: &log::Log) -> Self {
        data::build(log)
    }

    pub(super) fn last_move(&self, seat: usize, i: usize) -> &str {
        let moves = &self.moves[seat];
        let end = moves.partition_point(|(start, _)| *start <= i);
        moves[..end]
            .last()
            .and_then(|(_, label)| label.as_deref())
            .unwrap_or("unknown")
    }

    fn pin_at(&self, i: usize) -> Option<Pin> {
        let pos = self.pins.partition_point(|p| p.index < i);
        self.pins.get(pos).copied().filter(|p| p.index == i)
    }
}

struct Axis {
    first: usize,
    markers: Option<usize>,
    area: Box2,
    last: usize,
    replay: bool,
}

impl Axis {
    fn x(&self, i: usize) -> i32 {
        let [x, _, w, _] = self.area;
        x + (i.min(self.last).saturating_sub(self.first) as u64 * (w - 1) as u64
            / (self.last - self.first).max(1) as u64) as i32
    }

    fn span(&self, b: &Band) -> Option<(i32, i32)> {
        let [first, last] = if self.replay { b.frames? } else { b.samples };
        if first > self.last || last < self.first {
            return None;
        }
        let left = self.x(first);
        let right = if last >= self.last {
            self.area[0] + self.area[2]
        } else {
            self.x(last + 1)
        };
        Some((left, (right - left).max(1)))
    }

    fn bands(&self, c: &mut Canvas, cache: &Cache) {
        let [_, y, _, h] = self.area;
        for b in &cache.rounds {
            let Some((x, w)) = self.span(b) else { continue };
            let odd = b.label % 2 == 1;
            if self.replay {
                c.fill([x, y, w, 4], if odd { 0x426576 } else { 0x625780 });
            } else {
                c.fill([x, y, w, h], if odd { 0x142530 } else { 0x231f34 });
                c.fill([x, y, w, 17], if odd { 0x203946 } else { 0x332d4b });
            }
            c.fill([x, y, 1, h], DIM);
        }
        for b in &cache.shades {
            let Some((x, w)) = self.span(b) else { continue };
            let color = if b.label == 0 { 0x385266 } else { 0x663747 };
            if self.replay {
                c.fill([x, y, w, 6], color);
                for at in (x..x + w).step_by(3) {
                    c.fill([at, y + 6, 1, h - 6], color);
                }
            } else {
                c.fill([x, y + 17, w, h - 17], color);
            }
        }
        for b in &cache.rounds {
            let Some((x, w)) = self.span(b) else { continue };
            if w < 24 {
                continue;
            }
            if self.replay {
                c.fill([x, y, 23, 14], LINE);
                c.center([x, y, 23, 14], &format!("R{}", b.label), -11, TEXT);
            } else {
                let name = if w >= 72 {
                    format!("Round {}", b.label)
                } else {
                    format!("R{}", b.label)
                };
                c.center([x, y, w, 17], &name, -12, TEXT);
            }
        }
    }

    fn target(&self, log: &log::Log, pin: Pin) -> Option<(usize, Action)> {
        if self.replay {
            let frame = log.input_frame(log.replay_id.as_deref()?, pin.index)?;
            (frame as usize <= self.last).then_some((frame as usize, Action::Jump(frame)))
        } else {
            Some((pin.index, Action::LogJump(pin.index as u32)))
        }
    }

    fn layout<'a>(
        &'a self,
        log: &'a log::Log,
        cache: &'a Cache,
    ) -> impl Iterator<Item = (Pin, usize, Box2, Action)> + 'a {
        let [x, y, w, _] = self.area;
        let mut free = [x; 2];
        let mut labels = cache
            .rounds
            .iter()
            .filter_map(|b| self.span(b))
            .filter(|&(_, width)| width >= 24)
            .peekable();
        cache.pins.iter().filter_map(move |&pin| {
            if self.markers.is_some_and(|s| s != pin.seat) {
                return None;
            }
            let (target, action) = self.target(log, pin)?;
            if !(self.first..=self.last).contains(&target) {
                return None;
            }
            let at = self.x(target);
            let left = (at - 9).clamp(x, x + w - 19);
            if self.replay {
                while let Some((start, _)) = labels.next_if(|&(start, _)| start < left + 19) {
                    free[0] = free[0].max(start + 24);
                }
            }
            let lane = usize::from(free[0] > left && free[1] < free[0]);
            let left = left.max(free[lane]);
            if left + 19 > x + w || left > at + 9 {
                return None;
            }
            free[lane] = left + 20;
            let top = y + if self.replay { 3 } else { 19 } + lane as i32 * 17;
            Some((pin, target, [left, top, 19, 16], action))
        })
    }

    fn pins(&self, c: &mut Canvas, log: &log::Log, cache: &Cache) -> Option<(Pin, usize)> {
        let mut hovered = None;
        for (pin, target, hit, action) in self.layout(log, cache) {
            let (name, color) = pin.style();
            let over = inside(hit, c.hover);
            if over {
                hovered = Some((pin, target));
            }
            c.fill([self.x(target), hit[1] + 16, 1, 4], color);
            c.fill(hit, if over { TEXT } else { color });
            c.center(hit, name, -11, BG);
            c.hits.push((hit, action));
        }
        hovered
    }
}

fn readout(
    c: &mut Canvas,
    a: &App,
    log: &log::Log,
    [x, y, w, h]: Box2,
    i: usize,
    frame: u32,
    pin: Option<Pin>,
) {
    let s = &log.samples[i];
    let line = h / 2;
    c.fill([x, y, w, h], BG);
    c.center(
        [x + 2, y, 120, line],
        &format!("f{frame}    {:.2} s", s.seconds),
        -13,
        TEXT,
    );
    if let Some(p) = pin {
        c.center(
            [x + 122, y, w - 124, line],
            &p.description(),
            -13,
            p.style().1,
        );
    } else {
        c.center([x + 122, y, w - 124, line], "State and last move", 12, DIM);
    }
    for (seat, color) in PLAYERS.into_iter().enumerate() {
        let hp =
            s.hp.map_or_else(|| "?".into(), |pair| pair[seat].to_string());
        let detail = meter(a, log, seat, i);
        let cue = detail.status(s.frame).map(|p| p.0).or(detail.context);
        let last = a.landmarks.last_move(seat, i);
        let state = cue.as_deref().unwrap_or(&detail.label);
        let mut label = format!("P{}  {hp} HP    {state}", seat + 1);
        if state != last {
            label.push_str("    ");
            label.push_str(last);
        }
        c.center(
            [x + seat as i32 * (w / 2) + 2, y + line, w / 2 - 4, line],
            &label,
            -12,
            color,
        );
    }
}

fn level(s: &log::Sample, seat: usize, tension: bool, height: i32) -> Option<i32> {
    if tension {
        Some(s.observed.as_ref()?.tension_raw[seat].min(10000) as i32 * height / 10000)
    } else {
        Some(i32::from(s.hp?[seat]) * height / 420)
    }
}

fn plot(c: &Canvas, log: &log::Log, [x, y, w, h]: Box2, first: usize, last: usize) {
    for (seat, color) in PLAYERS.into_iter().enumerate() {
        let mut start = 0;
        let mut previous = None;
        for dx in 0..=w {
            let value = (dx < w)
                .then(|| &log.samples[first + index(dx, w, last - first)])
                .and_then(|s| level(s, seat, log.tension_chart, h));
            if previous == value {
                continue;
            }
            if let Some(n) = previous {
                c.fill([x + start, y + h - n - 1, dx - start, 2], color);
                if let Some(next) = value {
                    c.fill([x + dx, y + h - n.max(next), 1, (n - next).abs()], color);
                }
            }
            start = dx;
            previous = value;
        }
    }
}

pub(super) fn chart(a: &App, c: &mut Canvas, log: &log::Log, [x, y, w, h]: Box2) {
    if log.samples.is_empty() || w < 80 || h < 145 {
        return;
    }
    let (first, last) = a.review.bounds(log);
    let cache = &a.landmarks;
    let left = x;
    let width = w;
    let has_notes = a.linked_log().is_some() && !a.slots[a.selected].review.notes.is_empty();
    let h = if has_notes { h - notes::HEIGHT } else { h };
    let area = [x, y, w, h];
    let axis = Axis {
        markers: a.review.markers,
        area,
        first,
        last,
        replay: false,
    };
    cache.background.paint(a, c, log, &axis);
    let bottom = y + h - 49;
    let top = y + 57;
    let height = bottom - top;
    loop_markers(a, c, &axis);
    let selected = a.sample.min(last);
    c.fill([axis.x(selected), y + 17, 1, h - 17], TEXT);
    c.hits.push((area, Action::Seek));
    let hovered = axis.pins(c, log, cache);
    if has_notes {
        notes::paint(a, c, &axis, y + h, Some(log));
    }
    let hover = inside(area, c.hover) && a.drag.is_none();
    let i = if hover {
        hovered.map_or_else(
            || first + index(c.hover.0 - left, width, last - first),
            |(_, i)| i,
        )
    } else {
        selected
    };
    if hover {
        let at = if hovered.is_some() {
            axis.x(i)
        } else {
            c.hover.0
        };
        c.fill([at, top - 4, 1, height + 8], TEXT);
        if (top..=bottom).contains(&c.hover.1) {
            c.fill([left, c.hover.1, width, 1], DIM);
        }
        for (seat, color) in PLAYERS.into_iter().enumerate() {
            if let Some(n) = level(&log.samples[i], seat, log.tension_chart, height) {
                c.fill([at - 3, bottom - n - 3, 7, 7], BG);
                c.fill([at - 2, bottom - n - 2, 5, 5], color);
            }
        }
    }
    if !hover {
        return;
    }
    let pin = hovered.filter(|_| hover).map(|p| p.0).or_else(|| {
        cache
            .pin_at(i)
            .filter(|p| axis.markers.is_none_or(|s| p.seat == s))
    });
    readout(
        c,
        a,
        log,
        [left, y - 82, width, 42],
        i,
        log.samples[i].frame,
        pin,
    );
}

fn rails(a: &App, c: &mut Canvas, log: &log::Log, axis: &Axis, y: i32) {
    let [x, _, w, _] = axis.area;
    for (seat, color) in PLAYERS.into_iter().enumerate() {
        let top = y + seat as i32 * 21;
        let mut start = axis.first;
        for i in axis.first + 1..=axis.last + 1 {
            if i <= axis.last
                && log.samples[i].action[seat] == log.samples[start].action[seat]
                && log.samples[i].round == log.samples[start].round
                && data::adjacent(&log.samples[i - 1], &log.samples[i])
            {
                continue;
            }
            let left = axis.x(start);
            let width = if i > axis.last { x + w } else { axis.x(i) } - left;
            if width > 0 {
                c.fill(
                    [left, top, width, 19],
                    if seat == 0 { 0x163b40 } else { 0x412936 },
                );
                c.fill([left, top, 1, 18], color);
                let zoomed = axis.last - axis.first < 500;
                let reaction = phase::reaction_color(&log.samples[start].action[seat]);
                if let Some(tint) = reaction
                    && log::usage::consistent_action(&log.samples, seat, start)
                {
                    c.fill([left, top, width, 3], tint);
                }
                if zoomed || width > 29 {
                    let detail = meter(a, log, seat, start);
                    if zoomed {
                        detail.paint_estimate(c, log, axis, start..i, seat, top);
                    }
                    if width > 29 {
                        c.label(left + 3, top, width - 4, &detail.rail(), 12, color);
                    }
                }
            }
            start = i;
        }
        let mut previous = None;
        for i in axis.first..=axis.last {
            let s = &log.samples[i];
            let pos = axis.x(i);
            if s.masks[seat] != previous && s.masks[seat].is_some() {
                c.fill([pos, top + 16, 3, 3], color);
            }
            if i > axis.first && s.frame > log.samples[i - 1].frame.saturating_add(1) {
                c.fill([pos, top, 2, 18], WARNING);
            }
            previous = s.masks[seat];
        }
    }
}

pub(super) fn input_notes(a: &App, c: &mut Canvas, left: i32, width: i32, top: i32) {
    let axis = Axis {
        area: [left, top, width, notes::HEIGHT],
        markers: None,
        first: 0,
        last: a.last_frame() as usize,
        replay: true,
    };
    notes::paint(a, c, &axis, top, None);
}

fn loop_markers(a: &App, c: &Canvas, axis: &Axis) {
    if let Some((start, end)) = a.review.looping {
        for i in [Some(start), end]
            .into_iter()
            .flatten()
            .filter(|i| (axis.first..=axis.last).contains(i))
        {
            c.fill([axis.x(i), axis.area[1], 2, axis.area[3]], INFO);
        }
    }
}
pub(super) fn timeline(a: &App, c: &mut Canvas, rect: Box2) {
    let Some(log) = a.linked_log() else { return };
    let Some(id) = log.replay_id.as_deref() else {
        return;
    };
    let [x, y, w, h] = rect;
    if w < 40 || h < 40 {
        return;
    }
    let cache = &a.landmarks;
    let axis = Axis {
        markers: a.review.markers,
        area: rect,
        first: 0,
        last: a.last_frame() as usize,
        replay: true,
    };
    axis.bands(c, cache);
    let hovered = axis.pins(c, log, cache);
    if !inside(rect, c.hover) || a.drag.is_some() {
        return;
    }
    let target = hovered.map_or_else(|| index(c.hover.0 - x, w, axis.last), |(_, f)| f) as u32;
    let at = if hovered.is_some() {
        axis.x(target as usize)
    } else {
        c.hover.0
    };
    if let Some((pin, _)) = hovered {
        let (_, color) = pin.style();
        c.fill([at, y + h - 4, 1, 4], color);
    } else {
        c.fill([at, y, 1, h], TEXT);
    }
    let width = (w / 2 - 8).min(415);
    let left = if at < x + w / 2 { x + w - width } else { x };
    let tip = [left, y, width, h];
    if let Some(i) = hovered
        .map(|(pin, _)| pin.index)
        .or_else(|| log.clock_sample(id, target, a.sample))
    {
        readout(
            c,
            a,
            log,
            tip,
            i,
            target,
            hovered.map(|p| p.0).or_else(|| cache.pin_at(i)),
        );
    } else {
        c.fill(tip, BG);
        c.center(tip, &format!("f{target}    No sample"), 13, DIM);
    }
}
