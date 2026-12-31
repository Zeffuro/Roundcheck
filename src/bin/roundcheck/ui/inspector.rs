use super::sync::times;
use super::*;
use Action::*;

fn closest(times: &[f64], t: f64) -> usize {
    let idx = times.partition_point(|&s| s <= t);
    if idx == 0 || idx < times.len() && times[idx] - t < t - times[idx - 1] {
        idx
    } else {
        idx - 1
    }
}

fn opening_sample(log: &log::Log, current: usize, positioned: bool) -> usize {
    if positioned {
        return current;
    }
    if current != 0 && log.samples.get(current).is_none_or(|s| s.seconds > 0.) {
        return current;
    }
    let mut neutral = None;
    for (i, s) in log.samples.iter().enumerate() {
        if s.round == 0 || s.frame == 0 || s.action.iter().any(|a| a == "CmnActEntryWait") {
            continue;
        }
        if neutral.is_some_and(|(_, round)| s.round != round) {
            break;
        }
        neutral.get_or_insert((i, s.round));
        if s.action
            .iter()
            .any(|a| !matches!(a.as_str(), "CmnActStand" | "Unknown action" | ""))
        {
            return i;
        }
    }
    neutral.map_or(current, |(i, _)| i)
}

impl App {
    pub(super) fn auto_video(&mut self, hwnd: HWND) {
        if self.player.can_auto_open()
            && self.recording_csv.is_some()
            && self.linked_log().is_some()
            && let Err(message) = self.open_video(hwnd, true)
        {
            self.status = message;
        }
    }

    pub(super) fn video(&mut self, hwnd: HWND) -> Outcome<()> {
        if self.player.visible() {
            self.player.hide();
            self.close_player();
            return Ok(());
        }
        self.open_video(hwnd, false)
    }

    fn open_video(&mut self, hwnd: HWND, automatic: bool) -> Outcome<()> {
        let csv = self
            .recording_csv
            .clone()
            .ok_or("Select a recorded replay first.")?;
        let log = self.linked_log().ok_or("No linked frame log.")?;
        let id = log.replay_id.as_deref().ok_or("Unconfirmed replay.")?;
        let dir =
            observations::recording_folder(&csv, id).ok_or("Recording no longer available.")?;
        if self.log_path.as_ref() != Some(&csv) {
            let t = log.samples.get(self.sample).map_or(0., |s| s.seconds);
            let paired = observations::read_log(&csv)?;
            if paired.replay_id.as_deref() != Some(id) {
                return Err("Recording changed. Refresh the library.".into());
            }
            let i = closest(
                &paired.samples.iter().map(|s| s.seconds).collect::<Vec<_>>(),
                t,
            );
            let frame = self.cursor_frame();
            let exact = frame.and_then(|frame| paired.clock_sample(id, frame, i));
            if self.positioned && frame.is_some() && exact.is_none() {
                return Err("This recording missed the selected frame. Try a nearby frame.".into());
            }
            self.set_log(csv.clone(), paired);
            self.sample = exact.unwrap_or(i);
        }
        let log = self.linked_log().ok_or("No matching observations.")?;
        let sample = if automatic {
            opening_sample(log, self.sample, self.positioned)
        } else {
            self.sample
        };
        let video_times = times(&csv, log);
        let t = *video_times
            .get(sample)
            .ok_or("No corresponding video frame.")?;
        if !hwnd.is_null() && unsafe { SetTimer(hwnd, 5, 16, None) } == 0 {
            return Err("Could not start video timer.".into());
        }
        self.sample = sample;
        self.video_times = video_times;
        self.player.open(dir.join("replay.mp4"), t);
        self.status = "Silent preview with approximate timing. Space plays or pauses. Arrows step through samples.".into();
        Ok(())
    }
    pub(super) fn close_player(&mut self) {
        if self.player.visible() {
            self.player.close();
            self.video_times.clear();
            self.status = "Video preview closed.".into();
        }
    }
    pub(super) fn seek_player(&mut self) {
        if let Some(&t) = self.video_times.get(self.sample) {
            self.player.seek(t);
        }
    }
    pub(super) fn tick_player(&mut self) {
        if let Some(t) = self.player.tick() {
            self.sample = closest(&self.video_times, t);
        }
    }
}

struct Layout {
    chart: Box2,
    preview: Option<Box2>,
    controls: Box2,
    details: i32,
}

fn layout(width: i32, height: i32, visible: bool) -> Layout {
    let w = width - 60;
    let top = 114;
    let details = height - 122 - 120;
    let h = details - top - 8;
    let video_width = ((h - 38) / 9 * 16).min((w - 432) / 16 * 16);
    let video_height = video_width * 9 / 16;
    let left = width - 30 - video_width;
    let y = top + (h - video_height - 38) / 2;
    if visible {
        Layout {
            chart: [30, top, w - video_width - 16, h],
            preview: Some([left, y, video_width, video_height]),
            controls: [left, y + video_height + 8, video_width, 30],
            details,
        }
    } else {
        Layout {
            chart: [30, top, w, h - 38],
            preview: None,
            controls: [30, top + h - 30, w, 30],
            details,
        }
    }
}

