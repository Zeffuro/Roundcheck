use super::*;
use crate::matching::{self, Usage};
use crate::moves::{self, Book, Move};
use crate::roster;
use std::{cell::OnceCell, collections::HashMap};

#[derive(Default)]
pub(super) struct Reference {
    pub(super) generation: u64,
    id: Option<usize>,
    sort: Option<(usize, bool)>,
    request: Option<Receiver<Outcome<Book>>>,
    queued: Option<usize>,
    books: HashMap<usize, Book>,
    seats: [Option<usize>; 2],
    usage: [OnceCell<Usage>; 2],
    pub(super) pages: [usage::Page; 2],
    error: Option<String>,
    first: usize,
    visible: usize,
    grid: Grid,
}

#[derive(Default)]
struct Grid {
    first: usize,
    rows: usize,
    total: usize,
    hovered: bool,
}

impl Grid {
    fn resize(&mut self, height: i32, count: usize) {
        self.total = count.div_ceil(5);
        self.rows = self.total.min(((height - 158) / 56).max(1) as usize);
        self.scroll(0);
    }

    fn scroll(&mut self, delta: i32) {
        self.first = self
            .first
            .saturating_add_signed(delta as isize)
            .min(self.total - self.rows);
    }

    fn reveal(&mut self, id: usize) {
        let row = id / 5;
        if row < self.first || row >= self.first + self.rows {
            self.first = row;
        }
    }
}

impl Reference {
    pub fn sort_by(&mut self, i: usize) {
        self.sort = Some((i, self.sort == Some((i, false))));
        self.first = 0;
    }
    pub fn reset_motions(&mut self) {
        self.usage = Default::default();
        self.pages = Default::default();
    }

    pub fn prime(&mut self, chars: &[String; 2]) {
        let dir = local().map(|p| p.join("Roundcheck/moves"));
        self.prime_with(chars, |id| moves::cached(id, dir.as_ref().ok()?));
    }

    fn prime_with(&mut self, chars: &[String; 2], mut cached: impl FnMut(usize) -> Option<Book>) {
        self.reset_motions();
        self.generation += 1;
        self.seats = chars.each_ref().map(|name| roster::id(name));
        for (seat, id) in self.seats.into_iter().enumerate() {
            let Some(id) = id else { continue };
            if seat == 1 && self.seats[0] == Some(id) {
                continue;
            }
            if self.request.is_some() && self.id == Some(id) {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = self.books.entry(id)
                && let Some(book) = cached(id)
            {
                entry.insert(book);
            }
        }
    }

    pub(super) fn rows(&self, seat: usize) -> Option<&[Move]> {
        Some(&self.books.get(&self.seats[seat]?)?.rows)
    }

    pub(super) fn book(&self, seat: usize) -> Option<&Book> {
        self.books.get(&self.seats[seat]?)
    }
    pub(super) fn lookup_label(&self) -> Option<&'static str> {
        if self.request.is_some() {
            return Some("Loading…");
        }
        self.seats
            .iter()
            .flatten()
            .any(|id| !self.books.contains_key(id))
            .then_some("Load Dustloop")
    }

    pub(super) fn matchup(&mut self, hwnd: HWND) -> Outcome<()> {
        if self.request.is_some() {
            return Ok(());
        }
        let mut missing = self
            .seats
            .into_iter()
            .flatten()
            .filter(|id| !self.books.contains_key(id));
        if let Some(first) = missing.next() {
            let next = missing.find(|&id| id != first);
            self.load(hwnd, first, false)?;
            self.queued = next;
        }
        Ok(())
    }

    pub(super) fn motions(
        &self,
        seat: usize,
        runs: &Runs,
        facing: impl Fn(u32) -> Option<u8>,
    ) -> Option<&[u32]> {
        self.rows(seat)?;
        Some(&self.usage(seat, runs, facing).motions)
    }

    pub(super) fn usage(
        &self,
        seat: usize,
        runs: &Runs,
        facing: impl Fn(u32) -> Option<u8>,
    ) -> &Usage {
        self.usage[seat].get_or_init(|| matching::usage(runs, self.rows(seat), facing))
    }

    fn replace_book(&mut self, id: usize, book: Option<Book>) {
        self.generation += 1;
        if let Some(book) = book {
            self.books.insert(id, book);
        } else {
            self.books.remove(&id);
        }
        for seat in 0..2 {
            if self.seats[seat] == Some(id) {
                self.usage[seat].take();
                self.pages[seat] = Default::default();
            }
        }
    }

