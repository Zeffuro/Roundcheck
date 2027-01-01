use crate::{model::Runs, moves::Move};
use serde::Serialize;
use std::collections::BTreeMap;

const LOOKBACK: u32 = 15;
const MAX_DIGITS: usize = 7;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub has_reference: bool,
    pub attack_presses: usize,
    pub unmatched: usize,
    pub known_facing: usize,
    pub rows: Vec<UsageRow>,
    #[serde(skip)]
    pub motions: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct UsageRow {
    pub candidates: Vec<Choice>,
    pub buttons: Option<String>,
    pub count: usize,
    pub percent: f64,
    pub frames: Vec<u32>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Choice {
    pub command: String,
    pub name: String,
}

pub fn choices(rows: &[Move], indices: Vec<usize>) -> Vec<Choice> {
    let mut choices = Vec::new();
    for i in indices {
        let choice = Choice {
            command: rows[i].input.clone(),
            name: rows[i].name.clone(),
        };
        if !choices.contains(&choice) {
            choices.push(choice);
        }
    }
    choices
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.command)?;
        if !self.name.is_empty() && self.name != self.command {
            write!(f, "  {}", self.name)?;
        }
        Ok(())
    }
}

pub fn usage(runs: &Runs, book: Option<&[Move]>, facing: impl Fn(u32) -> Option<u8>) -> Usage {
    let rows = book.unwrap_or_default();
    let mut groups = BTreeMap::<Vec<usize>, Vec<u32>>::new();
    let mut raw = BTreeMap::<u16, Vec<u32>>::new();
    let mut motions = Vec::new();
    let (mut attack_presses, mut unmatched, mut known_facing) = (0, 0, 0);
    let mut held = 0;
    for &(frame, end, mask) in runs {
        if end <= frame {
            continue;
        }
        // Simultaneous new buttons form one press, even if another button stays held.
        let pressed = mask & !held & 0x1f0;
        held = mask;
        if pressed == 0 {
            continue;
        }
        attack_presses += 1;
        let hits = if rows.is_empty() {
            Vec::new()
        } else {
            match facing(frame) {
                None => candidates(runs, frame, rows),
                known => {
                    known_facing += 1;
                    oriented(runs, frame, rows, known)
                }
            }
        };
        if hits.is_empty() {
            unmatched += 1;
            raw.entry(pressed).or_default().push(frame);
        } else {
            if hits
                .iter()
                .any(|&i| matches!(rows[i].input.as_bytes(), [b'1'..=b'9', b'1'..=b'9', ..]))
            {
                motions.push(frame);
            }
            groups.entry(hits).or_default().push(frame);
        }
    }

    let row = |candidates, buttons, frames: Vec<u32>| UsageRow {
        candidates,
        buttons,
        count: frames.len(),
        percent: 100.0 * frames.len() as f64 / attack_presses as f64,
        frames,
    };
    let mut ranked = Vec::with_capacity(groups.len() + raw.len());
    for (indices, frames) in groups {
        ranked.push(row(choices(rows, indices), None, frames));
    }
    for (mask, frames) in raw {
        let buttons = ["P", "K", "S", "H", "D"]
            .into_iter()
            .enumerate()
            .filter_map(|(i, label)| (mask & (0x10 << i) != 0).then_some(label))
            .collect::<Vec<_>>()
            .join("+");
        ranked.push(row(Vec::new(), Some(buttons), frames));
    }
    ranked.sort_by_key(|r| (r.buttons.is_some(), std::cmp::Reverse(r.count), r.frames[0]));
    Usage {
        has_reference: !rows.is_empty(),
        attack_presses,
        unmatched,
        known_facing,
        rows: ranked,
        motions,
    }
}

pub fn candidates(runs: &Runs, frame: u32, rows: &[Move]) -> Vec<usize> {
    oriented(runs, frame, rows, None)
}