fn frame_steps(times: &[f64], sample: usize) -> [i32; 2] {
    let Some(&time) = times.get(sample) else {
        return [-1, 1];
    };
    let frame = player::index(time);
    let first = times.partition_point(|&t| player::index(t) < frame);
    let next = times.partition_point(|&t| player::index(t) <= frame);
    [
        first as i32 - sample as i32 - 1,
        next as i32 - sample as i32,
    ]
}

fn controls(a: &App, c: &mut Canvas, [x, y, w, h]: Box2) {
    let visible = a.player.visible();
    let frame = match a.pressed {
        Some(Jump(f)) => Some(f),
        _ => a.cursor_frame(),
    };
    let width = if visible {
        380
    } else if frame.is_some() {
        256
    } else {
        94
    };
    let mut left = x + (w - width) / 2;
    let mut button = |width, text: &str, action, primary| {
        c.button([left, y, width, h], text, action, primary);
        left += width + 6;
    };
    if visible {
        button(
            62,
            if a.player.playing() { "Pause" } else { "Play" },
            TogglePlay,
            true,
        );
        button(50, a.player.speed_label(), Speed, false);
    }
    let [back, forward] = if a.player.playing() {
        [-1, 1]
    } else {
        frame_steps(&a.video_times, a.sample)
    };
    button(44, "-1f", Scroll(back), false);
    button(44, "+1f", Scroll(forward), false);
    if let Some(frame) = frame {
        button(156, &format!("Replay frame {frame}"), Jump(frame), false);
    } else if visible {
        c.center([left, y, 156, h], "No replay frame", 14, DIM);
    }
}

fn header(a: &App, c: &mut Canvas) {
    c.label(30, 73, 132, "Frame log", -24, TEXT);
    c.dropdown(
        [c.w - 158, 73, 128, 32],
        "Export & files",
        Action::Menu(menu::Kind::Files),
    );
    let Some(log) = &a.log else { return };
    let Some(s) = log.samples.get(a.sample) else {
        return;
    };
    let mut edge = c.w - 158;
    if s.observed.is_some() {
        edge -= 114;
        c.dropdown(
            [edge, 73, 106, 32],
            a.notation.label(),
            Action::NotationMenu,
        );
    }
    if a.player.visible() || a.recording_csv.is_some() && a.linked_log().is_some() {
        edge -= 116;
        c.button(
            [edge, 73, 108, 32],
            if a.player.visible() {
                "Hide video"
            } else {
                "Show video"
            },
            Video,
            false,
        );
    }
    let clock = if s.observed.is_some() {
        "60 fps input clock"
    } else {
        log.clock
    };
    c.label(
        169,
        78,
        edge - 181,
        &format!(
            "{} samples    {} missing frames    {clock}",
            log.samples.len(),
            log.missing
        ),
        14,
        DIM,
    );
}

pub(super) fn paint(a: &App, c: &mut Canvas) {
    header(a, c);
    content(a, c);
    super::view::dock(a, c);
}