    pub fn load(&mut self, hwnd: HWND, id: usize, force: bool) -> Outcome<()> {
        if self.request.is_some() || id >= roster::all().len() {
            return Ok(());
        }
        let dir = local()?.join("Roundcheck/moves");
        let (tx, rx) = mpsc::channel();
        self.request = Some(rx);
        self.id = Some(id);
        self.grid.reveal(id);
        self.first = 0;
        self.replace_book(id, None);
        self.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(moves::load(id, &dir, force));
        });
        unsafe { SetTimer(hwnd, 3, 100, None) };
        Ok(())
    }

    pub fn poll(&mut self, hwnd: HWND) -> bool {
        let Some(rx) = &self.request else {
            return false;
        };
        let response = match rx.try_recv() {
            Ok(data) => data,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("Lookup interrupted.".into()),
        };
        match response {
            Ok(book) => {
                if let Some(id) = self.id {
                    self.replace_book(id, Some(book));
                }
            }
            Err(e) => self.error = Some(e),
        }
        self.request = None;
        unsafe { KillTimer(hwnd, 3) };
        if let Some(id) = self.queued.take()
            && self.seats.contains(&Some(id))
            && let Err(error) = self.load(hwnd, id, false)
        {
            self.error = Some(error);
        }
        true
    }

    pub fn scroll(&mut self, steps: i32) {
        if self.grid.hovered && steps != 0 {
            self.grid.scroll(steps);
            return;
        }
        let len = self
            .id
            .and_then(|id| self.books.get(&id))
            .map_or(0, |b| b.rows.len());
        self.first = self
            .first
            .saturating_add_signed(steps as isize)
            .min(len.saturating_sub(self.visible));
    }
}

