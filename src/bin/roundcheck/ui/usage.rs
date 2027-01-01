use super::*;
use crate::matching::{Usage, UsageRow};
use serde_json::{Value, json};

mod heading;

const ROW_TOP: i32 = 252;
const PITCH: i32 = 50;

#[derive(Default, Clone, Copy)]
pub(super) struct Page {
    first: usize,
    visible: usize,
    len: usize,
}

impl Page {
    fn resize(&mut self, height: i32, len: usize) {
        self.visible = ((height - 96 - ROW_TOP) / PITCH).max(1) as usize;
        self.len = len;
        self.scroll(0);
    }

    pub fn scroll(&mut self, delta: i32) {
        self.first = self
            .first
            .saturating_add_signed(delta as isize)
            .min(self.len.saturating_sub(self.visible));
    }

    fn end(&self) -> usize {
        (self.first + self.visible).min(self.len)
    }

    fn scrollbar(&self, c: &Canvas, x: i32) {
        if self.len <= self.visible {
            return;
        }
        let h = self.visible as i32 * PITCH;
        let thumb = (h * self.visible as i32 / self.len as i32).max(5);
        let dy = (h - thumb) * self.first as i32 / (self.len - self.visible) as i32;
        c.fill([x, ROW_TOP + dy, 3, thumb], DIM);
    }
}

pub(super) fn player<'a>(app: &'a App, slot: &Slot, seat: usize) -> &'a Usage {
    app.reference.usage(seat, &app.runs[seat], |frame| {
        app.log
            .as_ref()
            .and_then(|log| log.facing(&slot.id, seat, frame))
    })
}

pub(super) fn export(app: &App) -> Outcome<String> {
    if app.meter.source != Source::Replay {
        let log = app.log.as_ref().ok_or("Open a frame log first.")?;
        let indices = if log.samples.is_empty() {
            "zero-based input frames"
        } else {
            "zero-based frame log sample indices"
        };
        return files::export(
            &json!({"basis":"Recorded state changes, attack button edges and HP losses", "indices":indices, "usage":&app.meter.data}),
            "log-usage",
        );
    }
    let slot = app
        .slots
        .get(app.selected)
        .ok_or("Select a replay first.")?;
    if let Some(error) = &app.input_error {
        return Err(error.clone());
    }
    let data = report(slot, [player(app, slot, 0), player(app, slot, 1)]);
    files::export(&data, "usage")
}

