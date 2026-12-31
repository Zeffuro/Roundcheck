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

impl App {
    pub(super) fn video(&mut self, hwnd: HWND) -> Outcome<()> {
        if self.player.visible() {
            self.close_player();
            return Ok(());
        }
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
            self.set_log(csv.clone(), paired);
            self.sample = i;
        }
        let log = self.linked_log().ok_or("No matching observations.")?;
        self.video_times = times(&csv, log);
        let t = *self
            .video_times
            .get(self.sample)
            .ok_or("No corresponding video frame.")?;
        if !hwnd.is_null() && unsafe { SetTimer(hwnd, 5, 16, None) } == 0 {
            return Err("Could not start video timer.".into());
        }
        self.player.open(dir.join("replay.mp4"), t);
        self.status="Silent preview. Timing is approximate. Use Space to play and arrows to inspect samples.".into();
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

fn chart(a: &App, c: &mut Canvas, log: &log::Log, [x, y, w, h]: Box2) {
    let n = log.samples.len();
    let width = w - 32;
    if width < 2 || n == 0 {
        return;
    }
    c.panel([x, y, w, h], PANEL, LINE);
    c.label(
        x + 16,
        y + 9,
        w - 160,
        if log.tension_chart {
            "Tension"
        } else {
            "Health"
        },
        -16,
        TEXT,
    );
    for (i, col) in [LIME, LILAC].into_iter().enumerate() {
        let left = x + w - 126 + i as i32 * 60;
        c.fill([left, y + 18, 15, 4], col);
        c.label(
            left + 21,
            y + 9,
            36,
            if i == 0 { "P1" } else { "P2" },
            -14,
            col,
        );
    }
    for i in 0..=4 {
        c.fill([x + 16, y + 42 + i * (h - 62) / 4, width, 1], LINE);
    }
    for k in 0..width {
        let row = &log.samples[timeline::index(k, width, n - 1)];
        for (i, color) in [LIME, LILAC].into_iter().enumerate() {
            let level = match (&row.observed, row.hp) {
                (_, Some(hp)) => i32::from(hp[i]) * (h - 62) / 420,
                (Some(state), _) if log.tension_chart => {
                    state.tension_raw[i].min(10000) as i32 * (h - 62) / 10000
                }
                _ => continue,
            };
            c.fill([x + 16 + k, y + h - 21 - level, 1, 3], color);
        }
    }
    c.fill(
        [
            x + 16 + (a.sample * (width - 1) as usize / n.saturating_sub(1).max(1)) as i32,
            y + 35,
            2,
            h - 47,
        ],
        TEXT,
    );
    c.hits.push(([x + 16, y + 32, width, h - 32], Seek));
}

pub(super) fn paint(a: &App, c: &mut Canvas) {
    c.label(30, 77, c.w - 642, "Frame log", -27, TEXT);
    if a.playback.latest.is_some() {
        c.button([c.w - 610, 76, 128, 34], "Latest check", Latest, false);
    }
    c.button([c.w - 210, 76, 180, 34], "Open CSV or JSONL", Log, true);
    let Some(log) = &a.log else {
        c.label(
            32,
            158,
            c.w - 64,
            "Open a Roundcheck observation, Afterimage JSONL or Spaghetti Lab CSV.",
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
    c.button([c.w - 470, 76, 100, 34], "Close log", CloseLog, false);
    c.button([c.w - 356, 76, 132, 34], "Export JSON", Export, false);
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
    let visible = a.player.visible();
    let reserve = a.recording_link(c, 120);
    if reserve > 0 {
        c.button(
            [c.w - 368, 120, 130, 34],
            if visible { "Hide video" } else { "Show video" },
            Video,
            visible,
        );
    }
    c.label(
        31,
        125,
        w - if reserve > 0 { 350 } else { 0 },
        &format!(
            "{} samples    {} missing frames    {}",
            log.samples.len(),
            log.missing,
            if s.observed.is_some() {
                "60 fps input clock"
            } else {
                log.clock
            }
        ),
        15,
        DIM,
    );
    let h = (c.h - 420).clamp(200, 510);
    let video_width = if visible {
        ((h * 16 / 9).min(w - 362) / 16) * 16
    } else {
        0
    };
    let inset = if visible { video_width + 16 } else { 0 };
    chart(a, c, log, [30, 165, w - inset, h]);
    if visible {
        let vh = video_width * 9 / 16;
        a.player.paint(
            c,
            [c.w - 30 - video_width, 165 + (h - vh) / 2, video_width, vh],
        );
    }
    let y = 176 + h;
    c.label(
        31,
        y,
        318,
        &format!(
            "Round {}    f{}    {:.3} s",
            log::review::round(log, a.sample),
            s.frame,
            s.seconds
        ),
        -19,
        TEXT,
    );
    let gap = units::gap(log, a.sample);
    if !gap.is_empty() {
        c.label(315, y + 3, w - 285, &gap, 14, LIME);
    }
    c.panel([30, y + 39, w, 77], PANEL, LINE);
    for (i, color) in [LIME, LILAC].into_iter().enumerate() {
        let top = y + 46 + i as i32 * 34;
        let mask = s.masks[i]
            .map(|m| {
                if s.observed.is_some() {
                    a.notation.observed(m)
                } else {
                    format!("0x{m:04X}")
                }
            })
            .unwrap_or_default();
        c.label(45, top, 40, &format!("P{}", i + 1), -16, color);
        c.label(85, top, 105, &mask, -15, TEXT);
        let hp = s.hp.map(|hp| format!("{} HP", hp[i])).unwrap_or_default();
        c.label(
            195,
            top,
            if s.observed.is_some() { 174 } else { w - 300 },
            &units::label(log, s, i),
            -15,
            color,
        );
        if let Some(state) = &s.observed {
            c.label(376, top, 80, &hp, 15, TEXT);
            c.label(
                462,
                top,
                233,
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
                704,
                top,
                c.w - 748,
                &format!("Facing {facing}    Clock {}", state.clocks[i]),
                14,
                DIM,
            );
        } else {
            c.label(c.w - 132, top, 96, &hp, 15, TEXT);
        }
    }
    let detail = if inside([30, y + 39, w, 77], c.hover)
        && let Some(state) = &s.observed
    {
        let i = usize::from(c.hover.1 >= y + 77);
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
    c.label(32, y + 125, w, &detail, 14, DIM);
    let bottom = y + 159;
    c.button([30, bottom, 104, 34], "Previous", Scroll(-1), false);
    c.button([144, bottom, 96, 34], "Next", Scroll(1), false);
    if s.observed.is_some() {
        c.button(
            [250, bottom, 120, 34],
            a.notation.label(),
            CycleNotation,
            false,
        );
        if let Some(slot) = a.slots.get(a.selected)
            && let Some(f) = log.input_frame(&slot.id, a.sample)
            && f <= a.last_frame()
        {
            c.button(
                [380, bottom, 192, 34],
                &format!("Replay frame {f}"),
                Jump(f),
                false,
            );
        }
    }
    if visible {
        c.button(
            [c.w - 175, bottom, 145, 34],
            if a.player.playing() {
                "Pause"
            } else {
                "Play preview"
            },
            TogglePlay,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_uses_nearest_timestamp_and_keeps_repeated_samples() {
        let t = [0., 0.1, 0.1, 0.3];
        assert_eq!(closest(&t, 0.1), 2);
        assert_eq!(closest(&t, 0.26), 3);
        assert_eq!(closest(&t, 0.08), 1);
        assert_eq!(closest(&t, 30.), 3);
    }
}
