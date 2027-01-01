use super::*;
use Action::Pattern;

const EDGE: i32 = 16;
const PITCH: i32 = 32;

fn controls(a: &App, c: &mut Canvas) {
    use Field::*;
    let p = &a.patterns;
    let mut x = EDGE;
    let w = c.w - 2 * EDGE;
    for (field, size) in [
        (Set, 96),
        (Version, 111),
        (You, 96),
        (Opponent, 106),
        (Score, 95),
        (Source, 108),
        (Session, 104),
        (Compare, 126),
    ] {
        let width = (w - 60) * size / 842;
        let label = match field {
            Session if p.session => "Latest date".into(),
            Compare if p.session => "Compare dates".into(),
            _ => p.query.label(field),
        };
        c.dropdown(
            [x, 70, width - 3, 29],
            &label,
            Pattern(Change::Choose(field)),
        );
        x += width;
    }
    c.button(
        [x, 70, c.w - x - EDGE, 29],
        "Clear",
        Pattern(Change::Clear),
        false,
    );
    let pitch = w / 8;
    c.segment(
        [EDGE, 104, pitch - 3, 30],
        "Latest session",
        Pattern(Change::LatestSession),
        p.session,
    );
    for (i, t) in [Conversions, Replies, Defense, Spacing, Resources, Rematches]
        .into_iter()
        .enumerate()
    {
        c.segment(
            [EDGE + (i as i32 + 1) * pitch, 104, pitch - 3, 30],
            t.details().0,
            Pattern(Change::Topic(t)),
            !p.session && p.topic == t,
        );
    }
    let label = if !p.session && p.topic.usage().is_some() {
        p.topic.details().0
    } else {
        "Usage"
    };
    c.dropdown(
        [EDGE + pitch * 7, 104, w - pitch * 7, 30],
        label,
        Pattern(Change::Choose(Usage)),
    );
}

fn picker(a: &mut App, c: &mut Canvas, field: Field) {
    let p = &mut a.patterns;
    let items = field.options(&a.slots);
    let rows = items.len().div_ceil(4);
    let visible = ((c.h - 236) / 36).max(1) as usize;
    p.picker_offset = p.picker_offset.min(rows.saturating_sub(visible));
    c.label(EDGE, 151, c.w - 146, field.title(), -16, TEXT);
    c.button(
        [c.w - 110, 147, 94, 30],
        "Close",
        Pattern(Change::Choose(field)),
        false,
    );
    let width = (c.w - EDGE * 2) / 4;
    let selected = match field {
        Field::Session if p.session => items.get(1).cloned().unwrap_or_default(),
        Field::Compare if p.session => "No comparison".into(),
        Field::Usage if p.session => String::new(),
        _ => field.selected(p),
    };
    for (k, item) in items
        .iter()
        .enumerate()
        .skip(p.picker_offset * 4)
        .take(visible * 4)
    {
        let x = EDGE + (k % 4) as i32 * width;
        let y = 188 + (k / 4 - p.picker_offset) as i32 * 36;
        c.segment(
            [x, y, width - 5, 32],
            item,
            Pattern(field.choice(k)),
            item == &selected,
        );
    }
    if rows > visible {
        c.label(
            EDGE,
            c.h - 68,
            c.w - 2 * EDGE,
            &format!(
                "Rows {} to {} of {rows}",
                p.picker_offset + 1,
                p.picker_offset + visible
            ),
            13,
            DIM,
        );
    }
}

fn coverage(c: &mut Canvas, r: &Report, t: Topic) {
    let w = c.w - 2 * EDGE;
    c.label(EDGE, 138, w - 225, &r.header(), -14, TEXT);
    c.label(
        c.w - 234,
        138,
        218,
        &r.patch(),
        -14,
        if r.mixed() { WARNING } else { INFO },
    );
    let mut coverage = format!("Verified logs    {} of {}", r.verified, r.selected);
    let filtered = r.verified.saturating_sub(r.unknown_side + r.results.len());
    for (count, reason) in [
        (r.selected - r.verified, "need logs"),
        (r.unknown_side, "need a side"),
        (filtered, "filtered out"),
    ] {
        if count > 0 {
            coverage.push_str(&format!("    {count} {reason}"));
        }
    }
    coverage.push_str(&format!(
        "    {} clean clocks    {} stable gap    Move data r{}",
        r.clean,
        r.scaled,
        crate::move_data::active().revision
    ));
    c.label(EDGE, 159, w, &coverage, 13, DIM);
    c.label(EDGE, 179, w, &r.exclusions(t), 13, DIM);
}

