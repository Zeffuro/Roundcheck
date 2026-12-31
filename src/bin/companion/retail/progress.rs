use std::{collections::VecDeque, time::Duration};

pub(super) fn stage(message: &str) {
    println!("Playback {message}");
}

pub(super) struct Capture {
    total: [u32; 2],
    recent: VecDeque<(Duration, u32)>,
    last: Option<([u32; 2], Duration)>,
    stalled: bool,
}

impl Capture {
    pub fn new(total: [u32; 2]) -> Self {
        Self {
            total,
            recent: VecDeque::new(),
            last: None,
            stalled: false,
        }
    }

    pub fn report(&mut self, clock: [u32; 2], elapsed: Duration) {
        if let Some(message) = self.update(clock, elapsed) {
            stage(&message);
        }
    }

    fn update(&mut self, clock: [u32; 2], now: Duration) -> Option<String> {
        let [a, b] = self.total;
        let [p, q] = clock;
        let remaining = a.saturating_sub(p).max(b.saturating_sub(q));
        if let Some((previous, at)) = self.last {
            let age = now - at;
            if age < Duration::from_millis(500) && remaining > 0 {
                return None;
            }
            if age >= Duration::from_secs(3) {
                self.recent.clear();
            }
            if previous == clock {
                if self.stalled || age < Duration::from_secs(3) {
                    return None;
                }
                self.stalled = true;
            } else {
                self.stalled = false;
            }
        }
        self.last = Some((clock, now));
        let percent = 100 * (p.min(a) + q.min(b)) / (a + b);
        let mut message = format!("Analyzing {percent}%    P1 {p} of {a}    P2 {q} of {b}");
        if self.stalled {
            message.push_str("    Waiting for replay clocks");
        } else if remaining > 0 {
            // Both tracks run together. Time the longer remaining track from the first observation.
            self.recent.push_back((now, remaining));
            while self.recent.len() > 9 {
                self.recent.pop_front();
            }
            let (start, before) = self.recent[0];
            let seconds = (now - start).as_secs_f64();
            if seconds >= 1.0 && before > remaining {
                let fps = f64::from(before - remaining) / seconds;
                let eta = (f64::from(remaining) / fps).ceil() as u64;
                message.push_str(&format!(
                    "    {fps:.1} input fps    ETA {}:{:02}",
                    eta / 60,
                    eta % 60
                ));
            }
        }
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_only_observed_advancement_and_waits_for_both_seats() {
        let mut capture = Capture::new([6300, 6600]);
        let first = capture.update([2400, 2400], Duration::ZERO).unwrap();
        assert!(first.contains("37%") && !first.contains("ETA"));
        assert!(
            capture
                .update([2410; 2], Duration::from_millis(200))
                .is_none()
        );
        let next = capture.update([2460; 2], Duration::from_secs(1)).unwrap();
        assert!(next.contains("60.0 input fps    ETA 1:09"));
        let late = capture
            .update([6300, 6599], Duration::from_secs(70))
            .unwrap();
        assert!(late.contains("99%") && !late.contains("ETA"));
        let done = capture
            .update([6301, 6600], Duration::from_millis(70001))
            .unwrap();
        assert!(done.contains("100%") && !done.contains("ETA"));
    }

    #[test]
    fn stalled_clocks_clear_speed_and_do_not_spam_the_pipe() {
        let mut capture = Capture::new([300; 2]);
        capture.update([0; 2], Duration::ZERO);
        capture.update([60; 2], Duration::from_secs(1));
        let paused = capture.update([60; 2], Duration::from_secs(4)).unwrap();
        assert!(paused.contains("Waiting") && !paused.contains("ETA"));
        assert!(capture.update([60; 2], Duration::from_secs(10)).is_none());
        let resumed = capture.update([61; 2], Duration::from_secs(11)).unwrap();
        assert!(!resumed.contains("ETA"));
        let normal = capture.update([91; 2], Duration::from_secs(12)).unwrap();
        assert!(normal.contains("30.0 input fps"));
    }
}