fn report(slot: &Slot, players: [&Usage; 2]) -> Value {
    let mut report = slot.export();
    report["usage"] = json!({
        "basis": "Replay input attempts. Each frame with new attack buttons counts once. Execution is unconfirmed.",
        "players": players
    });
    report
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Source {
    #[default]
    Replay,
    Observed,
    Actions,
    Buttons,
    Health,
}

#[derive(Default)]
pub(super) struct Meter {
    pub(super) source: Source,
    pub(super) data: log::usage::Summary,
    pub(super) followups: Vec<log::followups::FollowUp>,
    pub(super) guards: [log::guard::History; 2],
    pub(super) variants: [Vec<log::moves::evidence::Trace>; 2],
    stream_frame: Option<u32>,
    pub(super) ranked_drops: [Vec<usize>; 2],
}

impl Meter {
    pub fn new(log: &log::Log) -> Self {
        let data = log::usage::analyze(log);
        let source = if data.moves.iter().any(|m| m.total > 0) {
            Source::Observed
        } else if log.replay_id.is_some() {
            Source::Replay
        } else if data.actions.iter().any(|m| m.available) {
            Source::Actions
        } else {
            Source::Buttons
        };
        let ranked_drops = data.health.each_ref().map(|h| {
            let mut ranks: Vec<_> = (0..h.drops.len()).collect();
            ranks.sort_unstable_by_key(|&i| (std::cmp::Reverse(h.drops[i].amount), i));
            ranks
        });
        Self {
            source,
            followups: log::followups::analyze(log),
            guards: log::guard::analyze(log, &data.health),
            variants: [0, 1].map(|p| log::moves::evidence::timeline(log, p, &data.actions[p])),
            data,
            ranked_drops,
            stream_frame: None,
        }
    }
}

impl App {
    pub(super) fn choose_usage(&mut self, source: Source) {
        if source != self.meter.source {
            self.reference.pages = Default::default();
            self.meter.source = source;
        }
        self.tab = Section::Usage;
    }
    pub(super) fn jump_log(&mut self, index: u32) -> Outcome<()> {
        let log = self.log.as_ref().ok_or("Open a frame log first.")?;
        if log.samples.is_empty() && log.stream.is_some() {
            self.meter.stream_frame = Some(index);
            self.status = format!("Input stream frame {index}    No corresponding frame samples");
        } else {
            log.samples
                .get(index as usize)
                .ok_or("Sample unavailable.")?;
            self.sample = index as usize;
            self.tab = Section::FrameLog;
        }
        Ok(())
    }
}

pub(super) enum Rows<'a> {
    Replay(&'a Usage),
    Log(&'a log::usage::Meter),
    Health(&'a log::health::Health, &'a [usize]),
}
impl Rows<'_> {
    pub(super) fn row(&self, i: usize) -> (String, &[u32], bool, usize) {
        match self {
            Self::Replay(data) => {
                let row = &data.rows[i];
                let unmatched = data.attack_presses > data.unmatched && row.buttons.is_some();
                (
                    row_label(row, unmatched),
                    &row.frames,
                    unmatched,
                    row.frames.len(),
                )
            }
            Self::Log(data) => {
                let row = &data.rows[i];
                (row.label.clone(), &row.indices, false, row.indices.len())
            }
            Self::Health(data, order) => {
                let event = &data.drops[order[i]];
                (
                    format!("Round {}    Frame {}", event.round, event.frame),
                    std::slice::from_ref(&event.index),
                    false,
                    usize::from(event.amount),
                )
            }
        }
    }
}

pub(super) fn paint(app: &mut App, c: &mut Canvas) {
    if !heading::paint(app, c) {
        return;
    }
    let source = app.meter.source;
    let slot = app.slots.get(app.selected);
    let log = app.log.as_ref().filter(|_| source != Source::Replay);
    let local = slot
        .filter(|_| log.is_none() || app.linked_log().is_some())
        .and_then(Slot::local_side);
    c.fill([c.w / 2, 164, 1, c.h - 260], LINE);
    let w = (c.w - 68) / 2;
    let mut detail = None;
    for (seat, color) in [LIME, LILAC].into_iter().enumerate() {
        let x = 26 + seat as i32 * (w + 16);
        let mut page = app.reference.pages[seat];
        let heading = |name: &str| {
            let you = if local == Some(seat) { "   (You)" } else { "" };
            format!("P{}    {name}{you}", seat + 1)
        };
        if let Some(log) = log {
            let title = log
                .characters
                .and_then(|pair| crate::roster::packed(usize::from(pair[seat])))
                .map_or_else(|| format!("Player {}", seat + 1), heading);
            c.label(
                x + 16,
                if source == Source::Health { 166 } else { 182 },
                w - 170,
                &title,
                -19,
                color,
            );
        }
        let (data, total, len, unit, heading, empty) = if source == Source::Health {
            let health = &app.meter.data.health[seat];
            let order = &app.meter.ranked_drops[seat];
            c.label(
                x + 16,
                195,
                w - 170,
                &format!("{} observed drops", order.len()),
                13,
                DIM,
            );
            let empty = if health.available {
                "No recorded HP loss."
            } else {
                "No usable health readings."
            };
            (
                Rows::Health(health, order),
                health.lost as usize,
                order.len(),
                "HP lost",
                "When",
                empty,
            )
        } else if log.is_some() {
            let (data, unit, heading) = match source {
                Source::Observed => (&app.meter.data.moves[seat], "moves", "Observed move"),
                Source::Actions => (&app.meter.data.actions[seat], "states", "Recorded state"),
                _ => (&app.meter.data.buttons[seat], "presses", "New buttons"),
            };
            let empty = if source == Source::Observed {
                "No recognized move names. Check States or Attempts."
            } else if !data.available {
                "No usable readings for this player."
            } else if source == Source::Actions {
                "No recorded state changes."
            } else {
                "No recorded presses."
            };
            (
                Rows::Log(data),
                data.total,
                data.rows.len(),
                unit,
                heading,
                empty,
            )
        } else {
            let Some(slot) = slot else { return };
            let data = player(app, slot, seat);
            let name = &slot.chars[seat];
            app.portraits.draw(c, name, x + 14, 169, 48, color);
            c.label(x + 75, 166, w - 219, &heading(name), -19, color);
            let summary = if data.has_reference {
                format!(
                    "{} matched    {} unmatched    {} with facing",
                    data.attack_presses - data.unmatched,
                    data.unmatched,
                    data.known_facing
                )
            } else if let Some(id) = crate::roster::id(name) {
                if app.reference.lookup_label() == Some("Loading…") {
                    "Loading Dustloop moves…".into()
                } else {
                    c.button(
                        [x + w - 222, 193, 206, 27],
                        &format!("Load {name} moves"),
                        Action::Moves(id, false),
                        false,
                    );
                    "Buttons only".into()
                }
            } else {
                "Buttons only    No move list for this character.".into()
            };
            c.label(x + 75, 195, w - 86, &summary, 13, DIM);
            let empty = if app.runs[seat].is_empty() {
                "No recorded inputs for this player."
            } else {
                "No attack buttons pressed."
            };
            (
                Rows::Replay(data),
                data.attack_presses,
                data.rows.len(),
                "presses",
                if data.attack_presses > data.unmatched {
                    "Command and move"
                } else {
                    "New buttons"
                },
                empty,
            )
        };
        let unit = match (total, unit) {
            (1, "presses") => "press",
            (1, "states") => "state",
            (1, "moves") => "move",
            _ => unit,
        };
        c.center(
            [
                x + w - 143,
                if source == Source::Replay { 166 } else { 182 },
                134,
                27,
            ],
            &format!("{total} {unit}"),
            -16,
            TEXT,
        );
        page.resize(c.h, len);
        c.fill([x + 14, 225, w - 28, 1], LINE);
        c.center([x + 8, 226, 36, 25], "#", -12, DIM);
        let heading = if len > page.visible {
            format!("{heading}    {} to {} of {len}", page.first + 1, page.end())
        } else {
            heading.to_owned()
        };
        c.label(x + 48, 229, w - 180, &heading, -13, DIM);
        c.center(
            [x + w - 128, 226, 54, 25],
            if source == Source::Health {
                "HP"
            } else {
                "Count"
            },
            -12,
            DIM,
        );
        c.center([x + w - 74, 226, 64, 25], "Share", -12, DIM);
        if len == 0 {
            c.center([x, ROW_TOP + 26, w, 44], empty, 16, DIM);
        }
        for rank in page.first..page.end() {
            let y = ROW_TOP + (rank - page.first) as i32 * PITCH;
            let (label, frames, unmatched, count) = data.row(rank);
            let percent = 100.0 * count as f64 / total as f64;
            let area = [x + 7, y, w - 14, PITCH - 1];
            let current = match log {
                None => app.frame,
                Some(log) if log.samples.is_empty() => app.meter.stream_frame.unwrap_or(u32::MAX),
                Some(_) => app.sample as u32,
            };
            let target = jump_frame(frames, current);
            if inside(area, c.hover) {
                c.fill(area, ACTIVE);
                detail = Some(match log.and_then(|l| l.samples.get(target as usize)) {
                    Some(_) if source == Source::Health => format!("{label}    {count} HP lost"),
                    Some(s) if source == Source::Actions => {
                        let character = app.meter.data.characters.map(|pair| pair[seat]);
                        let name = log::moves::label(character, &label).or_else(|| {
                            log::moves::hint(character, &label)
                                .map(|name| format!("Possible {name}    Unconfirmed"))
                                .or_else(|| {
                                    log::moves::context(character, &label).map(str::to_owned)
                                })
                        });
                        format!(
                            "Round {}    Frame {}    {label}    {}",
                            s.round,
                            s.frame,
                            name.unwrap_or_default()
                        )
                    }
                    Some(s) if source == Source::Observed && app.linked_log().is_some() => {
                        match app
                            .reference
                            .rows(seat)
                            .and_then(|rows| brief::frame_data(rows, &label))
                        {
                            Some(data) => {
                                format!("Frame {}    {label}    Dustloop    {data}", s.frame)
                            }
                            None => format!("Round {}    Frame {}    {label}", s.round, s.frame),
                        }
                    }
                    Some(s) => format!("Round {}    Frame {}    {label}", s.round, s.frame),
                    None => format!("Frame {target}      {label}"),
                });
            }
            c.hits.push((
                area,
                if log.is_some() {
                    Action::LogJump(target)
                } else {
                    Action::Jump(target)
                },
            ));
            let number = if unmatched {
                "?".to_string()
            } else {
                (rank + 1).to_string()
            };
            c.center([x + 8, y, 36, 31], &number, -14, DIM);
            c.label(
                x + 48,
                y + 4,
                w - 180,
                &label,
                -15,
                if unmatched { DIM } else { TEXT },
            );
            c.center([x + w - 128, y, 54, 31], &count.to_string(), -16, TEXT);
            c.center(
                [x + w - 74, y, 64, 31],
                &format!("{percent:.1}%"),
                14,
                color,
            );
            let span = w - 64;
            let width = (percent * f64::from(span) / 100.).round() as i32;
            c.fill([x + 48, y + 34, span, 2], LINE);
            c.fill(
                [x + 48, y + 33, width.max(1), 4],
                if unmatched { DIM } else { color },
            );
        }
        page.scrollbar(c, x + w - 4);
        app.reference.pages[seat] = page;
    }
    if let Some(detail) = detail {
        c.label(27, c.h - 74, c.w - 54, &detail, 14, INFO);
    } else if let Some(log) = log {
        let note = if source == Source::Health {
            "Share of each player's observed HP loss. Gaps can reduce totals."
        } else if log.missing > 0 {
            "Missing frames can affect totals."
        } else {
            ""
        };
        c.label(
            27,
            c.h - 74,
            c.w - 54,
            &format!("Frame log totals only    {note}"),
            14,
            DIM,
        );
    }
}
pub(super) fn row_label(row: &UsageRow, unmatched: bool) -> String {
    if let Some(keys) = &row.buttons {
        if unmatched {
            return format!("{keys}    Unmatched");
        }
        let names = keys
            .split('+')
            .map(|key| match key {
                "P" => "Punch",
                "K" => "Kick",
                "S" => "Slash",
                "H" => "Heavy Slash",
                "D" => "Dust",
                _ => key,
            })
            .collect::<Vec<_>>()
            .join(" + ");
        return format!("{keys}    {names}");
    }
    row.candidates
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("   or   ")
}

pub(super) fn jump_frame(frames: &[u32], current: u32) -> u32 {
    match frames.binary_search(&current) {
        Ok(i) if i + 1 < frames.len() => frames[i + 1],
        _ => frames[0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{matching, model};

    #[test]
    fn paging_reaches_every_row_and_clamps_after_resize() {
        let mut pages = [Page::default(); 2];
        pages[0].resize(620, 13);
        pages[1].resize(620, 2);
        assert_eq!(pages[0].visible, 5);
        let mut seen = [false; 13];
        for _ in 0..3 {
            let page = pages[0];
            seen[page.first..page.end()].fill(true);
            pages[0].scroll(page.visible as i32);
        }
        assert!(seen.into_iter().all(|v| v));
        assert_eq!(pages[1].first, 0);
        pages[0].resize(760, 13);
        assert_eq!((pages[0].first, pages[0].end()), (5, 13));
        pages[0].scroll(-8);
        assert_eq!(pages[0].first, 0);
        pages[0].resize(620, 0);
        pages[0].scroll(1);
        assert_eq!(pages[0].end(), 0);
    }

    #[test]
    fn full_rows_leave_room_for_frame_details_at_every_resize_boundary() {
        let mut page = Page::default();
        for height in 620..=1080 {
            page.resize(height, 100);
            let bottom = ROW_TOP + page.visible as i32 * PITCH;
            assert!(bottom <= height - 74);
            assert!(bottom + PITCH > height - 96);
        }
    }

    #[test]
    fn row_jumps_visit_every_occurrence_and_wrap_to_zero() {
        let frames = [0, 12, 38];
        assert_eq!(jump_frame(&frames, 1), 0);
        assert_eq!(jump_frame(&frames, 0), 12);
        assert_eq!(jump_frame(&frames, 12), 38);
        assert_eq!(jump_frame(&frames, 38), 0);
        assert_eq!(jump_frame(&[7], 7), 7);
    }

    #[test]
    fn preview_report_includes_notes_and_both_press_lists_without_the_filename() {
        let mut slot = model::preview().unwrap().remove(0);
        slot.review.notes.push((3, "Spacing".into()));
        let tracks = slot.inputs().unwrap();
        let [first, second] = tracks
            .each_ref()
            .map(|runs| matching::usage(runs, None, |_| None));
        let data = report(&slot, [&first, &second]);
        assert_eq!(data["notesByFrame"], json!([[3, "Spacing"]]));
        assert_eq!(data["characters"], json!(["Ky", "Bridget"]));
        assert!(!data.to_string().contains("REP044"));
        for (seat, runs) in tracks.iter().enumerate() {
            let player = &data["usage"]["players"][seat];
            let mut frames = player["rows"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|row| row["frames"].as_array().unwrap())
                .map(|frame| frame.as_u64().unwrap() as u32)
                .collect::<Vec<_>>();
            frames.sort_unstable();
            let expected: Vec<_> = runs
                .iter()
                .filter(|r| r.2 & 0x1f0 != 0)
                .map(|r| r.0)
                .collect();
            assert_eq!(frames, expected);
            assert_eq!(player["attackPresses"], expected.len());
        }
    }
}
