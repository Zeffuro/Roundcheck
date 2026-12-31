use super::{Log, Sample};
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
pub struct Health {
    pub lost: u32,
    pub drops: Vec<DropEvent>,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct DropEvent {
    pub index: u32,
    pub amount: u16,
    #[serde(skip)]
    pub round: u32,
    #[serde(rename = "round")]
    pub raw_round: u32,
    pub frame: u32,
}

fn clock(sample: &Sample, seat: usize) -> u32 {
    sample
        .observed
        .as_ref()
        .map_or(sample.frame, |s| s.clocks[seat])
}

fn continuous(prev: &Sample, sample: &Sample, seat: usize) -> bool {
    let delta = clock(sample, seat).checked_sub(clock(prev, seat));
    matches!(sample.frame.checked_sub(prev.frame), Some(0 | 1)) && matches!(delta, Some(0 | 1))
}

pub fn analyze(log: &Log) -> [Health; 2] {
    const FULL: [u16; 2] = [420; 2];
    let mut health: [Health; 2] = Default::default();
    let mut low = [0; 2];
    let mut previous: Option<&Sample> = None;
    for (index, sample) in log.samples.iter().enumerate() {
        let Some(hp) = sample.hp else {
            previous = None;
            continue;
        };
        let Some(prev) = previous.replace(sample) else {
            low = hp;
            for result in &mut health {
                result.available = true;
            }
            continue;
        };
        let knocked_out = low.contains(&0);
        for (seat, result) in health.iter_mut().enumerate() {
            let current = hp[seat];
            // Confirm a refill after a KO or across clocks. A single full snapshot can flicker.
            let refill = if knocked_out {
                hp != FULL && !hp.contains(&0)
            } else {
                hp == FULL && clock(prev, seat) != clock(sample, seat)
            };
            if prev.hp == Some(FULL) && refill {
                low[seat] = FULL[seat];
            }
            // The observed round counter can advance on the final drop, before the refill.
            let knockout = sample.observed.is_some()
                && prev.round.checked_add(1) == Some(sample.round)
                && current == 0;
            if !continuous(prev, sample, seat) || (sample.round != prev.round && !knockout) {
                low[seat] = current;
            } else if current < low[seat] {
                let amount = low[seat] - current;
                low[seat] = current;
                result.lost += u32::from(amount);
                result.drops.push(DropEvent {
                    index: index as u32,
                    amount,
                    round: super::review::round(log, index),
                    raw_round: sample.round,
                    frame: sample.frame,
                });
            }
        }
    }
    health
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::parse;

    fn observed(rows: &[(u32, u32, u32, u32, &str)]) -> [Health; 2] {
        let mut csv = String::from(
            "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp",
        );
        for (round, frame, a, b, hp) in rows {
            csv.push_str(&format!(
                "\n{round},{frame},{a},{b},0,0,0,0,0,0,0,0,0,1,0,0,0,0,{hp}"
            ));
        }
        analyze(&parse(csv.as_bytes(), true).unwrap())
    }

    fn check(result: &Health, expected: &[(u32, u16, u32, u32)]) {
        assert!(result.available);
        assert_eq!(
            result.lost,
            expected.iter().map(|e| u32::from(e.1)).sum::<u32>()
        );
        let events: Vec<_> = result
            .drops
            .iter()
            .map(|e| (e.index, e.amount, e.round, e.frame))
            .collect();
        assert_eq!(events, expected);
    }

    #[test]
    fn repeated_samples_keep_the_first_index_of_each_new_low() {
        let [a, b] = observed(&[
            (1, 4, 4, 4, "420,420"),
            (1, 4, 4, 4, "393,420"),
            (1, 4, 4, 4, "420,420"),
            (1, 5, 4, 4, "393,420"),
            (1, 5, 5, 5, "393,420"),
            (1, 5, 5, 5, "380,410"),
            (1, 6, 6, 6, "393,410"),
            (1, 7, 7, 7, "380,410"),
        ]);
        check(&a, &[(1, 27, 1, 4), (5, 13, 1, 5)]);
        check(&b, &[(5, 10, 1, 5)]);
    }

    #[test]
    fn a_full_flash_within_one_clock_is_not_a_refill() {
        let [a, b] = observed(&[
            (1, 4, 4, 4, "420,420"),
            (1, 4, 4, 4, "400,395"),
            (1, 4, 4, 4, "420,420"),
            (1, 5, 4, 4, "420,420"),
            (1, 5, 5, 5, "400,395"),
            (1, 6, 6, 6, "390,395"),
        ]);
        check(&a, &[(1, 20, 1, 4), (5, 10, 1, 6)]);
        check(&b, &[(1, 25, 1, 4)]);
    }

    #[test]
    fn observed_knockout_precedes_the_mid_clock_refill() {
        let [a, b] = observed(&[
            (1, 10, 10, 10, "80,3"),
            (2, 11, 11, 11, "80,0"),
            (2, 12, 12, 12, "80,0"),
            (2, 12, 12, 12, "420,420"),
            (2, 12, 12, 12, "420,420"),
            (2, 12, 12, 12, "80,0"),
            (2, 12, 12, 12, "420,420"),
            (2, 13, 13, 13, "410,390"),
        ]);
        check(&a, &[(7, 10, 2, 13)]);
        check(&b, &[(1, 3, 1, 11), (7, 30, 2, 13)]);
        assert_eq!(serde_json::to_value(&b.drops[0]).unwrap()["round"], 2);
    }

    #[test]
    fn staggered_clocks_do_not_erase_the_knockout_before_both_bars_reset() {
        let [a, b] = observed(&[
            (2, 5, 5, 5, "0,60"),
            (2, 5, 5, 5, "420,420"),
            (2, 6, 6, 5, "420,420"),
            (2, 6, 6, 6, "420,398"),
        ]);
        check(&a, &[]);
        check(&b, &[(3, 22, 2, 6)]);
    }

    #[test]
    fn sustained_full_bars_reset_both_baselines_even_without_a_zero() {
        let [a, b] = observed(&[
            (1, 5, 5, 5, "23,84"),
            (1, 5, 5, 5, "420,420"),
            (1, 6, 6, 5, "420,420"),
            (1, 6, 6, 6, "420,420"),
            (1, 7, 7, 7, "412,410"),
        ]);
        check(&a, &[(4, 8, 1, 7)]);
        check(&b, &[(4, 10, 1, 7)]);
    }

    #[test]
    fn missing_health_and_skipped_frames_or_player_clocks_break_continuity() {
        let [a, b] = observed(&[
            (1, 0, 0, 0, "420,420"),
            (1, 1, 1, 1, ","),
            (1, 1, 1, 1, "300,300"),
            (1, 3, 2, 2, "200,200"),
            (1, 4, 4, 3, "150,150"),
            (1, 5, 5, 5, "120,120"),
        ]);
        check(&a, &[(5, 30, 1, 5)]);
        check(&b, &[(4, 50, 1, 4)]);
    }

    #[test]
    fn absent_health_differs_from_zero_loss() {
        for result in observed(&[(1, 0, 0, 0, ",")])
            .into_iter()
            .chain(analyze(&Log::default()))
        {
            assert!(!result.available);
            assert_eq!(result.lost, 0);
            assert!(result.drops.is_empty());
        }
        for result in observed(&[(1, 0, 0, 0, "0,420")]) {
            check(&result, &[]);
        }
    }

    #[test]
    fn spaghetti_never_compares_separate_rounds() {
        let csv = b"qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,1,8,210,310,A,B
2,60,1,9,180,310,A,B
3,60,2,10,110,0,A,B
4,60,2,11,101,0,A,B";
        let [a, b] = analyze(&parse(csv, true).unwrap());
        check(&a, &[(1, 30, 1, 9), (3, 9, 2, 11)]);
        check(&b, &[]);
    }

    #[test]
    fn afterimage_uses_frame_numbers_and_joint_refills_without_round_ids() {
        let json = br#"{"type":"header","schema":1}
{"type":"frame","f":8,"p":[{"hp":100},{"hp":20}]}
{"type":"frame","f":9,"p":[{"hp":100},{"hp":0}]}
{"type":"frame","f":10,"p":[{"hp":420},{"hp":420}]}
{"type":"frame","f":11,"p":[{"hp":401},{"hp":420}]}
{"type":"frame","f":13,"p":[{"hp":300},{"hp":390}]}"#;
        let [a, b] = analyze(&parse(json, false).unwrap());
        check(&a, &[(3, 19, 0, 11)]);
        check(&b, &[(1, 20, 0, 9)]);
    }
}