pub(super) fn empty(c: &mut Canvas, r: &Report, p: &Panel) {
    let w = c.w - EDGE * 2;
    let hint = if r.selected == 0 {
        match p.query.scope {
            Scope::Checked => "Check matches in Library or clear the set filter.",
            Scope::Pinned => "Pin matches in Library or clear the set filter.",
            Scope::Matchup => "Select a match in Library and confirm your side.",
            Scope::Library => "Open a replay folder in Library to get started.",
        }
    } else if r.verified == 0 {
        "A verified log is required. Analyze a replay in Library and confirm your side."
    } else if r.unknown_side == r.verified {
        "Confirm your side in Library to include a verified log."
    } else if p.session {
        "No verified matches fit these filters on the latest date. Try changing the filters."
    } else if p.topic == Rematches && !r.results.is_empty() {
        "No repeat opponent profiles found. Try a wider set."
    } else {
        "Check the exclusions above or clear the filters to try a wider set."
    };
    c.fill([EDGE, 226, w, 1], LINE);
    c.center(
        [EDGE, 257, w, 40],
        "0 eligible examples after current filters",
        -18,
        TEXT,
    );
    c.center([EDGE, 300, w, 30], hint, 15, DIM);
    c.button(
        [c.w / 2 - 146, 350, 140, 34],
        "Open Library",
        Action::Tab(Section::Replays),
        true,
    );
    c.button(
        [c.w / 2 + 6, 350, 140, 34],
        "Clear filters",
        Pattern(Change::Clear),
        false,
    );
}

fn comparison(a: &App, r: &Report, row: &Row, (slot, index, frame): (usize, usize, u32)) -> String {
    let t = a.patterns.topic;
    let s = &a.slots[slot];
    let data = &a.facts[&s.id].patterns;
    let [left, right] = row.metrics(t, r.total);
    let metric = match t {
        Replies | Defense => format!("{right} mean HP"),
        Rematches => format!("First {left}   Later {right}"),
        _ => format!("{left}   {right}"),
    };
    let detail = evidence::describe(s, data, t, index, frame)
        .map(|e| e.outcome)
        .unwrap_or_default();
    format!("{metric}    {detail}")
}

fn insight(a: &App, c: &mut Canvas, r: &Report, i: usize) -> i32 {
    let t = a.patterns.topic;
    let (key, row) = &r.rows[i];
    let w = c.w - EDGE * 2;
    c.fill([EDGE, 203, w, 1], LINE);
    let pin = a.patterns.pin.as_ref();
    if let Some(pin) = pin {
        let half = w / 2;
        c.fill([EDGE + half, 205, 1, 55], LINE);
        let at = a.patterns.current(key, row);
        let (slot, _, frame) = row.examples[at];
        let name = a.slots[slot].name.trim_end_matches(".sav");
        c.label(
            EDGE + 10,
            207,
            half - 15,
            &format!("{name} f{frame}    {key}"),
            -14,
            TEXT,
        );
        c.label(
            EDGE + 10,
            232,
            half - 15,
            &comparison(a, r, row, row.examples[at]),
            13,
            INFO,
        );
        let x = EDGE + half + 10;
        let pinned = r
            .rows
            .iter()
            .find(|(k, _)| k == &pin.key)
            .and_then(|(_, other)| {
                let &(slot, ..) = other.examples.iter().find(|&&(slot, index, frame)| {
                    index == pin.index
                        && frame == pin.frame
                        && a.facts[&a.slots[slot].id].patterns.capture == Some(pin.capture)
                })?;
                Some((other, slot))
            });
        if let Some((other, slot)) = pinned {
            let name = a.slots[slot].name.trim_end_matches(".sav");
            c.label(
                x,
                207,
                half - 94,
                &format!("Pinned   {name} f{}    {}", pin.frame, pin.key),
                -14,
                TEXT,
            );
            c.label(
                x,
                232,
                half - 94,
                &comparison(a, r, other, (slot, pin.index, pin.frame)),
                13,
                LILAC,
            );
            c.hits.push((
                [x, 205, half - 94, 55],
                Pattern(Change::Open(pin.capture, pin.index, pin.frame)),
            ));
        } else {
            c.label(x, 217, half - 94, "Pinned example unavailable", 14, DIM);
        }
        c.button(
            [c.w - 92, 216, 68, 31],
            "Unpin",
            Pattern(Change::Unpin),
            false,
        );
    } else {
        c.label(EDGE, 207, w / 3 - 10, key, -17, TEXT);
        c.label(
            EDGE + w / 3,
            207,
            2 * w / 3 - 10,
            &row.headline(t, r.total),
            -17,
            INFO,
        );
        let detail = if matches!(t, Conversions | Spacing) {
            row.diagnostics(t)
        } else {
            t.details().1.to_owned()
        };
        c.label(EDGE, 232, w, &detail, 14, DIM);
    }
    if let Some([before, after]) = r.compare(row, t) {
        c.label(EDGE, 262, w / 2 - 2, &before, -13, LILAC);
        c.label(EDGE + w / 2, 262, w / 2, &after, -13, INFO);
        286
    } else {
        262
    }
}

