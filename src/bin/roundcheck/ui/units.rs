use super::*;

fn percent(raw: u32, full: u32) -> String {
    if raw > full {
        format!("{raw} raw")
    } else {
        format!("{}%", (raw * 100 + full / 2) / full)
    }
}

pub(super) fn meter(tension: u32, burst: u32) -> String {
    format!(
        "Tension {}    Burst {}",
        percent(tension, 10_000),
        percent(burst, 15_000)
    )
}

pub(super) fn opening(log: &log::Log) -> Option<u32> {
    let mut previous = None;
    let mut count = 0;
    for sample in log
        .samples
        .iter()
        .take_while(|s| s.round == 1 && s.frame <= 30)
    {
        if sample.hp != Some([420, 420])
            || sample
                .action
                .iter()
                .any(|a| !matches!(a.as_str(), "CmnActStand" | "CmnActEntryWait"))
        {
            continue;
        }
        let state = sample.observed.as_ref()?;
        let x = state.gap()[0];
        if previous == Some((sample.frame, x)) {
            continue;
        }
        if x > 0 && previous == sample.frame.checked_sub(1).map(|f| (f, x)) {
            count += 1
        } else {
            count = 1
        }
        if count >= 5 {
            return Some(x);
        }
        previous = Some((sample.frame, x));
    }
    None
}

pub(super) fn gap(log: &log::Log, index: usize) -> String {
    let Some(state) = log.samples.get(index).and_then(|s| s.observed.as_ref()) else {
        return String::new();
    };
    let raw = log.spacing(index).unwrap_or_default();
    if let Some(width) = opening(log) {
        format!(
            "{:.2}× starting distance    {raw}",
            state.gap()[0] as f64 / width as f64
        )
    } else {
        raw
    }
}

pub(super) fn label(log: &log::Log, s: &log::Sample, i: usize) -> String {
    let id = log.characters.map(|p| p[i]);
    let name = &s.action[i];
    if let Some(label) = log::moves::label(id, name) {
        label.to_owned()
    } else if let Some(hint) = log::moves::hint(id, name) {
        format!("Possible {hint}")
    } else {
        name.strip_prefix("CmnAct").unwrap_or(name).to_string()
    }
}

pub(super) fn diagnostic(log: &log::Log, index: usize) -> String {
    let Some(current) = log.samples.get(index) else {
        return String::new();
    };
    if current.observed.is_none() {
        return String::new();
    }
    let mut parts = Vec::new();
    for seat in 0..2 {
        let start = log.samples[..=index]
            .iter()
            .rposition(|s| s.action[seat] != current.action[seat] || s.round != current.round)
            .map_or(0, |i| i + 1);
        let sample = &log.samples[start];
        let key = current.masks[seat]
            .map(|m| timeline::Notation::Numpad.observed(m))
            .unwrap_or_default();
        let change = if start > 0 && log.samples[start - 1].round == current.round {
            let prev = &log.samples[start - 1];
            if sample.frame.saturating_sub(prev.frame) <= 1 {
                format!("{} → ", label(log, prev, seat))
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let hp = if index > 0
            && let (Some(a), Some(b)) = (log.samples[index - 1].hp, current.hp)
            && b[seat] < a[seat]
        {
            format!("    −{} HP", a[seat] - b[seat])
        } else {
            String::new()
        };
        parts.push(format!(
            "P{}    {key}    {change}{} from f{}{hp}",
            seat + 1,
            label(log, current, seat),
            sample.frame
        ));
    }
    parts.join("        ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percentages_round_and_unexpected_values_stay_raw() {
        assert_eq!(meter(2400, 10737), "Tension 24%    Burst 72%");
        assert_eq!(meter(10_000, 15_000), "Tension 100%    Burst 100%");
        assert!(meter(u32::MAX, 0).contains("raw"));
    }
    #[test]
    fn scale_requires_stable_opening_not_a_single_sample() {
        let mut csv = String::from(
            "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs",
        );
        for (frame, x) in [504000, 504000, 504000, 504000, 504000, 340068]
            .into_iter()
            .enumerate()
        {
            csv.push_str(&format!("\n1,{frame},{frame},{frame},0,0,0,0,0,0,0,{x},0,1,0,0,0,0,420,420,CmnActStand,CmnActStand"));
        }
        let mut log = log::parse(csv.as_bytes(), true).unwrap();
        assert!(gap(&log, 5).starts_with("0.67×"));
        log.samples.remove(2);
        assert!(opening(&log).is_none());
    }
}