pub(super) fn paint(app: &mut App, c: &mut Canvas) {
    let state = &mut app.reference;
    c.fill([0, 64, 304, c.h - 100], 0x111822);
    let rows = roster::all();
    let grid = &mut state.grid;
    grid.resize(c.h, rows.len());
    let bounds = [0, 64, 304, c.h - 100];
    let overflow = grid.total > grid.rows;
    grid.hovered = overflow && inside(bounds, c.hover);
    if overflow {
        c.hits.push((bounds, Action::Scroll(0)));
        let step = grid.rows as i32;
        c.button([14, 76, 38, 29], "↑", Action::Scroll(-step), false);
        c.button([58, 76, 38, 29], "↓", Action::Scroll(step), false);
    } else {
        c.label(20, 80, 112, "CHARACTERS", -13, LIME);
    }
    let pitch = ((c.h - 158) / grid.rows as i32).min(76);
    let side = (pitch - 6).min(51);
    let mut hover = None;
    for (i, row) in rows
        .iter()
        .enumerate()
        .skip(grid.first * 5)
        .take(grid.rows * 5)
    {
        let name = row.name.as_str();
        let x = 14 + (i % 5) as i32 * 56;
        let y = 116 + (i / 5 - grid.first) as i32 * pitch;
        let b = [x, y, 54, side + 4];
        let edge = if inside(b, c.hover) {
            hover = Some(name);
            TEXT
        } else if state.id == Some(i) {
            LIME
        } else {
            0x536377
        };
        app.portraits
            .draw(c, name, x + (54 - side) / 2, y + 2, side, edge);
        c.hits.push((b, Action::Moves(i, false)));
    }
    if let Some(name) = hover {
        c.label(132, 78, 164, name, -15, TEXT);
    } else if overflow {
        let first = grid.first * 5 + 1;
        let last = ((grid.first + grid.rows) * 5).min(rows.len());
        c.label(
            111,
            78,
            180,
            &format!("{first} to {last} of {}", rows.len()),
            -14,
            LIME,
        );
    }
    let x = 327;
    let w = c.w - x - 22;
    c.label(
        x,
        84,
        w - 279,
        state
            .id
            .and_then(roster::packed)
            .unwrap_or("Move reference"),
        -27,
        TEXT,
    );
    c.label(
        x,
        128,
        w,
        &app.slots.get(app.selected).map_or_else(||"Current Dustloop data".into(),|s|format!("Replay v{}    Current Dustloop reference may differ    + separates super flash timing",s.version)),
        14,
        DIM,
    );
    let Some(id) = state.id else {
        c.label(x, 193, w, "Choose a fighter", -19, TEXT);
        c.label(
            x,
            234,
            w,
            "Dustloop receives the character name only.",
            15,
            DIM,
        );
        if let Some(s) = app.slots.get(app.selected) {
            for (i, name) in s.chars.iter().enumerate() {
                if let Some(id) = roster::id(name) {
                    c.button(
                        [x + i as i32 * 213, 284, 200, 40],
                        &format!("P{}    {name}", i + 1),
                        Action::Moves(id, false),
                        i == 0,
                    );
                }
            }
        }
        return;
    };
    if state.request.is_some() {
        c.label(x, 186, w, "Loading moves…", 16, DIM);
        return;
    }
    c.button(
        [x + w - 265, 84, 135, 36],
        if app.search.reference.is_empty() {
            "Find move"
        } else {
            &app.search.reference
        },
        Action::Search(search::Mode::Reference),
        false,
    );
    c.button(
        [x + w - 120, 84, 120, 36],
        "Refresh",
        Action::Moves(id, true),
        false,
    );
    if let Some(error) = &state.error {
        c.label(x, 184, w, "Could not load moves", -19, TEXT);
        c.label(x, 219, w, error, 15, WARNING);
        c.button(
            [x, 264, 135, 36],
            "Try again",
            Action::Moves(id, true),
            true,
        );
        return;
    }
    state.visible = ((c.h - 327) / 38).max(1) as usize;
    state.scroll(0);
    let Some(book) = state.books.get(&id) else {
        return;
    };
    let query = app.search.reference.trim().to_lowercase();
    let mut rows: Vec<_> = book
        .rows
        .iter()
        .filter(|m| {
            query.is_empty()
                || m.input.to_lowercase().contains(&query)
                || m.name.to_lowercase().contains(&query)
        })
        .collect();
    if rows.is_empty() {
        c.label(x, 185, w, "No matching moves", -19, TEXT);
        c.label(
            x,
            220,
            w,
            "Try a shorter name or a numpad command such as 236S.",
            15,
            DIM,
        );
        c.button(
            [x, 264, 160, 36],
            "Edit search",
            Action::Search(search::Mode::Reference),
            true,
        );
        return;
    }
    if let Some((i, reverse)) = state.sort {
        rows.sort_by_cached_key(|m| {
            let value = [
                &m.input,
                &m.name,
                &m.startup,
                &m.active,
                &m.recovery,
                &m.on_block,
                &m.damage,
            ][i];
            let number = if i < 2 {
                0
            } else {
                value
                    .trim()
                    .replace('−', "-")
                    .parse::<i32>()
                    .unwrap_or(i32::MAX)
            };
            (number, value.to_lowercase())
        });
        if reverse {
            rows.reverse()
        }
    }
    state.first = state.first.min(rows.len().saturating_sub(state.visible));
    let widths = [
        w * 15 / 100,
        w * 28 / 100,
        w * 12 / 100,
        w * 11 / 100,
        w * 11 / 100,
        w * 11 / 100,
        w * 12 / 100,
    ];
    let row = |c: &mut Canvas, y: i32, values: [&str; 7], header: bool| {
        let mut left = x;
        for (i, (value, width)) in values.into_iter().zip(widths).enumerate() {
            c.label(
                left + 4,
                y,
                width - 6,
                if value.is_empty() { "–" } else { value },
                if header {
                    -12
                } else if i == 0 {
                    -14
                } else {
                    14
                },
                if header {
                    DIM
                } else if i == 0 {
                    LIME
                } else {
                    TEXT
                },
            );
            if header {
                c.hits
                    .push(([left, y - 6, width, 33], Action::SortReference(i)));
                if let Some((j, reverse)) = state.sort
                    && i == j
                {
                    c.label(
                        left + width - 14,
                        y,
                        14,
                        if reverse { "↓" } else { "↑" },
                        13,
                        INFO,
                    );
                }
            }
            left += width;
        }
    };
    row(
        c,
        169,
        ["Input", "Move", "Start", "Active", "Rec.", "Block", "Dmg"],
        true,
    );
    let mut detail = None;
    for (i, m) in rows
        .iter()
        .skip(state.first)
        .take(state.visible)
        .enumerate()
    {
        let y = 198 + i as i32 * 38;
        let area = [x, y, w, 37];
        if inside(area, c.hover) {
            detail = Some(format!(
                "{}    {}    Start {}   Active {}   Recovery {}   Block {}   Damage {}",
                m.input, m.name, m.startup, m.active, m.recovery, m.on_block, m.damage
            ));
            c.fill(area, ACTIVE);
        } else if i % 2 == 0 {
            c.fill(area, PANEL);
        }
        c.hits.push((area, Action::Scroll(0)));
        row(
            c,
            y + 7,
            [
                &m.input,
                &m.name,
                &m.startup,
                &m.active,
                &m.recovery,
                &m.on_block,
                &m.damage,
            ],
            false,
        );
    }
    let y = c.h - 89;
    c.label(
        x,
        y - 34,
        w,
        &detail.unwrap_or_else(|| "Hover over a row for details. Scroll to browse.".into()),
        13,
        DIM,
    );
    c.label(
        x,
        y + 3,
        w - 207,
        &format!(
            "{}–{} of {}    {}",
            (state.first + 1).min(rows.len()),
            (state.first + state.visible).min(rows.len()),
            rows.len(),
            if book.expired {
                "Stale cache"
            } else if book.cached {
                "Cached"
            } else {
                "From Dustloop"
            }
        ),
        14,
        DIM,
    );
    c.label(x + w - 203, y + 3, 203, "Select a column to sort", 14, DIM);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_scroll_reaches_the_last_partial_row_and_clamps_after_resize() {
        let mut grid = Grid::default();
        grid.resize(620, 35);
        assert_eq!((grid.first, grid.rows), (0, 7));
        grid.resize(620, 256);
        grid.scroll(100);
        assert_eq!((grid.first, grid.rows), (44, 8));
        grid.reveal(0);
        assert_eq!(grid.first, 0);
        grid.reveal(255);
        grid.resize(620, 256);
        assert_eq!(grid.first, 44);
        grid.resize(1080, 41);
        assert_eq!((grid.first, grid.rows), (0, 9));
    }

    fn book(input: &str) -> Book {
        Book {
            cached: true,
            expired: false,
            rows: vec![Move {
                input: input.into(),
                name: String::new(),
                startup: String::new(),
                active: String::new(),
                recovery: String::new(),
                on_block: String::new(),
                damage: String::new(),
            }],
        }
    }

    #[test]
    fn usage_cache_tracks_pending_books_mirror_matches_and_log_changes() {
        let mut state = Reference::default();
        state.prime_with(&["Ky".into(), "Ky".into()], |_| None);
        let id = state.seats[0].unwrap();
        let runs = vec![(0, 2, 2), (2, 4, 3), (4, 10, 0x46)];
        for seat in 0..2 {
            assert!(!state.usage(seat, &runs, |_| None).has_reference);
        }
        state.replace_book(id, Some(book("236S")));
        assert_eq!(state.usage(0, &runs, |_| Some(1)).unmatched, 1);
        assert_eq!(state.usage(1, &runs, |_| Some(0)).unmatched, 0);
        assert_eq!(
            state
                .motions(1, &runs, |_| panic!("already matched"))
                .unwrap(),
            [4]
        );
        state.reset_motions();
        assert_eq!(state.usage(0, &runs, |_| None).unmatched, 0);
        state.replace_book(id, None);
        assert!(!state.usage(0, &runs, |_| None).has_reference);
        state.replace_book(id, Some(book("5K")));
        assert_eq!(state.usage(0, &runs, |_| None).unmatched, 1);
    }

    #[test]
    fn selection_reuses_books_but_resets_motion_frames_and_unknown_seats() {
        let mut state = Reference::default();
        let chars = ["Sol".into(), "Ky".into()];
        state.prime_with(&chars, |id| Some(book(if id == 0 { "236S" } else { "6S" })));
        let runs = vec![(0, 2, 2), (2, 4, 3), (4, 10, 0x46)];
        assert_eq!(state.motions(0, &runs, |_| None).unwrap(), [4]);
        assert!(state.motions(1, &runs, |_| None).unwrap().is_empty());
        state.prime_with(&chars, |_| panic!("already loaded"));
        assert!(
            state
                .motions(0, &vec![(0, 4, 0x46)], |_| None)
                .unwrap()
                .is_empty()
        );
        state.prime_with(&["unknown".into(), "Sol".into()], |_| panic!());
        assert!(state.rows(0).is_none());
        assert_eq!(state.motions(1, &runs, |_| None).unwrap(), [4]);
    }

    #[test]
    fn missing_cache_can_be_primed_later_for_a_mirror_match() {
        let mut state = Reference::default();
        let chars = ["Ky".into(), "Ky".into()];
        state.prime_with(&chars, |_| None);
        assert!(state.rows(1).is_none());
        let mut cached = Some(book("214K"));
        state.prime_with(&chars, |_| Some(cached.take().unwrap()));
        for seat in 0..2 {
            assert_eq!(state.rows(seat).unwrap()[0].input, "214K");
        }
    }
}