fn table(
    a: &mut App,
    c: &mut Canvas,
    r: &Report,
    active: usize,
    top: i32,
    bottom: i32,
) -> Option<String> {
    let p = &mut a.patterns;
    let visible = ((bottom - top - 25) / PITCH).max(1) as usize;
    p.offset = p.offset.min(r.rows.len().saturating_sub(visible));
    let [title, left, right] = p.topic.details().2;
    let w = c.w - 2 * EDGE;
    let share = p.topic == Resources || p.topic.usage().is_some();
    let cols = [
        EDGE + 9,
        EDGE + w * 32 / 100,
        EDGE + w * 44 / 100,
        EDGE + w * 54 / 100,
        EDGE + w * 67 / 100,
        c.w - 162,
        c.w - EDGE,
    ];
    let title = if r.rows.len() > visible {
        format!("{title}   ({})", r.rows.len())
    } else {
        title.to_owned()
    };
    for (k, s) in [
        title.as_str(),
        if share { "" } else { "Observed" },
        "Matches",
        left,
        right,
        "Example",
    ]
    .into_iter()
    .enumerate()
    {
        c.label(cols[k], top, cols[k + 1] - cols[k] - 4, s, -13, DIM);
    }
    let peak = r.rows.iter().map(|(_, r)| r.examples.len()).max().unwrap();
    let mut hover = None;
    let mut distribution = None;
    for (i, (key, row)) in r.rows.iter().enumerate().skip(p.offset).take(visible) {
        let y = top + 24 + (i - p.offset) as i32 * PITCH;
        let n = row.examples.len();
        let at = p.current(key, row);
        let (slot, j, frame) = row.examples[at];
        let s = &a.slots[slot];
        let b = [EDGE, y, cols[5] - EDGE, PITCH];
        let over = inside(b, c.hover);
        if over || active == i {
            c.fill(b, if active == i { ACTIVE } else { PANEL })
        }
        if over {
            hover = Some(i)
        }
        if i == p.offset {
            c.fill([EDGE, y, w, 1], LINE);
        }
        let [v1, v2] = row.metrics(p.topic, r.total);
        let example = format!("{}   f{frame}", s.name.trim_end_matches(".sav"));
        for (k, v) in [
            key.as_str(),
            &n.to_string(),
            &row.matches.to_string(),
            &v1,
            &v2,
            &example,
        ]
        .into_iter()
        .enumerate()
        {
            if k == 1 && share {
                continue;
            }
            let color = if k == 5 {
                INFO
            } else if k == 4 && matches!(p.topic, Conversions | Spacing) && row.eligible < 10 {
                DIM
            } else {
                TEXT
            };
            c.label(
                cols[k],
                y + 3,
                cols[if share && k == 0 { 2 } else { k + 1 }] - cols[k] - 4,
                v,
                if k == 0 { -14 } else { 14 },
                color,
            );
        }
        if matches!(p.topic, Conversions | Spacing) {
            let width = (cols[5] - cols[4] - 16).max(1);
            let length = |count: usize| (width as usize * count / n) as i32;
            c.fill([cols[4], y + 26, width, 3], LINE);
            c.fill([cols[4], y + 26, length(row.eligible), 3], DIM);
            c.fill([cols[4], y + 26, length(row.follows), 3], INFO);
            if inside([cols[4], y, width, PITCH], c.hover) {
                distribution = Some(format!(
                    "{}    {} followed up    {} without follow-up    {} excluded    {}",
                    key,
                    row.follows,
                    row.eligible - row.follows,
                    n - row.eligible,
                    row.diagnostics(p.topic)
                ));
            }
        } else if share {
            let width = (cols[5] - cols[4] - 16).max(1);
            c.fill([cols[4], y + 26, width, 3], LINE);
            c.fill(
                [
                    cols[4],
                    y + 26,
                    (width as usize * n / r.total).max(1) as i32,
                    3,
                ],
                INFO,
            );
        } else {
            let bar = cols[2] - cols[1] - 14;
            c.fill(
                [cols[1], y + 26, (bar as usize * n / peak).max(1) as i32, 3],
                LILAC,
            );
        }
        c.hits.push((b, Pattern(Change::Focus(i))));
        if let Some(hash) = a.facts[&s.id].patterns.capture {
            let open = [cols[5], y, cols[6] - cols[5], PITCH];
            c.hits.push((open, Pattern(Change::Open(hash, j, frame))));
        }
    }
    if r.rows.len() > visible {
        let height = visible as i32 * PITCH;
        let thumb = (height * visible as i32 / r.rows.len() as i32).max(8);
        let dy = (height - thumb) * p.offset as i32 / (r.rows.len() - visible) as i32;
        c.fill([c.w - EDGE - 3, top + 24, 3, height], LINE);
        c.fill([c.w - EDGE - 3, top + 24 + dy, 3, thumb], DIM);
    }
    distribution.or_else(|| hover.and_then(|i| evidence::reference(a, &r.rows[i].0)))
}

