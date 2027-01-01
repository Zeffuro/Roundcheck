use super::*;

pub(super) const HEIGHT: i32 = 19;
const WIDTH: i32 = 21;

struct Mark {
    left: i32,
    target: usize,
    note: usize,
}

fn marks(axis: &Axis, notes: &[(u32, String)], sample: impl Fn(u32) -> Option<usize>) -> Vec<Mark> {
    let [x, _, w, _] = axis.area;
    let mut marks: Vec<_> = notes
        .iter()
        .enumerate()
        .filter_map(|(note, (frame, _))| {
            let target = sample(*frame)?;
            (axis.first..=axis.last).contains(&target).then(|| Mark {
                left: (axis.x(target) - WIDTH / 2).clamp(x, x + w - WIDTH),
                target,
                note,
            })
        })
        .collect();
    marks.sort_unstable_by_key(|m| (m.target, std::cmp::Reverse(m.note)));
    marks
}

fn next_group(marks: &[Mark], current: Option<usize>) -> (&Mark, usize) {
    let n = marks.partition_point(|m| m.left < marks[0].left + WIDTH + 1);
    let group = &marks[..n];
    let next = current.and_then(|i| {
        let last = group.partition_point(|m| m.target <= i);
        (last > 0 && last < n && group[last - 1].target == i).then_some(last)
    });
    (&group[next.unwrap_or(0)], n)
}

pub(super) fn paint(a: &App, c: &mut Canvas, axis: &Axis, top: i32, log: Option<&log::Log>) {
    let slot = &a.slots[a.selected];
    let notes = &slot.review.notes;
    let marks = marks(axis, notes, |f| match log {
        Some(log) => log.clock_sample(&slot.id, f, a.sample),
        None => Some(f as usize),
    });
    let [x, _, w, _] = axis.area;
    let current = (!a.player.playing()).then_some(if log.is_some() {
        a.sample
    } else {
        a.frame as usize
    });
    c.fill([x, top + HEIGHT / 2, w, 1], LINE);
    let mut rest = marks.as_slice();
    while let Some(first) = rest.first() {
        let (mark, count) = next_group(rest, current);
        let hit = [first.left, top, WIDTH, HEIGHT - 1];
        let hover = inside(hit, c.hover) && a.drag.is_none();
        let color = if hover { TEXT } else { PRIMARY };
        let label = match count {
            1 => "N".into(),
            2..=99 => count.to_string(),
            _ => "99+".into(),
        };
        c.fill(hit, color);
        c.center(hit, &label, -11, BG);
        c.hits.push((hit, Action::Note(mark.note)));
        if hover {
            let (f, text) = &notes[mark.note];
            let title = if count == 1 {
                "Note".into()
            } else {
                format!("{count} notes")
            };
            c.fill([x, top - 38, w, 36], BG);
            c.fill([x, top - 38, 2, 36], PRIMARY);
            c.label(
                x + 9,
                top - 32,
                w - 18,
                &format!("{title}    Input {f}    {text}"),
                -14,
                TEXT,
            );
        }
        rest = &rest[count..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clustered_marks_keep_original_note_ids_and_exact_clocks() {
        let mut log = super::super::tests::observed(102);
        log.samples[50].observed.as_mut().unwrap().clocks = [50, 49];
        let axis = Axis {
            first: 1,
            last: 100,
            area: [8, 200, 201, 140],
            replay: false,
            markers: None,
        };
        let notes = [99, 2, 0, 49, 100, 0].map(|f| (f, String::new()));
        let visible = marks(&axis, &notes, |f| log.clock_sample("paired", f, 0));
        assert_eq!(
            visible.iter().map(|m| m.note).collect::<Vec<_>>(),
            [5, 2, 1, 0]
        );
        assert_eq!(visible[0].left, 8);
        assert_eq!(visible[3].left + WIDTH, 209);
        let (head, count) = next_group(&visible, None);
        assert_eq!((head.note, count), (5, 3));
        assert_eq!(next_group(&visible, Some(1)).0.note, 1);
        assert_eq!(next_group(&visible, Some(3)).0.note, 5);
        assert!(marks(&axis, &notes, |f| log.clock_sample("other", f, 0)).is_empty());
    }
}