pub fn oriented(runs: &Runs, frame: u32, rows: &[Move], facing: Option<u8>) -> Vec<usize> {
    let index = runs.partition_point(|&(_, end, _)| end <= frame);
    let Some(&(press, _, mask)) = runs.get(index) else {
        return Vec::new();
    };
    let direction = (mask & 0xf) as u8;
    if frame < press || !(1..=9).contains(&direction) {
        return Vec::new();
    }
    let attack = mask & !0xf;
    let button = match attack {
        0x10 => b'P',
        0x20 => b'K',
        0x40 => b'S',
        0x80 => b'H',
        0x100 => b'D',
        _ => return Vec::new(),
    };
    let previous = &runs[..index];
    if let Some(&(_, end, held)) = previous.last()
        && (end != press || held & attack != 0)
    {
        return Vec::new();
    }

    let digits = history(previous, press, direction);
    let mirrored = digits.map(|digit| b"0321654987"[digit as usize]);
    let direct = digits.map(|digit| b'0' + digit);
    let slash_pair = button == b'S'
        && direction == 5
        && rows.iter().any(|row| row.input == "c.S")
        && rows.iter().any(|row| row.input == "f.S");

    let mut best = 0;
    let mut found = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let input = match row.input.as_str() {
            "f.S" | "c.S" if slash_pair => "5S",
            input => input,
        };
        let Some(pattern) = input
            .strip_suffix(button as char)
            .filter(|s| !s.contains('/'))
            .or_else(|| {
                let (left, right) = input.split_once('/')?;
                let (pattern, first) = left.split_at_checked(left.len().checked_sub(1)?)?;
                let valid = |b: &str| matches!(b, "P" | "K" | "S" | "H" | "D");
                (valid(first)
                    && valid(right)
                    && [first, right].iter().any(|b| b.as_bytes() == [button]))
                .then_some(pattern)
            })
        else {
            continue;
        };
        let pattern = pattern.as_bytes();
        if pattern.len() < best
            || !supported(pattern)
            || !((facing != Some(1) && direct.ends_with(pattern))
                || (facing != Some(0) && mirrored.ends_with(pattern)))
        {
            continue;
        }
        if pattern.len() > best {
            found.clear();
            best = pattern.len();
        }
        found.push(i);
    }
    found
}

fn supported(pattern: &[u8]) -> bool {
    matches!(
        pattern,
        [b'1'..=b'9']
            | b"236"
            | b"214"
            | b"623"
            | b"421"
            | b"41236"
            | b"63214"
            | b"632146"
            | b"412364"
            | b"236236"
            | b"214214"
            | b"2363214"
            | b"2141236"
    )
}

