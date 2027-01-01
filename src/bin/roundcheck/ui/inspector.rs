use super::sync::mapping;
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
        if (!self.review.capture_locked || self.log_path == self.recording_csv)
            && self.player.can_auto_open()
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
        let (video_times, source) = mapping(&csv, log);
        self.review.source = source;
        let t = *video_times
            .get(sample)
            .ok_or("No corresponding video frame.")?;
        if !hwnd.is_null() && unsafe { SetTimer(hwnd, 5, 16, None) } == 0 {
            return Err("Could not start video timer.".into());
        }
        self.sample = sample;
        self.video_times = video_times;
        self.player
            .open(dir.join("replay.mp4"), self.review.video_time(t));
        self.status = format!(
            "Video preview    {source}    Time is approximate    Space to play    F1 for help"
        );
        Ok(())
    }
    pub(super) fn close_player(&mut self) {
        if self.player.visible() {
            self.player.close();
            self.video_times.clear();
            if self.status.starts_with("Video preview") {
                self.status.clear();
            }
        }
    }
    pub(super) fn seek_player(&mut self) {
        if let Some(&t) = self.video_times.get(self.sample) {
            self.player.seek(self.review.video_time(t));
        }
    }
    pub(super) fn tick_player(&mut self) {
        if let Some(t) = self.player.tick() {
            self.sample = closest(&self.video_times, t - f64::from(self.review.offset) / 60.);
            if self.player.playing()
                && let Some((start, Some(end))) = self.review.looping
                && self.sample >= end
            {
                self.sample = start;
                self.seek_player();
                self.player.toggle();
            }
            if let Some(log) = &self.log {
                self.review.follow(log, self.sample)
            }
        }
    }
}