fn example(a: &App, c: &mut Canvas, r: &Report, i: usize, y: i32, hover: Option<String>) {
    let p = &a.patterns;
    let (key, row) = &r.rows[i];
    let at = p.current(key, row);
    let (slot, index, frame) = row.examples[at];
    let s = &a.slots[slot];
    let data = &a.facts[&s.id].patterns;
    let w = c.w - EDGE * 2;
    let name = s.name.trim_end_matches(".sav");
    let [mine, theirs] = pair(s);
    c.fill([EDGE, y, w, 1], LINE);
    let info = format!(
        "Example {} of {}    {name} f{frame}    {mine} vs {theirs}    v{}    {}",
        at + 1,
        row.examples.len(),
        s.version,
        files::short_date(s.date)
    );
    c.label(EDGE, y + 3, w, &info, -14, TEXT);
    if let Some(e) = evidence::describe(s, data, p.topic, index, frame) {
        c.label(
            EDGE,
            y + 26,
            w,
            &format!("{}    {}", e.window, e.outcome),
            13,
            INFO,
        );
        c.label(EDGE, y + 47, w, &e.setup, 14, TEXT);
    }
    let hint = hover.unwrap_or_else(|| {
        if p.pin.is_some() && matches!(p.topic, Conversions | Spacing) {
            row.diagnostics(p.topic)
        } else if p.topic == Spacing {
            "Gap relative to starting distance. Follow-ups require a new move and more damage within 60 continuous hit-reaction frames.".into()
        } else if p.topic == Conversions || p.pin.is_some() {
            p.topic.details().1.into()
        } else {
            String::new()
        }
    });
    if !hint.is_empty() {
        c.label(EDGE, y + 68, w, &hint, 13, DIM);
    }
    let Some(hash) = data.capture else { return };
    let y = y + 96;
    let mut x = EDGE;
    for (title, width, change) in [
        ("Open example", 134, Change::Open(hash, index, frame)),
        ("Previous", 88, Change::Previous(i)),
        ("Next", 68, Change::Next(i)),
        ("Pin example", 112, Change::Pin(i)),
        (
            "Save drill",
            106,
            Change::Drill(p.topic, hash, index, frame),
        ),
        ("Copy recipe", 119, Change::Recipe(i)),
        ("Copy for coach", 137, Change::Copy),
    ] {
        if row.examples.len() > 1 || !matches!(change, Change::Previous(_) | Change::Next(_)) {
            let b = [x, y, width, 32];
            match change {
                Change::Open(..) => c.button(b, title, Pattern(change), true),
                Change::Drill(..) => c.button(b, title, Pattern(change), false),
                _ => c.quiet(b, title, Pattern(change)),
            }
            x += width + 7;
        }
    }
}

pub(in crate::ui) fn paint(a: &mut App, c: &mut Canvas) {
    controls(a, c);
    if let Some(field) = a.patterns.picker {
        return picker(a, c, field);
    }
    if a.patterns.session {
        return session::paint(a, c);
    }
    let r = Report::build(a);
    coverage(c, &r, a.patterns.topic);
    if r.rows.is_empty() {
        return empty(c, &r, &a.patterns);
    }
    let active = a.patterns.active(&r);
    let top = insight(a, c, &r, active);
    let bottom = c.h - 172;
    let hover = table(a, c, &r, active, top, bottom);
    example(a, c, &r, active, bottom, hover);
}
