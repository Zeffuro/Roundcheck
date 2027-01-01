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

    pub(super) fn save_drill(&mut self, index: usize) -> Outcome<()> {
        let example = self.example(index)?;
        let setup = recipe(self, index)?;
        let p = &mut self.practice;
        if let Some(error) = &p.error {
            return Err(error.clone());
        }
        if let Some(i) = p.items.iter().position(|d| d.examples.contains(&example)) {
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
                },
            );
            persist(&items, self.preview)?;
            p.items = items;
            p.selected = 0;
        }
        p.first = p.selected;
        p.example_offset = 0;
        self.status = "Saved in Practice. Select the drill to add a question or target.".into();
        Ok(())
    }

    pub(super) fn practice_action(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        use Change::*;
        let i = self.practice.selected;
        match change {
            Save => self.save_drill(self.sample)?,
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
    if let Some(error) = &p.error {
        c.label(28, 150, c.w - 54, error, 16, WARNING);
        return;
    }
    if p.items.is_empty() {
        c.label(
            28,
            160,
            c.w - 56,
            "Save an exchange from Review or Trends to build a training list.",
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
        c.label(
            31,
            y + 27,
            split - 51,
            &format!(
                "{}    {} {}",
                if d.done { "Resolved" } else { "Ongoing" },
                d.examples.len(),
                if d.examples.len() == 1 {
                    "example"
                } else {
                    "examples"
                }
            ),
            14,
            if d.done { DIM } else { LIME },
        );
        c.hits.push((b, act(Change::Select(j))));
    }
    let Some(d) = p.items.get(p.selected) else {
        return;
    };
    let x = split + 22;
    let w = c.w - x - 22;
    c.label(x, 128, w, "Training setup", -18, LIME);
    for (j, part) in d.setup.splitn(5, "    ").enumerate() {
        if j == 0 {
            continue;
        }
        c.label(x, 134 + 21 * j as i32, w, part, 15, TEXT);
    }
    for (j, key) in FIELDS.iter().enumerate() {
        let y = 251 + j as i32 * 42;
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
    c.button(
        [x, 430, 132, 34],
        if d.done { "Reopen" } else { "Resolve" },
        act(Change::Resolve),
        false,
    );
    c.button(
        [x + 139, 430, 148, 34],
        "Attach current",
        act(Change::Attach),
        false,
    );
    c.button(
        [x + 294, 430, 146, 34],
        "Copy drill",
        act(Change::Copy),
        true,
    );
    let limit = (w / 135).max(1) as usize;
    p.example_offset = p.example_offset.min(d.examples.len().saturating_sub(limit));
    c.label(
        x,
        482,
        w - 120,
        &format!("Saved examples    {}", d.examples.len()),
        -16,
        TEXT,
    );
    if d.examples.len() > limit {
        c.button(
            [x + w - 108, 476, 50, 30],
            "‹",
            act(Change::Scroll(-1)),
            false,
        );
        c.button(
            [x + w - 52, 476, 50, 30],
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
                x + 135 * (d.examples.len() - 1 - j - p.example_offset) as i32,
                515,
                130,
                33,
            ],
            &format!("{name}  f{}", e.frame),
            act(Change::Open(j)),
            false,
        );
    }
}
