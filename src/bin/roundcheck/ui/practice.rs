use super::*;
use serde::{Deserialize, Serialize};

#[derive(Default)]
pub(super) struct Practice {
    items: Vec<Drill>,
    selected: usize,
    example_offset: usize,
    first: usize,
    pub error: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Drill {
    setup: String,
    fields: [String; 4],
    examples: Vec<Example>,
    done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tracking: Option<patterns::Tracking>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Example {
    replay: String,
    capture: [u8; 32],
    sample: usize,
    frame: u32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Save,
    Select(usize),
    Edit(usize),
    Resolve,
    Scroll(i32),
    Attach,
    Open(usize),
    Later(patterns::Target),
    Copy,
    Recipe,
}

fn path() -> Outcome<PathBuf> {
    Ok(local()?.join("Roundcheck/practice.json"))
}

fn persist(items: &[Drill], preview: bool) -> Outcome<()> {
    if preview {
        return Ok(());
    }
    let path = path()?;
    let data = serde_json::to_vec(items).map_err(|e| e.to_string())?;
    if data.len() > 4 << 20 {
        return Err("Practice storage is full.".into());
    }
    let write = || -> std::io::Result<()> {
        use std::{fs, io::Write};
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut f = fs::File::create_new(&temp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(temp, path)
    };
    write().map_err(|e| format!("Could not save practice changes. {e}"))
}

impl Practice {
    pub fn load() -> Self {
        let load = || -> Outcome<Vec<Drill>> {
            let file = path()?;
            if !file.try_exists().map_err(|e| e.to_string())? {
                return Ok(vec![]);
            }
            let data = read(&file, 4 << 20)?;
            serde_json::from_slice(&data)
                .map_err(|_| "Practice file is unreadable. Original kept.".into())
        };
        match load() {
            Ok(items) => Self {
                items,
                ..Default::default()
            },
            Err(e) => Self {
                error: Some(e),
                ..Default::default()
            },
        }
    }
    pub fn scroll(&mut self, delta: i32) {
        self.first = self
            .first
            .saturating_add_signed(delta as isize)
            .min(self.items.len().saturating_sub(1));
    }
    fn update(&mut self, preview: bool, f: impl FnOnce(&mut Drill)) -> Outcome<()> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let mut items = self.items.clone();
        let item = items
            .get_mut(self.selected)
            .ok_or("Select a drill in Practice.")?;
        f(item);
        persist(&items, preview)?;
        self.items = items;
        Ok(())
    }
    pub fn edit(&mut self, preview: bool, key: usize, value: String) -> Outcome<()> {
        self.update(preview, |d| d.fields[key] = value)
    }
}

pub(super) fn recipe(a: &App, index: usize) -> Outcome<String> {
    let log = a
        .linked_log()
        .ok_or("Select a replay with a verified log.")?;
    let slot = &a.slots[a.selected];
    let s = log
        .samples
        .get(index)
        .ok_or("No observation at the selected frame.")?;
    let opp = 1 - slot.review.side;
    let round = log::review::round(log, index);
    let mut moves = Vec::new();
    for row in &a.meter.data.moves[opp].rows {
        for &j in row
            .indices
            .iter()
            .rev()
            .filter(|&&j| j as usize <= index)
            .take(4)
        {
            let j = j as usize;
            let sample = &log.samples[j];
            if s.frame.saturating_sub(sample.frame) <= 120 && log::review::round(log, j) == round {
                moves.push((j, row.label.split("  ").next().unwrap_or("?")));
            }
        }
    }
    moves.sort_unstable();
    let moves = &moves[moves.len().saturating_sub(4)..];
    let begin = moves.first().map_or(index, |p| p.0);
    let mut sequence = moves
        .iter()
        .map(|(_, m)| *m)
        .collect::<Vec<_>>()
        .join(" > ");
    if sequence.is_empty() {
        sequence = s.action[opp].clone();
    }
    let gap = units::gap(log, begin);
    Ok(format!(
        "{} vs {}    Dummy {}    {}    R{} f{} to f{}    {}",
        slot.chars[1 - opp],
        slot.chars[opp],
        slot.chars[opp],
        sequence,
        round,
        log.samples[begin].frame,
        s.frame,
        gap
    ))
}

impl App {
    fn example(&self, index: usize) -> Outcome<Example> {
        let log = self.linked_log().ok_or("A verified log is required.")?;
        Ok(Example {
            replay: self.slots[self.selected].id.clone(),
            capture: log.capture.ok_or("No capture identity.")?,
            sample: index,
            frame: log.samples.get(index).ok_or("No sample.")?.frame,
        })
    }

    pub(super) fn save_drill(
        &mut self,
        index: usize,
        tracking: Option<patterns::Tracking>,
    ) -> Outcome<()> {
        let example = self.example(index)?;
        let setup = recipe(self, index)?;
        let p = &mut self.practice;
        if let Some(error) = &p.error {
            return Err(error.clone());
        }
        if let Some(i) = p
            .items
            .iter()
            .position(|d| d.examples.contains(&example) && d.tracking == tracking)
        {
            p.selected = i;
        } else {
            let mut items = p.items.clone();
            items.insert(
                0,
                Drill {
                    setup,
                    fields: Default::default(),
                    examples: vec![example],
                    done: false,
                    tracking,
                },
            );
            persist(&items, self.preview)?;
            p.items = items;
            p.selected = 0;
        }
        p.first = p.selected;
        p.example_offset = 0;
        self.status = if p.items[p.selected].tracking.is_some() {
            "Saved in Practice. Compare later games with this replay date."
        } else {
            "Saved in Practice for manual review. No comparable event at this frame."
        }
        .into();
        Ok(())
    }

    pub(super) fn practice_action(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        use Change::*;
        let i = self.practice.selected;
        match change {
            Save => {
                let e = self.example(self.sample)?;
                let tracking = self.drill_tracking(None, e.capture, e.sample, e.frame);
                self.save_drill(self.sample, tracking)?;
            }
            Recipe => {
                clipboard::write(hwnd, &recipe(self, self.sample)?)?;
                self.status =
                    "Copied the observed lead-in. Check timing and guard settings in training."
                        .into();
            }
            Select(j) => {
                self.practice.selected = j;
                self.practice.example_offset = 0;
            }
            Scroll(delta) => {
                self.practice.example_offset = self
                    .practice
                    .example_offset
                    .saturating_add_signed(delta as isize)
            }
            Resolve => self.practice.update(self.preview, |d| d.done = !d.done)?,
            Attach => {
                let example = self.example(self.sample)?;
                self.practice.update(self.preview, |d| {
                    if !d.examples.contains(&example) {
                        d.examples.push(example)
                    }
                })?;
                self.practice.example_offset = 0;
                self.status = "Added this exchange to the selected drill.".into();
            }
            _ => {
                let d = self.practice.items.get(i).ok_or("Select a drill.")?;
                match change {
                    Copy => {
                        let body = format!(
                            "{}\n{}",
                            d.setup,
                            d.fields
                                .iter()
                                .zip(FIELDS)
                                .filter(|(v, _)| !v.is_empty())
                                .map(|(v, k)| format!("{k}    {v}"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        );
                        clipboard::write(hwnd, &body)?;
                        self.status = "Copied drill including your practice notes.".into();
                    }
                    Edit(key) => self
                        .search
                        .begin(search::Mode::Drill(key), d.fields[key].clone()),
                    Later(target) => {
                        let current = d.tracking.as_ref().and_then(|t| t.compare(self).example);
                        if current != Some(target) {
                            return Err(
                                "The comparison changed. Choose the later example again.".into()
                            );
                        }
                        self.open_capture(
                            hwnd,
                            target.slot,
                            target.capture,
                            target.index,
                            target.frame,
                        )?;
                        self.review.exchange(target.index, Section::Practice);
                    }
                    Open(j) => {
                        let e = d.examples.get(j).ok_or("Example unavailable.")?.clone();
                        let slot = self
                            .slots
                            .iter()
                            .position(|s| s.id == e.replay)
                            .ok_or("This save rotated out. Your drill remains available.")?;
                        self.open_capture(hwnd, slot, e.capture, e.sample, e.frame)?;
                        self.review.exchange(e.sample, Section::Practice);
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    }
}

pub(super) const FIELDS: [&str; 4] = [
    "Question",
    "Drill notes",
    "Target",
    "Review date or session",
];

pub(super) fn paint(a: &mut App, c: &mut Canvas) {
    let p = &mut a.practice;
    let act = Action::Practice;
    c.label(26, 80, c.w - 260, "Practice", -24, TEXT);
    c.button(
        [c.w - 194, 80, 166, 34],
        "Latest session",
        Action::Pattern(patterns::Change::LatestSession),
        false,
    );
    if let Some(error) = &p.error {
        c.label(28, 150, c.w - 54, error, 16, WARNING);
        return;
    }
    if p.items.is_empty() {
        c.label(
            28,
            160,
            c.w - 56,
            "Save a drill in Trends to compare later matches, or save a moment in Review.",
            18,
            DIM,
        );
        c.button(
            [28, 205, 170, 36],
            "Open Review",
            Action::Tab(Section::FrameLog),
            true,
        );
        return;
    }
    let n = p.items.iter().filter(|d| !d.done).count();
    c.label(
        177,
        86,
        250,
        &format!("{n} ongoing    {} resolved", p.items.len() - n),
        15,
        DIM,
    );
    let split = (c.w / 3).clamp(290, 440);
    c.fill([split, 130, 1, c.h - 180], LINE);
    let visible = ((c.h - 180) / 60).max(1) as usize;
    p.first = p.first.min(p.items.len().saturating_sub(visible));
    for (j, d) in p.items.iter().enumerate().skip(p.first).take(visible) {
        let y = 130 + (j - p.first) as i32 * 60;
        let b = [20, y, split - 32, 56];
        c.fill(
            b,
            if j == p.selected || inside(b, c.hover) {
                ACTIVE
            } else {
                PANEL
            },
        );
        c.label(
            31,
            y + 4,
            split - 51,
            d.setup.split("    ").next().unwrap_or("Exchange"),
            -16,
            TEXT,
        );
        let state = if d.done { "Resolved" } else { "Ongoing" };
        let topic = d.tracking.as_ref().map_or("Manual", |t| t.title());
        let summary = format!("{state}    {topic}");
        c.label(
            31,
            y + 27,
            split - 51,
            &summary,
            14,
            if d.done { DIM } else { LIME },
        );
        c.commands.push((
            format!("{summary}    {}", d.setup),
            act(Change::Select(j)),
            j == p.selected,
        ));
        c.hits.push((b, act(Change::Select(j))));
    }
    let Some(d) = p.items.get(p.selected) else {
        return;
    };
    let x = split + 22;
    let w = c.w - x - 22;
    let extra = (c.h - 620).clamp(0, 98);
    let setup = 123 + extra.min(27);
    if extra >= 27 {
        c.label(x, 123, w, "Training setup", -17, LIME);
    }
    for (j, part) in d.setup.splitn(5, "    ").enumerate() {
        if j == 0 {
            continue;
        }
        c.label(x, setup + 20 * (j as i32 - 1), w, part, 15, TEXT);
    }
    let pitch = 36 + (extra - 27).clamp(0, 24) / 4;
    let fields = setup + 86;
    for (j, key) in FIELDS.iter().enumerate() {
        let y = fields + j as i32 * pitch;
        c.label(x, y + 3, 167, key, -14, DIM);
        c.field(
            [x + 171, y, w - 171, 33],
            key,
            if d.fields[j].is_empty() {
                "Add…"
            } else {
                &d.fields[j]
            },
            act(Change::Edit(j)),
        );
    }
    let buttons = fields + pitch * 4 + 3;
    c.button(
        [x, buttons, 132, 34],
        if d.done { "Reopen" } else { "Resolve" },
        act(Change::Resolve),
        false,
    );
    c.button(
        [x + 139, buttons, 148, 34],
        "Attach current",
        act(Change::Attach),
        false,
    );
    c.button(
        [x + 294, buttons, 146, 34],
        "Copy drill",
        act(Change::Copy),
        true,
    );
    let examples = buttons + 43 + (extra - 51).max(0) / 3;
    let limit = ((w - 226) / 135).max(1) as usize;
    p.example_offset = p.example_offset.min(d.examples.len().saturating_sub(limit));
    c.label(
        x,
        examples + 4,
        115,
        &format!("Examples    {}", d.examples.len()),
        -14,
        TEXT,
    );
    if d.examples.len() > limit {
        c.button(
            [x + w - 108, examples, 50, 33],
            "‹",
            act(Change::Scroll(-1)),
            false,
        );
        c.button(
            [x + w - 52, examples, 50, 33],
            "›",
            act(Change::Scroll(1)),
            false,
        );
    }
    for (j, e) in d
        .examples
        .iter()
        .enumerate()
        .rev()
        .skip(p.example_offset)
        .take(limit)
    {
        let name = a
            .slots
            .iter()
            .find(|s| s.id == e.replay)
            .map_or("Offline", |s| s.name.trim_end_matches(".sav"));
        c.button(
            [
                x + 116 + 135 * (d.examples.len() - 1 - j - p.example_offset) as i32,
                examples,
                130,
                33,
            ],
            &format!("{name}  f{}", e.frame),
            act(Change::Open(j)),
            false,
        );
    }
    comparison(a, c, x, examples + 45 + (extra - 51).max(0) / 3, w);
}

fn comparison(a: &App, c: &mut Canvas, x: i32, y: i32, w: i32) {
    c.fill([x, y, w, 1], LINE);
    let d = &a.practice.items[a.practice.selected];
    let Some(t) = &d.tracking else {
        c.label(x, y + 11, w, "Manual review", -16, TEXT);
        c.label(x, y + 38, w, "No comparable event at this frame.", 15, DIM);
        c.label(
            x,
            y + 63,
            w,
            "Save an example from Trends to compare later games.",
            15,
            DIM,
        );
        return;
    };
    let result = t.compare(a);
    c.label(x, y + 7, w, &result.title, -16, LIME);
    c.label(x, y + 30, w, &result.scope, 14, DIM);
    c.label(x, y + 54, w, &result.baseline, -14, TEXT);
    let width = if let Some(target) = result.example {
        c.button(
            [x + w - 160, y + 77, 160, 32],
            &format!(
                "Review {}  f{}",
                a.slots[target.slot].name.trim_end_matches(".sav"),
                target.frame
            ),
            Action::Practice(Change::Later(target)),
            false,
        );
        w - 166
    } else {
        w
    };
    c.label(x, y + 81, width, &result.later, -14, INFO);
    c.label(
        x,
        y + 110,
        w,
        "Only later dates count. Resolve the drill when you meet your target.",
        13,
        DIM,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_drills_keep_manual_progress_and_text_cannot_define_a_metric() {
        let original = serde_json::json!([{
            "setup":"Ky vs Sol",
            "fields":["5P?", "Defense", "100% follow-ups", "2026-01-03"],
            "examples":[],
            "done":false
        }]);
        let mut p = Practice {
            items: serde_json::from_value(original.clone()).unwrap(),
            ..Default::default()
        };
        assert_eq!(serde_json::to_value(&p.items).unwrap(), original);
        p.edit(true, 2, "Resolved".into()).unwrap();
        assert!(!p.items[0].done && p.items[0].tracking.is_none());
        p.error = Some("Read error".into());
        assert!(p.update(true, |d| d.done = true).is_err());
        assert!(!p.items[0].done);
    }
}
