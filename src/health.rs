//! Health estimates from the 480 by 60 RGB strip sampled at 5 Hz.
const WIDTH: usize = 480;
const BAR: usize = 180;

fn pixel(rgb: &[u8], x: usize, y: usize) -> [i16; 3] {
    let i = (y * WIDTH + x) * 3;
    [rgb[i].into(), rgb[i + 1].into(), rgb[i + 2].into()]
}

fn has_clock_and_hearts(rgb: &[u8]) -> bool {
    let mut dark = 0;
    let mut digits = 0;
    for y in 29..41 {
        for x in 231..249 {
            let [r, g, b] = pixel(rgb, x, y);
            dark += usize::from(r.max(g).max(b) < 105);
            digits += usize::from(r >= 125 && g >= 115 && b + 12 < r);
        }
    }
    dark >= 80
        && digits >= 12
        && [196, 265].into_iter().all(|start| {
            let mut hearts = 0;
            for y in 17..25 {
                for x in start..start + 19 {
                    let [r, g, b] = pixel(rgb, x, y);
                    hearts += usize::from(r > 120 && g + 75 < r && b + 55 < r);
                }
            }
            hearts >= 15
        })
}

fn read_bar(rgb: &[u8], right: bool) -> Option<u8> {
    // Fit a single filled prefix from the clock outwards. Red damage trails
    // count as empty, while orange low HP still counts as filled.
    let mut balance = 0;
    let mut best = 0;
    let mut length = 0;
    let mut filled = 0;
    let mut anchored = false;
    let mut orange = 0;
    let mut unknown = 0;
    for i in 0..BAR {
        let x = if right { 263 + i } else { 216 - i };
        for y in 30..34 {
            let [r, g, b] = pixel(rgb, x, y);
            if r >= 170 && (95..=235).contains(&g) && r >= g + 5 && g + 25 >= b {
                balance += 1;
                filled += 1;
                anchored |= i < 3;
                if i < 10 && b < 60 {
                    orange += 1;
                }
            } else {
                balance -= 1;
                // Player labels overlap the outer ends of empty bars.
                if i < 100 && (g > 110 || b > 115) {
                    unknown += 1;
                }
            }
        }
        if balance > best {
            best = balance;
            length = i + 1;
        }
    }
    let errors = filled - best;
    if errors > 48 || unknown > 40 || (length > 0 && !anchored) || (orange > 20 && length > 60) {
        return None;
    }
    if length == BAR - 1 {
        length = BAR;
    }
    Some(((length * 100 + BAR / 2) / BAR) as u8)
}

pub fn read_bars(rgb: &[u8]) -> Option<[u8; 2]> {
    if rgb.len() != WIDTH * 60 * 3 || !has_clock_and_hearts(rgb) {
        return None;
    }
    let bars = [read_bar(rgb, false)?, read_bar(rgb, true)?];
    (bars != [0, 0]).then_some(bars)
}

fn half_score(bars: &[[u8; 2]], expected: &[[u8; 2]]) -> Option<u32> {
    let mut samples = 0;
    let mut total = 0;
    let mut levels = [0_u32; 21];
    for (&[a, b], &[x, y]) in bars.iter().zip(expected) {
        if a == 255 || x == 255 {
            continue;
        }
        let error = a.abs_diff(x).max(b.abs_diff(y));
        samples += 1;
        total += u32::from(error);
        if error <= 3 {
            levels[usize::from(x.min(y) / 5)] += 1;
        }
    }
    // Both halves need sustained agreement across several damage levels.
    if samples < 25
        || samples * 5 < bars.len() as u32 * 2
        || levels.iter().filter(|&&n| n >= 3).count() < 5
    {
        return None;
    }
    let score = (total * 100 + samples / 2) / samples;
    (score <= 300).then_some(score)
}