fn content(a: &App, c: &mut Canvas) {
    let Some(log) = &a.log else {
        c.label(
            32,
            158,
            c.w - 64,
            "Use Files to open a Roundcheck observation, Afterimage JSONL or Spaghetti Lab CSV.",
            18,
            DIM,
        );
        c.label(
            32,
            195,
            c.w - 64,
            "Play in Strive to collect data. Verified logs reopen when you select the same replay.",
            16,
            DIM,
        );
        return;
    };
    let w = c.w - 60;
    let Some(s) = log.samples.get(a.sample) else {
        if let Some(stream) = &log.stream {
            c.label(
                32,
                170,
                w,
                &format!(
                    "Input stream only    Frames per seat   {}",
                    stream["frames"]
                ),
                18,
                LIME,
            );
        }
        return;
    };
    let layout = layout(c.w, c.h, a.player.visible());
    landmarks::chart(a, c, log, layout.chart);
    if let Some(rect) = layout.preview {
        a.player.paint(c, rect);
    }
    controls(a, c, layout.controls);
    let y = layout.details;
    c.label(
        31,
        y,
        291,
        &format!(
            "Round {}    f{}    {:.3} s",
            log::review::round(log, a.sample),
            s.frame,
            s.seconds
        ),
        -17,
        TEXT,
    );
    let gap = units::gap(log, a.sample);
    if !gap.is_empty() {
        c.label(330, y + 1, w - 300, &gap, 14, LIME);
    }
    let panel = [30, y + 29, w, 60];
    c.panel(panel, PANEL, LINE);
    for (i, color) in [LIME, LILAC].into_iter().enumerate() {
        let top = y + 34 + i as i32 * 27;
        let mask = s.masks[i]
            .map(|m| {
                if s.observed.is_some() {
                    a.notation.observed(m)
                } else {
                    format!("0x{m:04X}")
                }
            })
            .unwrap_or_default();
        let extra = (c.w - 940).max(0);
        let move_x = 222 + extra / 3;
        c.label(45, top, 31, &format!("P{}", i + 1), -16, color);
        c.label(78, top, move_x - 86, &mask, -14, TEXT);
        let hp = s.hp.map(|hp| format!("{} HP", hp[i])).unwrap_or_default();
        c.label(
            move_x,
            top,
            c.w - move_x - if s.observed.is_some() { 539 } else { 142 },
            &units::label(log, s, i),
            -15,
            color,
        );
        if let Some(state) = &s.observed {
            c.label(c.w - 532, top, 64, &hp, 15, TEXT);
            c.label(
                c.w - 460,
                top,
                216,
                &units::meter(state.tension_raw[i], state.burst_raw[i]),
                15,
                TEXT,
            );
            let facing = if state.facing[i] == 0 {
                "Right"
            } else {
                "Left"
            };
            c.label(
                c.w - 236,
                top,
                194,
                &format!("Facing {facing}    Clock {}", state.clocks[i]),
                14,
                DIM,
            );
        } else {
            c.label(c.w - 132, top, 96, &hp, 15, TEXT);
        }
    }
    let detail = if inside(panel, c.hover)
        && let Some(state) = &s.observed
    {
        let i = usize::from(c.hover.1 >= panel[1] + panel[3] / 2);
        format!(
            "P{}    {}    X {}    Y {}    Raw tension {}    Raw burst {}",
            i + 1,
            s.action[i],
            state.x[i],
            state.y[i],
            state.tension_raw[i],
            state.burst_raw[i]
        )
    } else {
        units::diagnostic(log, a.sample)
    };
    c.label(32, y + 93, w, &detail, 14, DIM);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_buttons_skip_samples_that_decode_to_the_same_frame() {
        let times = [0., 0.016, 0.017, 0.019, 0.033];
        assert_eq!(frame_steps(&times, 1), [-1, 3]);
        assert_eq!(frame_steps(&times, 2), [-2, 2]);
        assert_eq!(frame_steps(&times, 3), [-3, 1]);
        assert_eq!(frame_steps(&[], 3), [-1, 1]);
    }

    #[test]
    fn opening_skips_entry_and_neutral_but_preserves_a_selected_sample() {
        let mut log = log::Log::default();
        for (frame, action) in [
            (0, "Unknown action"),
            (0, "CmnActStand"),
            (9, "CmnActEntryWait"),
            (80, "CmnActStand"),
            (260, "NmlAtk5D"),
        ] {
            log.samples.push(log::Sample {
                frame,
                round: 1,
                seconds: f64::from(frame) / 60.,
                observed: None,
                hp: None,
                masks: [None, None],
                action: ["CmnActStand".into(), action.into()],
            });
        }
        assert_eq!(opening_sample(&log, 0, true), 0);
        assert_eq!(opening_sample(&log, 1, true), 1);
        assert_eq!(opening_sample(&log, 0, false), 4);
        assert_eq!(opening_sample(&log, 1, false), 4);
        assert_eq!(opening_sample(&log, 3, false), 3);
        log.samples[4].round = 2;
        assert_eq!(opening_sample(&log, 0, false), 3);
        log.samples.truncate(3);
        assert_eq!(opening_sample(&log, 0, false), 0);
    }

    #[test]
    fn chart_and_media_fit_above_the_details_and_dock() {
        for (w, h) in [(940, 620), (940, 960), (1280, 620), (1920, 1080)] {
            for visible in [false, true] {
                let area = layout(w, h, visible);
                let [x, y, cw, ch] = area.chart;
                let [left, top, width, height] = area.controls;
                assert!(cw >= 400 && ch >= 150 && y + ch <= area.details);
                assert!(width >= 380 && left + width <= w - 30);
                assert!(top + height <= area.details);
                assert!(area.details + 115 <= h - 122);
                if let Some([vx, vy, vw, vh]) = area.preview {
                    assert!(visible && x + cw < vx && vy >= y);
                    assert_eq!(vw * 9, vh * 16);
                    assert!(vy + vh < top);
                    assert_eq!((vx, vw), (left, width));
                } else {
                    assert!(!visible && y + ch < top);
                }
            }
        }
    }

    #[test]
    fn seek_uses_nearest_timestamp_and_keeps_repeated_samples() {
        let t = [0., 0.1, 0.1, 0.3];
        assert_eq!(closest(&t, 0.1), 2);
        assert_eq!(closest(&t, 0.26), 3);
        assert_eq!(closest(&t, 0.08), 1);
        assert_eq!(closest(&t, 30.), 3);
    }
}
