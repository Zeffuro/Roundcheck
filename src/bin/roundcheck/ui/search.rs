use super::*;
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Help,
    Jump,
    Drill(usize),
    Question,
    Reference,
}
#[derive(Default)]
pub(super) struct Search {
    pub mode: Option<Mode>,
    value: String,
    pub at: usize,
    pub question: String,
    pub reference: String,
}
impl Search {
    pub fn begin(&mut self, mode: Mode, value: String) {
        self.mode = Some(mode);
        self.at = 0;
        self.value = value;
    }
    pub fn active(&self) -> bool {
        self.mode.is_some()
    }
}
fn results(a: &App) -> Vec<(String, Action)> {
    let q = a.search.value.trim().to_lowercase();
    let mut out = vec![];
    let mut offer = |label: String, action: Action| {
        if label.to_lowercase().contains(&q) {
            out.push((label, action))
        }
    };
    if let Some(frame) = q.strip_prefix('f').and_then(|f| f.parse::<u32>().ok()) {
        if let Some(log) = &a.log {
            if let Some(i) = log.samples.iter().position(|s| s.frame == frame) {
                offer(format!("Go to f{frame}"), Action::LogJump(i as u32));
            }
        } else if frame <= a.last_frame() {
            offer(format!("Go to f{frame}"), Action::Jump(frame));
        }
    }
    for (label, section) in [
        ("Review", Section::FrameLog),
        ("Library", Section::Replays),
        ("Trends", Section::Patterns),
        ("Practice", Section::Practice),
        ("History", Section::History),
        ("Settings", Section::Settings),
        ("Dustloop moves", Section::Moves),
        ("Usage", Section::Usage),
        ("Feedback", Section::Feedback),
    ] {
        offer(label.into(), Action::Tab(section))
    }
    offer(
        "Check for updates".into(),
        Action::Setup(setup::Change::Check),
    );
    if !q.is_empty() {
        for (seat, meter) in a.meter.data.moves.iter().enumerate() {
            for row in &meter.rows {
                if !row.indices.is_empty() {
                    let j = usage::jump_frame(&row.indices, a.sample as u32);
                    offer(
                        format!("P{}    {}    Next occurrence", seat + 1, row.label),
                        Action::LogJump(j),
                    );
                }
            }
        }
        for (i, s) in a.slots.iter().enumerate() {
            offer(
                format!(
                    "{}    {}    {}",
                    s.name,
                    s.chars.join(" vs "),
                    files::date(s.date)
                ),
                Action::Select(i),
            );
        }
    }
    out
}
pub(super) fn input(a: &mut App, hwnd: HWND, msg: u32, key: u16) -> Outcome<()> {
    let Some(mode) = a.search.mode else {
        return Ok(());
    };
    if msg == WM_CHAR {
        if let Some(ch) = char::from_u32(u32::from(key))
            && !ch.is_control()
            && a.search.value.len() < 600
        {
            a.search.value.push(ch);
            a.search.at = 0;
        }
        return Ok(());
    }
    if msg != WM_KEYDOWN {
        return Ok(());
    }
    match key {
        VK_ESCAPE => a.search.mode = None,
        VK_RETURN if mode == Mode::Help => a.search.mode = None,
        VK_RETURN => {
            let value = a.search.value.trim().to_owned();
            match mode {
                Mode::Drill(i) => a.practice.edit(a.preview, i, value)?,
                Mode::Question => a.search.question = value,
                Mode::Reference => a.search.reference = value,
                Mode::Jump => {
                    let (_, action) = results(a).get(a.search.at).cloned().ok_or("No matches.")?;
                    a.search.mode = None;
                    if matches!(action, Action::Select(_)) {
                        a.click(hwnd, Action::Tab(Section::Replays))?;
                        if let Action::Select(i) = action
                            && !a.filtered().contains(&i)
                        {
                            a.change_filter(filters::Key::Reset);
                        }
                    }
                    return a.click(hwnd, action);
                }
                _ => {}
            }
            a.search.mode = None;
        }
        VK_UP => a.search.at = a.search.at.saturating_sub(1),
        VK_DOWN => a.search.at = (a.search.at + 1).min(results(a).len().saturating_sub(1)),
        VK_BACK => {
            a.search.value.pop();
            a.search.at = 0
        }
        VK_A if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => {
            a.search.value.clear();
            a.search.at = 0;
        }
        VK_V if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => {
            let text =
                clipboard::read_link(hwnd).map_err(|_| "Copy a short line of text first.")?;
            a.search.value.extend(
                text.chars()
                    .filter(|ch| !ch.is_control())
                    .take(600usize.saturating_sub(a.search.value.chars().count())),
            );
            a.search.at = 0;
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn paint(a: &App, c: &mut Canvas) {
    let Some(mode) = a.search.mode else { return };
    c.hits.clear();
    access::labels::restart();
    let x = (c.w - 696) / 2;
    c.panel([x - 18, 87, 732, 448], PANEL, INFO);
    let title = match mode {
        Mode::Jump => "Jump to a replay, character, move, page or frame (f120)",
        Mode::Help => "Keyboard and evidence",
        Mode::Reference => "Filter Dustloop by move name or command",
        Mode::Question => "Question to include when copying feedback",
        Mode::Drill(i) => practice::FIELDS[i],
    };
    c.label(x, 105, 602, title, -18, TEXT);
    c.button(
        [x + 617, 103, 74, 30],
        "Close",
        Action::Search(Mode::Help),
        false,
    );
    if mode == Mode::Help {
        for (i,line) in [
      "Ctrl K    Jump     F10    Commands     Tab    Focus     Enter    Activate     Ctrl Tab    Next page",
      "Library     ↑ ↓ select     Space check     Shift click range     R result     Enter review",
      "Review     ← → step     Space play     Wheel on the inspector scrolls the list",
      "Esc    Back or cancel    Ctrl N    Note     F5    Rescan saves     F6    Refresh artwork",
      "Inputs show attempts. Moves count observed starts. States include unknowns.",
      "Guard shows changes after blocking. HP drops may include chip. Check the footage.",
      "KO totals can be partial. Only a verified result counts in automatic win rates.",
      "Graph     B Burst    W Wall break    S Super    DI Install    HP Drop    KO Knockout",
      "Cyan P1    Coral P2    Yellow ticks mark gaps. Video sync is approximate.",
      "Estimates    Gold startup, green active, white gap, grey recovery. Blue guard, coral hit.",
    ].iter().enumerate(){c.label(x,150+36*i as i32,696,line,15,if i<4{TEXT}else{DIM})}
        return;
    }
    c.fill([x, 150, 690, 39], BG);
    let start = a
        .search
        .value
        .char_indices()
        .rev()
        .nth(65)
        .map_or(0, |(i, _)| i);
    c.label(
        x + 10,
        156,
        670,
        &format!("{}│", &a.search.value[start..]),
        18,
        TEXT,
    );
    if mode == Mode::Jump {
        let list = results(a);
        if list.is_empty() {
            c.label(
                x,
                208,
                685,
                "No matches. Try REP, a command or f followed by a frame.",
                15,
                DIM,
            );
        }
        let first = a.search.at.saturating_sub(7);
        for (i, (label, _)) in list.iter().enumerate().skip(first).take(8) {
            let y = 200 + 36 * (i - first) as i32;
            let b = [x, y, 690, 34];
            if i == a.search.at || inside(b, c.hover) {
                c.fill(b, ACTIVE);
            }
            c.label(x + 10, y + 5, 665, label, 15, TEXT);
            c.hits.push((b, Action::SearchItem(i)));
        }
    }
    c.label(
        x,
        494,
        690,
        "Enter to confirm    Esc to cancel    Ctrl V to paste    Ctrl A to clear",
        14,
        DIM,
    );
}