fn history(previous: &[(u32, u32, u16)], press: u32, direction: u8) -> [u8; MAX_DIGITS] {
    // Right-align consecutive directions so every candidate ends at the press.
    let mut digits = [0; MAX_DIGITS];
    let mut first = MAX_DIGITS - 1;
    digits[first] = direction;
    let mut next = press;
    let mut previous_button = 0;
    for &(start, end, mask) in previous.iter().rev() {
        let attack = mask & !15;
        let direction = (mask & 15) as u8;
        // A released attack can overlap the start of a motion. Don't cross its onset.
        if end != next
            || start >= end
            || !(1..=9).contains(&direction)
            || (previous_button != 0 && attack != previous_button && digits[first] != direction)
            || (attack != 0 && (end == press || !matches!(attack, 16 | 32 | 64 | 128 | 256)))
        {
            break;
        }
        if press - start > LOOKBACK {
            // A split hold cannot refresh the onset of the oldest motion step.
            if first < MAX_DIGITS - 1 && digits[first] == direction {
                digits[first] = 0;
            }
            break;
        }
        next = start;
        if attack != 0 {
            previous_button = attack;
        }
        if digits[first] != direction {
            if first == 0 {
                break;
            }
            first -= 1;
            digits[first] = direction;
        }
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(inputs: &[&str]) -> Vec<Move> {
        inputs
            .iter()
            .map(|input| Move {
                input: input.to_string(),
                name: String::new(),
                startup: String::new(),
                active: String::new(),
                recovery: String::new(),
                on_block: String::new(),
                damage: String::new(),
            })
            .collect()
    }

    #[test]
    fn usage_counts_new_buttons_once_and_keeps_unmatched_in_the_denominator() {
        let runs = vec![
            (0, 5, 0x25),
            (5, 7, 0x22),
            (7, 9, 0x32),
            (9, 10, 0x22),
            (10, 11, 5),
            (11, 12, 0x35),
            (12, 13, 0x405),
            (13, 19, 0x25),
        ];
        let result = usage(&runs, Some(&rows(&["5K", "2K"])), |_| None);
        assert_eq!((result.attack_presses, result.unmatched), (4, 2));
        assert_eq!(result.rows[0].frames, [0, 13]);
        assert_eq!(result.rows[0].percent, 50.0);
        assert_eq!(result.rows[1].buttons.as_deref(), Some("P"));
        assert_eq!(result.rows[2].buttons.as_deref(), Some("P+K"));
        let raw = usage(&runs, None, |_| panic!());
        assert!(!raw.has_reference);
        assert_eq!(raw.unmatched, 4);
        assert_eq!(raw.rows[0].buttons.as_deref(), Some("K"));
        assert_eq!(raw.rows[0].count, 2);
        assert_eq!(raw.rows.iter().map(|r| r.percent).sum::<f64>(), 100.0);
        assert!(usage(&vec![(0, 3, 0x405)], None, |_| None).rows.is_empty());
    }

    #[test]
    fn distinct_move_names_survive_repeated_command_rows() {
        let mut moves = rows(&["236S", "236S", "236S", "5K"]);
        moves[0].name = "Stun Edge".into();
        moves[1].name = "Stun Edge".into();
        moves[2].name = "Air Stun Edge".into();
        moves[3].name = "5K".into();
        let hits = choices(&moves, vec![0, 1, 2, 3]);
        assert_eq!(
            hits.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["236S  Stun Edge", "236S  Air Stun Edge", "5K"]
        );
    }

    #[test]
    fn usage_ranks_tied_choices_as_one_attempt_and_orients_each_press() {
        let moves = rows(&["6S", "214S", "236S", "236S", "5K"]);
        let runs = vec![
            (0, 1, 2),
            (1, 2, 3),
            (2, 3, 0x46),
            (3, 4, 2),
            (4, 5, 3),
            (5, 6, 0x46),
            (6, 7, 0x25),
            (7, 8, 2),
            (8, 9, 3),
            (9, 20, 0x46),
        ];
        let result = usage(&runs, Some(&moves), |f| (f == 2).then_some(1));
        assert_eq!(result.known_facing, 1);
        assert_eq!(result.motions, [2, 5, 9]);
        assert_eq!(result.rows.len(), 3);
        assert_eq!(result.rows[0].frames, [5, 9]);
        assert_eq!(result.rows[0].candidates.len(), 2);
        assert_eq!(result.rows[1].candidates.len(), 1);
        assert_eq!(result.rows[1].candidates[0].command, "214S");
        assert_eq!(result.rows[2].candidates[0].command, "5K");
        assert_eq!(result.rows.iter().map(|r| r.count).sum::<usize>(), 4);
    }

    #[test]
    fn motion_wins_in_either_facing_and_keeps_ties_in_row_order() {
        let moves = rows(&["6S", "214S", "236S", "4S", "236S", "236K"]);
        for (diagonal, last) in [(3, 6), (1, 4)] {
            let runs = vec![
                (0, 3, 2),
                (3, 5, diagonal),
                (5, 8, last),
                (8, 60, last | 0x40),
            ];
            assert!(candidates(&runs, 7, &moves).is_empty());
            assert_eq!(candidates(&runs, 8, &moves), [1, 2, 4]);
            assert_eq!(candidates(&runs, 59, &moves), [1, 2, 4]);
            assert!(candidates(&runs, 60, &moves).is_empty());
        }
    }

    #[test]
    fn observed_facing_narrows_mirrored_inputs() {
        let moves = rows(&["214S", "236S"]);
        let runs = vec![(0, 1, 2), (1, 4, 1), (4, 7, 0x44)];
        assert_eq!(oriented(&runs, 4, &moves, Some(0)), [0]);
        assert_eq!(oriented(&runs, 4, &moves, Some(1)), [1]);
        assert_eq!(oriented(&runs, 4, &moves, None), [0, 1]);
    }

    #[test]
    fn longest_exact_suffix_wins() {
        let runs = vec![(0, 1, 4), (1, 2, 1), (2, 3, 2), (3, 4, 3), (4, 5, 0x86)];
        assert_eq!(candidates(&runs, 4, &rows(&["236H", "41236H", "6H"])), [1]);
    }

    #[test]
    fn motion_uses_elapsed_frames_and_a_consistent_facing() {
        let moves = rows(&["623P", "3P"]);
        for (first, last) in [(6, 3), (4, 1)] {
            let runs = vec![(0, 7, first), (7, 15, 2), (15, 16, last | 0x10)];
            assert_eq!(candidates(&runs, 15, &moves), [0]);
            let late = vec![(0, 7, first), (7, 16, 2), (16, 17, last | 0x10)];
            assert_eq!(candidates(&late, 16, &moves), [1]);
        }
        let mixed = vec![(0, 1, 4), (1, 2, 2), (2, 3, 0x13)];
        assert_eq!(candidates(&mixed, 2, &moves), [1]);
    }

    #[test]
    fn splitting_a_direction_hold_does_not_restart_the_motion_window() {
        let moves = rows(&["236S", "6S"]);
        let runs = vec![(0, 40, 2), (40, 42, 2), (42, 44, 3), (44, 45, 0x46)];
        assert_eq!(candidates(&runs, 44, &moves), [1]);
        let held = vec![(0, 40, 6), (40, 42, 6), (42, 43, 0x46)];
        assert_eq!(candidates(&held, 42, &moves), [1]);
    }

    #[test]
    fn no_retrigger_on_direction_change_or_chord_release() {
        let runs = vec![
            (0, 2, 0x25),
            (2, 4, 0x22),
            (4, 6, 0x32),
            (6, 7, 0x22),
            (7, 8, 2),
            (8, 9, 0x22),
        ];
        let moves = rows(&["2K", "5K"]);
        assert_eq!(candidates(&runs, 0, &moves), [1]);
        for frame in 2..8 {
            assert!(candidates(&runs, frame, &moves).is_empty());
        }
        assert_eq!(candidates(&runs, 8, &moves), [0]);
    }

    #[test]
    fn neutral_slash_preserves_spacing_ambiguity() {
        let moves = rows(&["f.S", "2S", "c.S"]);
        assert_eq!(candidates(&vec![(0, 1, 0x45)], 0, &moves), [0, 2]);
        assert_eq!(candidates(&vec![(0, 1, 0x42)], 0, &moves), [1]);
        assert!(candidates(&vec![(0, 1, 0x45)], 0, &moves[..1]).is_empty());
    }

    #[test]
    fn rejects_invalid_masks_gaps_and_interrupted_motions() {
        let moves = rows(&["5D", "236D"]);
        assert!(candidates(&vec![], 0, &moves).is_empty());
        for mask in [5, 0x100, 0x10a, 0x115, 0x305, 0x505, 0x905, 0x1105, 0x8105] {
            assert!(candidates(&vec![(0, 1, mask)], 0, &moves).is_empty());
        }
        let gap = vec![(0, 1, 2), (2, 3, 3), (3, 4, 0x106)];
        assert!(candidates(&gap, 1, &moves).is_empty());
        assert!(candidates(&gap, 3, &moves).is_empty());
        for mask in [5, 8, 0x13, 0x403] {
            let runs = vec![(0, 1, 2), (1, 2, mask), (2, 3, 3), (3, 4, 0x106)];
            assert!(candidates(&runs, 3, &moves).is_empty());
        }
        assert_eq!(candidates(&vec![(0, 1, 0x105)], 0, &moves), [0]);
    }

    #[test]
    fn rolling_directions_survive_a_released_button_and_shared_commands() {
        let moves = rows(&["236K", "214S/H", "236S", "214K"]);
        let mut runs = vec![
            (0, 1, 2),
            (1, 4, 0x42),
            (4, 7, 0x43),
            (7, 9, 3),
            (9, 13, 6),
            (13, 15, 0x26),
        ];
        assert_eq!(candidates(&runs, 13, &moves), [0, 3]);
        runs[5].2 = 0x46;
        assert_eq!(candidates(&runs, 13, &moves), [1, 2]);
        runs[5].2 = 0x86;
        assert_eq!(candidates(&runs, 13, &moves), [1]);
        runs[2].2 = 0x403;
        assert!(candidates(&runs, 13, &moves).is_empty());
    }

    #[test]
    fn rejects_unsupported_notation_as_a_whole() {
        let moves = rows(&[
            "",
            "K",
            "[2]36K",
            "236[K]",
            "236K~K",
            "236K (Air)",
            "j.236K",
            "Close 6K",
            "236K+P",
            "P+6K",
            "236K/H/S",
            "36K",
            "236K2",
            "236k",
            "236 K",
            "236K★",
        ]);
        let runs = vec![(0, 1, 2), (1, 2, 3), (2, 3, 0x26)];
        assert!(candidates(&runs, 2, &moves).is_empty());
    }
}
