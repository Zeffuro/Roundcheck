use super::*;
pub(super) fn replays(a: &mut App, c: &mut Canvas) {
    let rows = a.filtered();
    let n = rows.len();
    c.fill([0, 64, SIDEBAR, c.h - 100], PANEL);
    c.fill([SIDEBAR - 1, 64, 1, c.h - 100], LINE);
    filters::bar(a, c, n);
    let pitch = 58;
    c.quiet([12, 144, 104, 28], "History", Tab(Section::History));
    c.segment(
        [122, 144, 126, 28],
        "Rematches",
        Review(review::Change::Group),
        a.review.groups,
    );
    c.segment(
        [254, 144, SIDEBAR - 266, 28],
        &format!(
            "Pinned  {}",
            a.slots.iter().filter(|s| s.review.pinned).count()
        ),
        Review(review::Change::OnlyPins),
        a.review.only_pins,
    );
    let top = 178;
    let footer = 38;
    a.visible = ((c.h - top - footer) / pitch).max(1) as usize;
    a.first = a.first.min(n.saturating_sub(a.visible));
    for (row, &j) in rows.iter().skip(a.first).take(a.visible).enumerate() {
        let s = &a.slots[j];
        let y = top + row as i32 * pitch;
        let b = [14, y, SIDEBAR - 29, pitch - 5];
        let active = j == a.selected;
        if active || inside(b, c.hover) {
            c.fill(b, if active { ACTIVE } else { HOVER });
        }
        if s.review.pinned {
            c.center([0, y + 15, 17, 22], "★", -13, WARNING);
        } else if active {
            c.fill([7, y, 3, b[3]], INFO);
        }
        c.fill([14, y + pitch - 3, b[2], 1], LINE);
        let matchup = s.chars.join(" vs ");
        let side = s.local_side();
        for (seat, color) in [LIME, LILAC].into_iter().enumerate() {
            let left = 19 + seat as i32 * 42;
            let mine = side == Some(seat);
            if mine {
                c.fill([left - 1, y + 5, 41, 46], PRIMARY);
            }
            a.portraits.draw(
                c,
                &s.chars[seat],
                left,
                y + 6,
                39,
                if mine { PRIMARY } else { color },
            );
            if mine {
                c.fill([left, y + 38, 39, 13], PRIMARY);
                c.center([left, y + 37, 39, 14], "YOU", -11, BG);
            }
        }
        let text = 109;
        let fact = a.facts.get(&s.id);
        let live = a.auto.has_clip(&s.id);
        let badge = filters::badge(s, fact, false);
        let checks = !a.preview && s.path.is_some() && (inside(b, c.hover) || a.batch.count() > 0);
        let right = SIDEBAR - 46;
        c.label(
            text,
            y + 3,
            right - text - if badge.is_empty() { 0 } else { 42 },
            &matchup,
            if matchup.len() > 21 { -13 } else { -15 },
            if active { LIME } else { TEXT },
        );
        if !badge.is_empty() {
            c.center(
                [right - 42, y + 4, 42, 21],
                &badge,
                -13,
                if badge.starts_with('W') { LIME } else { LILAC },
            );
        }
        let date = files::short_date(s.date);
        let name = s.name.trim_end_matches(".sav");
        let group = review::group_label(a, j);
        if group.is_none() {
            c.label(
                text,
                y + 25,
                right - text - if fact.is_some() || live { 36 } else { 0 },
                &format!("{name}    {date}"),
                13,
                DIM,
            );
        }
        if group.is_none() && (fact.is_some() || live) {
            c.center(
                [right - 36, y + 26, 30, 20],
                if live {
                    "Live"
                } else if fact.is_some_and(|f| f.video) {
                    "Vid"
                } else {
                    "Log"
                },
                -12,
                DIM,
            );
        }
        let who = match side {
            Some(0) => "You play P1",
            Some(1) => "You play P2",
            _ => "Side unknown",
        };
        c.commands.push((
            format!("{name}    {matchup}    {who}    {badge}"),
            Select(j),
            active,
        ));
        c.hits.push((b, Select(j)));
        if let Some(title) = group {
            let rect = [text - 3, y + 24, right - text + 3, 28];
            let expand = Review(review::Change::Expand(j));
            c.label(text, y + 26, right - text, &title, -13, INFO);
            c.commands
                .push((format!("Toggle set   {title}"), expand, false));
            c.hits.push((rect, expand));
        }
        if checks {
            let checked = a.batch.checked(s);
            let area = [right, y + 5, 31, 42];
            let rect = [right + 5, y + 16, 20, 20];
            c.panel(
                rect,
                if checked { LIME } else { BG },
                if checked || inside(area, c.hover) {
                    LIME
                } else {
                    DIM
                },
            );
            if checked {
                c.center(rect, "✓", -15, BG);
            }
            if !a.playback.running() {
                c.hits.push((area, Check(j)));
            }
        }
    }
    if n == 0 && !a.slots.is_empty() {
        c.label(22, 212, 260, "No matches for these filters", -16, TEXT);
        c.label(22, 243, 260, "Your current replay stays open.", 14, DIM);
        c.button(
            [22, 285, 150, 34],
            "Reset filters",
            Filter(filters::Key::Reset),
            false,
        );
    }
    if n > a.visible {
        let h = a.visible as i32 * pitch;
        c.fill(
            [
                SIDEBAR - 8,
                top + h * a.first as i32 / n as i32,
                3,
                (h * a.visible as i32 / n as i32).max(6),
            ],
            DIM,
        )
    }
    let x = SIDEBAR + 26;
    let w = c.w - x - 26;
    let Some(s) = a.slots.get(a.selected) else {
        if a.scan.is_some() {
            c.label(x, 132, w, "Reading replays…", -24, TEXT);
            c.label(
                x,
                179,
                w,
                "Checking saves and matching local frame logs.",
                16,
                DIM,
            );
            return;
        }
        c.label(x, 132, w, "Your replay library", -26, TEXT);
        c.label(
            x,
            187,
            w,
            "Open a REP save or link its folder to pick up new matches.",
            17,
            DIM,
        );
        c.label(
            x,
            222,
            w,
            "Leave Roundcheck open while you play. Press Enter to review.",
            16,
            DIM,
        );
        c.button([x, 285, 150, 42], "Open replay", Open, true);
        c.button([x + 162, 285, 140, 42], "Try preview", Preview, false);
        c.button(
            [x + 315, 285, 159, 42],
            "Quick start",
            SettingsPage(4),
            false,
        );
        return;
    };
    c.label(
        x,
        81,
        w - 400,
        &format!("{}    v{}", s.name.trim_end_matches(".sav"), s.version),
        -14,
        DIM,
    );
    c.button(
        [c.w - 426, 75, 137, 34],
        "Review   ›",
        Tab(Section::FrameLog),
        true,
    );
    c.dropdown(
        [c.w - 279, 75, 116, 34],
        &filters::badge(s, a.facts.get(&s.id), true),
        Menu(menu::Kind::Score),
    );
    c.dropdown(
        [c.w - 155, 75, 129, 34],
        "Export & files",
        Menu(menu::Kind::Files),
    );
    let half = (w - 14) / 2;
    for (i, color) in [LIME, LILAC].into_iter().enumerate() {
        let left = x + i as i32 * (half + 14);
        let b = [left, 124, half, 80];
        let mine = s.local_side() == Some(i);
        if inside(b, c.hover) {
            c.fill(b, HOVER);
        }
        c.fill([left, 128, 3, 72], if mine { color } else { LINE });
        a.portraits.draw(c, &s.chars[i], left + 7, 130, 68, color);
        c.label(
            left + 87,
            133,
            half - 95,
            &format!(
                "P{}    {}",
                i + 1,
                if s.local_side().is_none() {
                    "SET MY SIDE"
                } else if !mine {
                    "OPPONENT"
                } else if !s.review.manual_side {
                    "YOUR SIDE (AUTO)"
                } else {
                    "YOUR SIDE"
                }
            ),
            -13,
            color,
        );
        c.label(left + 87, 155, half - 95, &s.chars[i], -24, TEXT);
        c.hits.push((b, Side(i)))
    }
    if a.linked_log().is_some() {
        review::highlights(a, c, x, w)
    } else {
        timeline::paint(a, c, x, w, s.review.side);
    }
    c.segment(
        [x + w - 293, 444, 94, 31],
        if s.review.pinned {
            "★ Pinned"
        } else {
            "☆ Pin"
        },
        Review(review::Change::Pin),
        s.review.pinned,
    );
    c.button(
        [x + w - 193, 444, 92, 31],
        "Find",
        Search(search::Mode::Jump),
        false,
    );
    c.button(
        [x + w - 95, 444, 95, 31],
        "Feedback",
        Tab(Section::Feedback),
        false,
    );
    c.label(
        x,
        446,
        w - 320,
        &a.note_frame.map_or_else(
            || format!("Match notes    {}", s.review.notes.len()),
            |f| format!("Draft    Input {f}"),
        ),
        -18,
        TEXT,
    );
    c.fill([x, 482, w, 1], LINE);
    c.fill([x, 497, w - 136, 42], PANEL);
    c.fill([x, 538, w - 136, 1], LINE);
    c.button([x + w - 124, 497, 110, 42], "Add note", Add, false);
    if s.review.notes.is_empty() {
        c.label(
            x + 19,
            544,
            w - 38,
            if a.linked_log().is_some() {
                "Ctrl+N to write a note at this frame"
            } else {
                "Select a frame and press Ctrl+N to write a note."
            },
            14,
            DIM,
        );
    }
    for (j, (i, (frame, note))) in s
        .review
        .notes
        .iter()
        .enumerate()
        .rev()
        .skip(a.notes_at)
        .enumerate()
    {
        let y = 541 + j as i32 * 33;
        if y + 31 > c.h - 47 {
            break;
        }
        c.label(x + 19, y, 95, &format!("f {frame}"), -14, LIME);
        c.label(x + 120, y, w - 144, note, 15, TEXT);
        c.hits.push(([x + 12, y, w - 24, 31], Note(i)))
    }
}