// Scores are hundredths of a percentage point on the worse seat per tick.
pub fn matches(bars: &[[u8; 2]], expected: &[[u8; 2]]) -> Option<u32> {
    let valid = |v: &[[u8; 2]]| {
        (100..=3100).contains(&v.len())
            && v.iter()
                .all(|&[a, b]| (a <= 100 && b <= 100) || [a, b] == [255, 255])
    };
    if bars.len().abs_diff(expected.len()) > 70 || !valid(bars) || !valid(expected) {
        return None;
    }
    (-15_i32..=30)
        .filter_map(|offset| {
            let live = &bars[offset.max(0) as usize..];
            let log = &expected[(-offset).max(0) as usize..];
            if live.len().abs_diff(log.len()) > 40 {
                return None;
            }
            let len = live.len().min(log.len());
            if len < 100 {
                return None;
            }
            let mid = len / 2;
            let first = half_score(&live[..mid], &log[..mid])?;
            let last = half_score(&live[mid..len], &log[mid..len])?;
            let score = (first + last).div_ceil(2);
            (score <= 200).then_some(score)
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hud() -> Vec<u8> {
        let mut frame = vec![0; WIDTH * 60 * 3];
        let mut paint = |x, y, color: [u8; 3]| {
            let i: usize = (y * WIDTH + x) * 3;
            frame[i..i + 3].copy_from_slice(&color);
        };
        for x in 232..248 {
            paint(x, 32, [225, 214, 150]);
        }
        for x in (196..215).chain(265..284) {
            paint(x, 20, [190, 15, 34]);
        }
        for y in 30..34 {
            for i in 0..BAR {
                paint(
                    216 - i,
                    y,
                    if i < 90 { [241, 181, 152] } else { [185, 5, 4] },
                );
                paint(263 + i, y, if i < 23 { [242, 151, 2] } else { [33; 3] });
            }
        }
        frame
    }

    #[test]
    fn reads_mirrored_bars_without_red_damage_trails() {
        let mut frame = hud();
        assert_eq!(read_bars(&frame), Some([50, 13]));
        for y in 30..34 {
            frame[(y * WIDTH + 263) * 3..(y * WIDTH + 443) * 3].fill(0);
        }
        assert_eq!(read_bars(&frame), Some([50, 0]));
    }

    #[test]
    fn rejects_bad_geometry_missing_hearts_and_obscured_start() {
        let mut frame = hud();
        assert_eq!(read_bars(&frame[1..]), None);
        for y in 30..34 {
            frame[(y * WIDTH + 213) * 3..(y * WIDTH + 217) * 3].fill(0);
        }
        assert_eq!(read_bars(&frame), None);
        let mut frame = hud();
        frame[..26 * WIDTH * 3].fill(0);
        assert_eq!(read_bars(&frame), None);
    }

    fn rounds() -> Vec<[u8; 2]> {
        (0..240)
            .map(|i| {
                let step = (i % 120 / 10) as u8;
                if i < 120 {
                    [100 - step * 8, 100 - step * 2]
                } else {
                    [100 - step * 3, 100 - step * 9]
                }
            })
            .collect()
    }

    #[test]
    fn aligns_prebuffer_late_start_and_hud_gaps() {
        let log = rounds();
        let mut live = vec![[255; 2]; 25];
        live.extend_from_slice(&log);
        live[85..105].fill([255; 2]);
        assert_eq!(matches(&live, &log), Some(0));
        assert_eq!(matches(&log[12..], &log), Some(0));
        live[45..65].fill([83, 96]);
        assert!(matches(&live, &log).is_some_and(|score| score > 0));
    }

    #[test]
    fn rejects_weak_evidence_and_inconsistent_seats_or_rounds() {
        let log = rounds();
        let flat = [[50, 70]; 240];
        assert_eq!(matches(&flat, &flat), None);
        assert_eq!(matches(&log[..60], &log[..60]), None);
        assert_eq!(matches(&log, &log[..150]), None);
        let mut live = log.clone();
        live[0] = [255, 77];
        assert_eq!(matches(&live, &log), None);
        live[..100].fill([255; 2]);
        assert_eq!(matches(&live, &log), None);
        live.clone_from(&log);
        live[120..].copy_from_slice(&log[..120]);
        assert_eq!(matches(&live, &log), None);
        let swapped = log.iter().map(|&[a, b]| [b, a]).collect::<Vec<_>>();
        assert_eq!(matches(&swapped, &log), None);
    }
}