struct Layout {
    chart: Box2,
    preview: Option<Box2>,
    controls: Box2,
}
fn layout(width: i32, height: i32, visible: bool) -> Layout {
    let w = width - 382;
    let h = height - 242;
    let ch = if visible {
        (h / 3).clamp(150, 243)
    } else {
        h - 40
    };
    let y = height - 128 - ch;
    let controls = [20, y - 36, w, 30];
    let unit = ((controls[1] - 120) / 9).min(w / 16);
    let preview = visible.then_some([
        20 + (w - 16 * unit) / 2,
        114 + (controls[1] - 120 - 9 * unit) / 2,
        16 * unit,
        9 * unit,
    ]);
    Layout {
        preview,
        controls,
        chart: [20, y, w, ch],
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
    let mut left = x;
    let mut button = |width, text: &str, action, primary| {
        c.button([left, y, width, h], text, action, primary);
        left += width + 6;
    };
    if visible {
        button(
            62,
            if a.player.playing() { "Pause" } else { "Play" },
            TogglePlay,
            false,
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
    for (zoom, label) in [
        (review::Zoom::Match, "Match"),
        (review::Zoom::Round, "Round"),
        (review::Zoom::Exchange, "±90f"),
        (review::Zoom::Close, "±45f"),
    ] {
        c.segment(
            [left, y, 60, h],
            label,
            Review(review::Change::Zoom(zoom)),
            a.review.zoom == zoom,
        );
        left += 63;
    }
    if visible {
        let title = match a.review.looping {
            None => "Set A",
            Some((_, None)) => "Set B",
            _ => "Clear A B",
        };
        c.button(
            [left, y, (x + w - left).min(96), h],
            title,
            Review(review::Change::Loop),
            false,
        );
    }
}
pub(super) fn paint(a: &mut App, c: &mut Canvas) {
    c.dropdown(
        [c.w - 153, 74, 133, 32],
        "Export & files",
        Menu(menu::Kind::Files),
    );
    c.button(
        [c.w - 263, 74, 103, 32],
        "Feedback",
        Tab(Section::Feedback),
        false,
    );
    c.button(
        [c.w - 363, 74, 93, 32],
        "Dustloop",
        Tab(Section::Moves),
        false,
    );
    let mut edge = c.w - 370;
    if a.recording_csv.is_some() && a.linked_log().is_some() {
        edge -= 109;
        c.button(
            [edge, 74, 101, 32],
            if a.player.visible() {
                "Hide video"
            } else {
                "Show video"
            },
            Video,
            false,
        );
        if a.player.visible() {
            edge -= 105;
            c.button(
                [edge, 74, 97, 32],
                a.player.audio_label(),
                PreviewAudio,
                false,
            );
        }
    }
    let Some(log) = &a.log else {
        let Some(slot) = a.slots.get(a.selected) else {
            c.label(
                20,
                155,
                c.w - 40,
                "Choose a save in Library or open a frame log from Export & files.",
                18,
                TEXT,
            );
            return;
        };
        c.label(
            20,
            77,
            edge - 30,
            &format!("{}    Inputs only", slot.chars.join(" vs ")),
            -19,
            TEXT,
        );
        c.label(
            20,
            150,
            c.w - 395,
            "Inputs show attempts. Analyze in Strive to see damage and moves.",
            15,
            DIM,
        );
        timeline::paint(a, c, 20, c.w - 382, slot.review.side);
        review::paint(a, c);
        view::dock(a, c);
        return;
    };
    let Some(s) = log.samples.get(a.sample) else {
        if let Some(stream) = &log.stream {
            c.label(
                24,
                160,
                c.w - 50,
                &format!(
                    "Input stream only    Frames per seat   {}",
                    stream["frames"]
                ),
                17,
                DIM,
            );
        }
        c.button([25, 201, 146, 34], "Usage", Tab(Section::Usage), true);
        return;
    };
    let title = if a.linked_log().is_some() {
        a.slots[a.selected].chars.join(" vs ")
    } else {
        "External log".into()
    };
    c.label(
        20,
        76,
        edge - 134,
        &format!(
            "{title}    R{}    f{}    {:.2} s",
            log::review::round(log, a.sample),
            s.frame,
            s.seconds
        ),
        -17,
        TEXT,
    );
    c.dropdown([edge - 113, 74, 105, 32], a.notation.label(), NotationMenu);
    let layout = layout(c.w, c.h, a.player.visible());
    if let Some(rect) = layout.preview {
        a.player.paint(c, rect);
        let side = rect[0] - 27;
        if side > 80 {
            c.label(20, 119, side, a.player.audio_status(), -14, TEXT);
            c.label(20, 141, side, "Approx.", 13, DIM);
            c.button(
                [20, 192, side.min(110), 31],
                "Open MP4",
                Clip(clip::Change::Open),
                false,
            );
            c.button(
                [20, 230, side.min(110), 31],
                "Clip 8s",
                Clip(clip::Change::Save),
                false,
            );
            if let Some(&t) = a.video_times.get(a.sample) {
                c.label(
                    20,
                    161,
                    side,
                    &format!("{:.2} s", a.review.video_time(t)),
                    14,
                    INFO,
                );
            }
        }
    }
    controls(a, c, layout.controls);
    landmarks::chart(a, c, log, layout.chart);
    if a.review_frame().is_none() {
        c.label(
            22,
            c.h - 109,
            c.w - 50,
            &units::diagnostic(log, a.sample),
            15,
            TEXT,
        );
        c.label(
            22,
            c.h - 71,
            c.w - 50,
            "No corresponding replay input at this sample. Notes require a linked frame.",
            14,
            DIM,
        );
    }
    review::paint(a, c);
    view::dock(a, c);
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
                assert!(cw >= 400 && ch >= 150 && y + ch <= h - 122);
                assert!(width >= 380 && left + width <= w - 30);
                assert!(top + height <= y);
                assert!(top >= 114);
                if let Some([vx, vy, vw, vh]) = area.preview {
                    assert!(visible && x <= vx && vy >= 114);
                    assert_eq!(vw * 9, vh * 16);
                    assert!(vy + vh < top);
                    assert!(vx + vw <= left + width);
                } else {
                    assert!(!visible && top + height < y);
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
