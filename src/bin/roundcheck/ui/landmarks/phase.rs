use super::*;
use crate::moves::Move;

fn timing(row: &Move) -> Option<[u32; 3]> {
    let start = row.startup.trim().parse::<u32>().ok()?.checked_sub(1)?;
    let active = row.active.trim().parse::<u32>().ok()?.checked_add(start)?;
    let end = row
        .recovery
        .trim()
        .parse::<u32>()
        .ok()?
        .checked_add(active)?;
    (active > start && end <= 600).then_some([start, active, end])
}
pub(super) fn paint(
    a: &App,
    c: &Canvas,
    log: &log::Log,
    axis: &Axis,
    seat: usize,
    range: std::ops::Range<usize>,
    y: i32,
) {
    let sample = &log.samples[range.start];
    let name = &sample.action[seat];
    let state = if name.starts_with("CmnAct") && name.contains("Guard") {
        Some(INFO)
    } else if name.starts_with("CmnAct") && name.contains("Nokezori") {
        Some(LILAC)
    } else {
        None
    };
    let mut phases = None;
    if state.is_none() && a.linked_log().is_some() && range.start > 0 {
        let prev = &log.samples[range.start - 1];
        if prev.round != sample.round
            || prev.action[seat] == *name
            || sample.frame.checked_sub(prev.frame) != Some(1)
        {
            return;
        }
        let Some(label) = log::moves::label(log.characters.map(|p| p[seat]), name) else {
            return;
        };
        let Some(row) = a
            .reference
            .rows(seat)
            .and_then(|rows| super::super::brief::unique(rows, &label))
        else {
            return;
        };
        phases = timing(row);
    }
    if phases.is_none() && state.is_none() {
        return;
    }
    let mut last = sample.frame;
    for i in range {
        let frame = log.samples[i].frame;
        if frame < last || frame - last > 1 {
            break;
        }
        last = frame;
        let color = if let Some([start, active, end]) = phases {
            let elapsed = frame - sample.frame;
            if elapsed < start {
                WARNING
            } else if elapsed < active {
                PRIMARY
            } else if elapsed < end {
                DIM
            } else {
                break;
            }
        } else if let Some(color) = state {
            color
        } else {
            break;
        };
        let left = axis.x(i);
        c.fill([left, y, (axis.x(i + 1) - left).max(1), 3], color);
    }
}
#[test]
fn phases_refuse_multi_part_and_variable_timings() {
    let mut m = Move {
        input: "5K".into(),
        startup: "7".into(),
        active: "3".into(),
        recovery: "9".into(),
        name: String::new(),
        damage: String::new(),
        on_block: String::new(),
    };
    assert_eq!(timing(&m), Some([6, 9, 18]));
    for unknown in ["6+2", "4~8", "0", "?"] {
        m.startup = unknown.into();
        assert_eq!(timing(&m), None);
    }
}
