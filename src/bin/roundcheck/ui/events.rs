use super::*;

fn r_edge(hwnd: HWND, d: i32) -> i32 {
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect);
    }
    rect.right - px(350, d)
}
fn space_action(
    tab: Section,
    repeat: bool,
    selected: Option<usize>,
    video: bool,
) -> Option<Action> {
    match (tab, repeat) {
        (Section::Replays, false) => selected.map(Action::Check),
        (Section::FrameLog, false) if video => Some(Action::TogglePlay),
        _ => None,
    }
}

pub fn event(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if msg == WM_GETOBJECT {
        return access::object(hwnd, wp, lp);
    }
    if msg == WM_DESTROY {
        access::shutdown(hwnd);
    }
    APP.with(|cell| {
        let mut state = cell.try_borrow_mut().ok()?;
        dispatch(state.as_mut()?, hwnd, msg, wp, lp)
    })
}

fn dispatch(a: &mut App, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let d = dpi(hwnd);
    if matches!(
        msg,
        WM_CAPTURECHANGED | WM_CANCELMODE | WM_SIZE | WM_KILLFOCUS
    ) || (msg == WM_ACTIVATEAPP && wp == 0)
    {
        a.pressed = None;
    }
    let point = (lp as i16 as i32 * 96 / d, (lp >> 16) as i16 as i32 * 96 / d);
    if a.drag.is_some()
        && matches!(
            msg,
            WM_MOUSEMOVE
                | WM_LBUTTONUP
                | WM_CANCELMODE
                | WM_CAPTURECHANGED
                | WM_SIZE
                | WM_KEYDOWN
                | WM_MOUSEWHEEL
        )
    {
        if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP) {
            a.scrub(hwnd, point.0);
            if a.tab == Section::FrameLog {
                view::editor(a, hwnd);
            }
        }
        if msg != WM_MOUSEMOVE && msg != WM_MOUSEWHEEL && msg != WM_KEYDOWN {
            a.drag = None;
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
        }
        if msg != WM_SIZE {
            return Some(0);
        }
    }
    if a.search.active()
        && !(msg == WM_KEYDOWN && wp == VK_BROWSER_BACK as usize)
        && matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_MOUSEWHEEL)
    {
        let close = msg == WM_KEYDOWN
            && wp == VK_RETURN as usize
            && matches!(a.focus, Some((_, Action::Search(_))));
        a.focus = None;
        if close {
            a.search.mode = None;
        } else if let Err(e) = search::input(a, hwnd, msg, wp as u16) {
            a.status = e;
        }
        view::editor(a, hwnd);
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        return Some(0);
    }
    let back = msg == WM_APPCOMMAND && ((lp >> 16) & 0xfff) == 1
        || msg == WM_XBUTTONUP && wp >> 16 == 1
        || msg == WM_KEYDOWN && wp == VK_BROWSER_BACK as usize;
    let action = match msg {
        _ if back && a.search.active() => {
            a.search.mode = None;
            None
        }
        _ if back => Some(Action::Review(review::Change::Back)),
        WM_COMMAND if lp == a.editor as isize && wp >> 16 == 0x300 => {
            if unsafe { GetWindowTextLengthW(a.editor) } == 0 {
                a.note_frame = None;
            } else if a.note_frame.is_none() {
                a.note_frame = Some(a.frame);
            }
            None
        }
        WM_PAINT => {
            access::begin(hwnd);
            let mut buffer = a.video_surface.take();
            a.hits = Canvas::paint(hwnd, a.hover, &mut buffer, |c| view::paint(a, c));
            if a.player.playing() {
                a.video_surface = buffer;
            }
            access::paint(hwnd, a);
            unsafe {
                InvalidateRect(a.editor, std::ptr::null(), 1);
            }
            return Some(0);
        }
        WM_CTLCOLOREDIT => {
            unsafe {
                SetTextColor(wp as _, color(TEXT));
                SetBkColor(wp as _, color(BG));
            }
            return Some(a.brush as isize);
        }
        access::REQUEST => {
            if wp == 0 {
                unsafe {
                    SetFocus(hwnd);
                }
                return Some(0);
            }
            let Some((b, action)) = access::target(a, wp) else {
                return Some(0);
            };
            if lp == 0 {
                if let Action::SearchItem(i) = action {
                    a.search.at = i;
                }
                a.focus = Some((b, action));
                unsafe {
                    SetFocus(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                return Some(0);
            }
            if matches!(action, Action::Menu(_) | Action::NotationMenu) {
                menu::pick(a, hwnd, action, b)
            } else {
                Some(action)
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            unsafe {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            return None;
        }
        WM_ENTERSIZEMOVE => {
            a.resume_on_resize = a.player.playing();
            if a.resume_on_resize {
                a.player.toggle();
            }
            return Some(0);
        }
        WM_EXITSIZEMOVE => {
            if std::mem::take(&mut a.resume_on_resize)
                && !a.player.playing()
                && unsafe { IsIconic(hwnd) } == 0
            {
                a.player.toggle();
            }
            None
        }
        WM_SIZE | WM_DPICHANGED => {
            if msg == WM_SIZE && wp == SIZE_MINIMIZED as usize {
                if a.player.playing() {
                    a.player.toggle();
                }
            } else {
                a.resize_editor(d);
            }
            None
        }
        WM_TIMER if wp == 6 => {
            let clip = a.clip.poll();
            let setup_changed = a.setup.poll() || clip.is_some();
            if let Some(status) = clip {
                a.status = status;
                if a.finish_clip {
                    unsafe {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    return Some(0);
                }
            }
            let changed = match a.tick_auto(hwnd) {
                Ok(changed) => changed,
                Err(e) => {
                    a.auto.fail(e.clone());
                    a.status = e;
                    true
                }
            };
            if a.auto.close_ready() {
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                return Some(0);
            }
            if !a.watch_changes() && !changed && !setup_changed {
                return Some(0);
            }
            None
        }
        WM_TIMER if wp == 7 => {
            unsafe {
                KillTimer(hwnd, 7);
            }
            a.show_tip = true;
            unsafe {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            return Some(0);
        }
        windows_sys::Win32::UI::Controls::WM_MOUSELEAVE => {
            a.hover = (-1, -1);
            a.show_tip = false;
            a.pressed = None;
            unsafe {
                KillTimer(hwnd, 7);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            return Some(0);
        }
        WM_TIMER if wp == 1 => {
            a.poll(hwnd);
            if a.scan.is_none() {
                a.open_startup_log();
            }
            None
        }
        WM_TIMER if wp == 2 => {
            a.portraits.poll(hwnd, &mut a.status);
            return Some(0);
        }
        WM_TIMER if wp == 4 => {
            a.status = a.poll_checked(hwnd)?;
            None
        }
        WM_TIMER if wp == 3 => {
            if !a.reference.poll(hwnd) {
                return Some(0);
            }
            if a.tab == Section::Feedback {
                a.status = match a.reference.lookup_label() {
                    Some("Loading…") => "Loading matchup data from Dustloop.",
                    Some(_) => "One or more lists unavailable. Open Dustloop to retry.",
                    None => {
                        "Dustloop lists ready. The coaching summary now includes move references."
                    }
                }
                .into();
            }
            None
        }
        WM_LBUTTONDOWN => {
            a.focus = None;
            a.pressed = None;
            a.show_tip = false;
            unsafe {
                KillTimer(hwnd, 7);
            }
            let &(b, action) = a.hits.iter().rev().find(|(b, _)| inside(*b, point))?;
            if (a.scan.is_some() && action != Action::Stop)
                || unsafe { GetForegroundWindow() } != hwnd
            {
                return Some(0);
            }
            if action == Action::Seek {
                unsafe {
                    SetFocus(hwnd);
                    SetCapture(hwnd);
                }
                a.drag = Some(b);
                a.scrub(hwnd, point.0);
                if a.tab == Section::FrameLog {
                    view::editor(a, hwnd);
                }
            } else {
                a.pressed = Some(action);
            }
            return Some(0);
        }
        WM_LBUTTONUP => {
            let pressed = a.pressed.take()?;
            let (bounds, action) = *a.hits.iter().rev().find(|(b, _)| inside(*b, point))?;
            if action != pressed || unsafe { GetForegroundWindow() } != hwnd {
                return Some(0);
            }
            unsafe { SetFocus(hwnd) };
            match action {
                Action::Menu(_) | Action::NotationMenu => menu::pick(a, hwnd, action, bounds),
                Action::Select(i)
                    if !a.preview && unsafe { GetKeyState(VK_CONTROL as i32) } < 0 =>
                {
                    Some(Action::Check(i))
                }
                Action::Select(i) | Action::Check(i)
                    if !a.preview && unsafe { GetKeyState(VK_SHIFT as i32) } < 0 =>
                {
                    Some(Action::Range(i))
                }
                _ => Some(action),
            }
        }
        WM_MOUSEMOVE => {
            let hit = |p| a.hits.iter().rev().find(|(b, _)| inside(*b, p)).copied();
            let old = hit(a.hover);
            let new = hit(point);
            if new.is_some() {
                unsafe {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
            }
            if a.hover == (-1, -1) {
                unsafe {
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
            }
            if old != new {
                a.show_tip = false;
                unsafe {
                    KillTimer(hwnd, 7);
                    if new.is_some() {
                        SetTimer(hwnd, 7, 550, None);
                    }
                }
            }
            a.hover = point;
            if old == new && !matches!(new, Some((_, Action::Seek))) {
                return Some(0);
            }
            None
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            unsafe {
                ScreenToClient(hwnd, &mut p);
            }
            let steps = -((wp >> 16) as i16 as i32) / 120;
            if a.tab == Section::FrameLog && p.x >= r_edge(hwnd, d) {
                a.review.scroll(steps * 3)
            } else if a.tab == Section::Usage {
                let mut r = RECT::default();
                unsafe { GetClientRect(hwnd, &mut r) };
                a.reference.pages[usize::from(p.x >= r.right / 2)].scroll(steps * 3);
            } else {
                a.scroll(steps * 3, p.x < px(view::SIDEBAR, d));
                if a.tab == Section::FrameLog {
                    a.positioned = true;
                    if let Some(log) = &a.log {
                        a.review.follow(log, a.sample);
                    }
                    a.sync_cursor();
                    a.seek_player();
                }
            }
            None
        }
        WM_SYSKEYDOWN | WM_KEYDOWN if wp == VK_F10 as usize => menu::pick(
            a,
            hwnd,
            Action::Menu(menu::Kind::Commands),
            [20, 64, 100, 0],
        ),
        WM_KEYDOWN => {
            let n = a.slots.len();
            if wp == VK_RETURN as usize && a.focus.is_some_and(|hit| !a.hits.contains(&hit)) {
                a.focus = None;
                return Some(0);
            }
            match wp as u16 {
                VK_TAB if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => Some(view::cycle(
                    a.tab,
                    unsafe { GetKeyState(VK_SHIFT as i32) } < 0,
                )),
                VK_TAB if !a.hits.is_empty() => {
                    let n = a.hits.len();
                    let reverse = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
                    let current = a
                        .focus
                        .and_then(|hit| a.hits.iter().position(|v| *v == hit));
                    a.focus = Some(
                        a.hits[match current {
                            None if reverse => n - 1,
                            None => 0,
                            Some(i) if reverse => (i + n - 1) % n,
                            Some(i) => (i + 1) % n,
                        }],
                    );
                    unsafe {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return Some(0);
                }
                VK_K if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => {
                    Some(Action::Search(search::Mode::Jump))
                }
                VK_ESCAPE => Some(Action::Review(review::Change::Back)),
                VK_N if unsafe { GetKeyState(VK_CONTROL as i32) } < 0
                    && unsafe { IsWindowVisible(a.editor) } != 0 =>
                {
                    unsafe {
                        SetFocus(a.editor);
                    }
                    return Some(0);
                }
                VK_F1 => Some(Action::Search(search::Mode::Help)),
                VK_A if a.tab == Section::Replays
                    && !a.preview
                    && unsafe { GetKeyState(VK_CONTROL as i32) } < 0 =>
                {
                    Some(Action::CheckAll)
                }
                VK_R if a.tab == Section::Replays => {
                    menu::pick(a, hwnd, Action::Menu(menu::Kind::Score), [335, 75, 120, 34])
                }
                VK_RETURN if let Some((b, action)) = a.focus.filter(|hit| a.hits.contains(hit)) => {
                    if matches!(action, Action::Menu(_) | Action::NotationMenu) {
                        menu::pick(a, hwnd, action, b)
                    } else {
                        Some(action)
                    }
                }
                VK_RETURN if a.tab == Section::Replays => Some(Action::Tab(Section::FrameLog)),
                VK_F5 if a.tab == Section::Replays => Some(Action::Refresh),
                VK_F6 => {
                    a.portraits.refresh(hwnd, true, true);
                    None
                }
                VK_LEFT | VK_RIGHT if a.tab == Section::Replays => {
                    Some(Action::Step(if wp == VK_LEFT as usize { -1 } else { 1 }))
                }
                VK_LEFT | VK_RIGHT if a.tab == Section::FrameLog => {
                    Some(Action::Scroll(if wp == VK_LEFT as usize { -1 } else { 1 }))
                }
                VK_SPACE => {
                    let selectable = a.tab == Section::Replays
                        && !a.preview
                        && !a.playback.running()
                        && a.filtered().contains(&a.selected);
                    space_action(
                        a.tab,
                        lp & (1 << 30) != 0,
                        selectable.then_some(a.selected),
                        a.player.visible(),
                    )
                }
                VK_UP | VK_DOWN => {
                    let dir = if wp == VK_UP as usize { -1 } else { 1 };
                    if a.tab == Section::Replays && n > 0 {
                        a.neighbor(dir).map(Action::Select)
                    } else {
                        Some(Action::Scroll(dir as i32))
                    }
                }
                _ => return None,
            }
        }
        WM_DESTROY => {
            a.auto.stop();
            a.close_player();
            a.playback.stop();
            unsafe {
                DeleteObject(a.font);
                DeleteObject(a.brush);
            }
            return Some(0);
        }
        _ => return None,
    };
    if msg != WM_MOUSEMOVE {
        if action.is_some() {
            a.focus = None;
        }
        a.hits.clear();
    }
    if let Some(action) = action
        && let Err(e) = a.click(hwnd, action)
    {
        a.status = e
    }
    view::editor(a, hwnd);
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
    Some(0)
}

#[test]
fn space_marks_once_and_preserves_video_playback() {
    use Section::*;
    assert!(space_action(Replays, false, Some(4), false) == Some(Action::Check(4)));
    assert!(space_action(Replays, true, Some(4), false).is_none());
    assert!(space_action(Replays, false, None, false).is_none());
    assert!(space_action(FrameLog, false, Some(4), true) == Some(Action::TogglePlay));
    assert!(space_action(FrameLog, false, Some(4), false).is_none());
    assert!(space_action(Settings, false, Some(4), false).is_none());
}
