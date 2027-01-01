pub(crate) mod evidence;

use crate::{
    move_data::{self, Variant},
    roster,
};

fn fighter_name(character: Option<u8>) -> Option<&'static str> {
    roster::packed(usize::from(character?))
}

pub(crate) fn hint(character: Option<u8>, name: &str) -> Option<&'static str> {
    move_data::active().hint(fighter_name(character)?, name)
}

pub(crate) fn context(character: Option<u8>, name: &str) -> Option<&'static str> {
    match name {
        "HomingJump" | "HomingJumpLoop" => Some("Homing jump"),
        "WinActionWait" => Some("Victory pose"),
        "ThrowExe" | "AirThrowExe" => Some("Throw animation"),
        _ if name.starts_with("WSB_") || name.starts_with("WorldSideBreak_") => Some("Wall break"),
        _ if name.ends_with("Exe") || name.ends_with("_exe") => Some("Move execution"),
        _ if name
            .strip_prefix("Action ")
            .is_some_and(|id| id.parse::<u32>().is_ok()) =>
        {
            Some("Missing state name")
        }
        _ => match (fighter_name(character)?, name) {
            ("Faust", "CrouchFWalk" | "CrouchBWalk") => Some("Crouching movement"),
            ("Zato", "Fly") => Some("Flight"),
            ("Ino", "AirHover_6") => Some("Air hover"),
            ("A.B.A", "ABA_Moroha_End") => Some("Jealous Rage ended"),
            _ => None,
        },
    }
}

fn normal<'a>(fighter: Option<&str>, name: &str, variants: &'a [Variant]) -> Option<&'a str> {
    let command = name.strip_prefix("NmlAtk")?;
    Some(match command {
        "5A" => "5P",
        "5B" => "5K",
        "5CNear" => "c.S",
        "5CFar" => "f.S",
        "5D" => "5H",
        "5E" => "5D",
        "2A" => "2P",
        "2B" => "2K",
        "2C" => "2S",
        "2D" if fighter != Some("HappyChaos") => "2H",
        "2E" => "2D",
        "6A" => "6P",
        "6D" if fighter != Some("HappyChaos") => "6H",
        "Air5A" => "j.P",
        "Air5B" => "j.K",
        "Air5C" => "j.S",
        "Air5D" => "j.H",
        "Air5E" => "j.D",
        _ => {
            let (_, notation, fighters) = variants.iter().find(|(key, _, _)| key == command)?;
            if fighter.is_some_and(|id| !fighters.iter().any(|f| f == id)) {
                return None;
            }
            notation
        }
    })
}

pub(crate) fn label(character: Option<u8>, name: &str) -> Option<String> {
    let fighter = fighter_name(character);
    let data = move_data::active();
    shared(fighter, name, &data.variants)
        .or_else(|| data.verified(fighter?, name).map(str::to_owned))
}

pub(crate) fn shared(fighter: Option<&str>, name: &str, variants: &[Variant]) -> Option<String> {
    match name {
        "CounterBlitz" => return Some("ch6D  Counter Blitz".into()),
        "DustFinish" => return Some("j.XX during Homing Jump  Finish Blow".into()),
        "NmlAtkThrow" => return Some("Throw  Ground Throw".into()),
        "NmlAtkAirThrow" => return Some("j.Throw  Air Throw".into()),
        _ => {}
    }
    if let Some(normal) = normal(fighter, name, variants) {
        return Some(normal.to_owned());
    }
    let character = fighter?;
    if character == "Leo"
        && let Some([button @ b'A'..=b'E']) = name.strip_prefix("Semuke5").map(str::as_bytes)
    {
        let key = char::from(b"PKSHD"[usize::from(button - b'A')]);
        return Some(format!("bt.{key}"));
    }
    if character == "A.B.A"
        && let Some(base) = name.strip_suffix("_Moroha")
        && let Some(attack) = normal(fighter, base, variants)
    {
        return Some(format!("JR {attack}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use roundcheck::CHARACTERS;

    #[test]
    fn inferred_states_do_not_enter_the_move_meter() {
        let book = move_data::active();
        for (fighter, state, expected) in &book.hints {
            let id = roster::id(fighter).unwrap() as u8;
            assert_eq!(hint(Some(id), state), Some(expected.as_str()));
            assert_eq!(label(Some(id), state), None);
            assert_eq!(hint(None, state), None);
        }
        for fighter in CHARACTERS {
            assert!(
                book.moves
                    .iter()
                    .chain(&book.hints)
                    .any(|(c, _, _)| c == fighter),
                "{fighter}"
            );
        }
    }

    #[test]
    fn roster_keys_are_unique_sorted_and_reachable() {
        let mut previous = None;
        for (fighter, state, expected) in &move_data::active().moves {
            assert!(previous < Some((fighter, state)), "{fighter} {state}");
            previous = Some((fighter, state));
            let id = roster::id(fighter).unwrap() as u8;
            assert!(state.len() <= 32);
            assert!(
                state
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            );
            assert_eq!(label(Some(id), state).as_deref(), Some(expected.as_str()));
            assert_eq!(label(None, state), None);
            assert_eq!(label(Some(255), state), None);
        }
    }

    #[test]
    fn command_normals_obey_the_roster_even_without_a_special_mapping() {
        for id in [29, 33] {
            assert_eq!(label(Some(id), "NmlAtk6B").as_deref(), Some("6K"));
            assert_eq!(label(Some(id), "NmlAtk6C"), None);
        }
        assert_eq!(label(Some(0), "NmlAtk6B"), None);
        assert_eq!(label(Some(0), "NmlAtk6C").as_deref(), Some("6S"));
        assert_eq!(label(Some(17), "NmlAtk2D"), None);
        assert_eq!(label(Some(2), "NmlAtkAir2D").as_deref(), Some("j.2H"));
        assert_eq!(label(Some(26), "NmlAtkAir2D_Moroha"), None);
        assert_eq!(label(Some(1), "NmlAtk5CFar_2nd"), None);
        assert_eq!(label(None, "NmlAtk9E"), None);
    }

    #[test]
    fn shared_throws_and_character_specific_normals_do_not_match_execution_states() {
        for id in 0..CHARACTERS.len() as u8 {
            assert_eq!(
                label(Some(id), "NmlAtkThrow").as_deref(),
                Some("Throw  Ground Throw")
            );
            assert_eq!(
                label(Some(id), "NmlAtkAirThrow").as_deref(),
                Some("j.Throw  Air Throw")
            );
            assert_eq!(
                label(Some(id), "CounterBlitz").as_deref(),
                Some("ch6D  Counter Blitz")
            );
            assert_eq!(
                label(Some(id), "DustFinish").as_deref(),
                Some("j.XX during Homing Jump  Finish Blow")
            );
            for state in [
                "ThrowExe",
                "AirThrowExe",
                "CounterBlitzExe",
                "DustFinishEnd",
                "NmlAtkThrowEnd",
            ] {
                assert_eq!(label(Some(id), state), None);
            }
        }
        assert_eq!(label(Some(10), "Semuke5D").as_deref(), Some("bt.H"));
        assert_eq!(
            label(Some(26), "NmlAtkAir5C_Moroha").as_deref(),
            Some("JR j.S")
        );
        assert_eq!(label(Some(10), "NmlAtkAir5C_Moroha"), None);
        assert_eq!(label(Some(26), "Semuke5D"), None);
        assert_eq!(label(Some(10), "Semuke5D_extra"), None);
    }

    #[test]
    fn variants_respect_character_case_and_input_evidence() {
        for (id, state, expected) in [
            (12, "Special4", "236K  Trovão"),
            (15, "AirSwing_pattern5", "j.89632H  Air Behemoth Typhoon"),
            (18, "Kabari", "41236H  H Kabari"),
            (18, "HimoKabari", "41236S  S Kabari"),
            (23, "Magic_air", "j.236X  Chant"),
            (27, "sly_ULT_01", "236236H  Last Horizon"),
            (27, "sly_ULT_02", "632146S  Super Mappa Hunch"),
            (34, "KAO_SP05_ID_HS_Air", "j.623H  Air H Inferno Divider"),
            (34, "KAO_SP05_ID_S_Land", "623S  S Inferno Divider"),
        ] {
            assert_eq!(label(Some(id), state).as_deref(), Some(expected));
        }
        for (id, state) in [
            (0, "GunFlameExtra"),
            (1, "GunFlame"),
            (15, "Swing_pattern7"),
            (19, "TST_Special5_exe"),
            (22, "Special4"),
            (23, "AttackMagic_01"),
            (27, "SLY_ULT_01"),
            (29, "VEN_Special_01"),
            (33, "ABS_Special_02_Air"),
            (34, "KAO_SP12_NOY_exe"),
        ] {
            assert_eq!(label(Some(id), state), None);
        }
    }

    #[test]
    fn usage_keeps_follow_ups_and_skips_execution_and_wrong_seat() {
        let csv = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,1,7,420,420,PotemkinBuster,Kabari
2,60,1,8,420,420,PotemkinBuster,Kabari
3,60,1,9,420,420,PotemkinBusterExe,KabariHasei
4,60,1,10,420,420,Kabari,PotemkinBuster";
        let mut log = crate::log::parse(csv.as_bytes(), true).unwrap();
        log.characters = Some([5, 18]);
        let usage = crate::log::usage::analyze(&log);
        assert_eq!(usage.actions[0].total, 3);
        assert_eq!(usage.moves[0].total, 1);
        assert_eq!(usage.moves[0].rows[0].label, "632146P  Potemkin Buster");
        assert_eq!(usage.moves[1].total, 2);
        assert_eq!(usage.moves[1].rows[1].label, "41236H~H  Kabari Followup");
        assert_eq!(usage.moves[1].rows[1].indices, [2]);
    }

    #[test]
    fn retail_mappings_keep_shared_commands_and_variants_distinct() {
        for (seat, state, expected) in [
            (32, "USG_Special_02_Air", "j.236S  Air Gekirin"),
            (32, "USG_Special_02", "236S  Gekirin"),
            (32, "USG_Special_04", "22K/S/H  Asanagi no Kokyuu"),
            (19, "TST_Special5", "214K  Possession"),
            (19, "TST_Special6", "j.214K  Air Possession"),
            (2, "Arisugawa", "214P/K  Arisugawa Sparkle"),
            (23, "Draw_or_Discard_air", "j.214X  Air Draw or Discard"),
            (33, "ABS_Special_03", "214S  KY-zen Blitz"),
            (33, "ABS_Special_02_Land", "236S  Jun-KY Bargain"),
        ] {
            assert_eq!(label(Some(seat), state).as_deref(), Some(expected));
            assert_eq!(hint(Some(seat), state), None);
            assert_eq!(label(Some(1), state), None);
            assert_eq!(label(Some(seat), &format!("{state}_exe")), None);
        }
        assert!(hint(Some(32), "USG_Special_06").is_some());
        assert_eq!(label(Some(32), "USG_Special_06"), None);
        assert_eq!(context(Some(6), "CrouchFWalk"), Some("Crouching movement"));
        assert_eq!(context(Some(1), "CrouchFWalk"), None);
    }

    #[test]
    fn reviewed_follow_ups_require_the_right_fighter_and_exact_state() {
        for (seat, state, expected) in [
            (6, "NmlAtk5D2nd", "5HH  5H follow-up"),
            (20, "NmlAtk5D_2nd", "H  5H follow-up"),
            (30, "NmlAtkC_2C", "S~2S  2S follow-up"),
            (30, "NmlAtkD_2D", "H~2H  2H follow-up"),
            (30, "NmlAtkD_5D", "H~5H  5H follow-up"),
            (25, "NmlAtk5D_2nd", "5HH  5H follow-up"),
            (31, "NmlAtk2C_2nd", "2SS  2S follow-up"),
            (6, "Hikimodoshi", "41236K 4  Pull Back"),
            (6, "NiceShot", "41236K 4 H  Hole in One!"),
        ] {
            assert_eq!(label(Some(seat), state).as_deref(), Some(expected));
            assert_eq!(label(None, state), None);
            assert_eq!(label(Some(1), state), None);
            assert_eq!(label(Some(seat), &format!("{state}_exe")), None);
        }
        assert_eq!(label(Some(20), "NmlAtk5D2nd"), None);
        assert_eq!(label(Some(6), "NmlAtk5D_2nd"), None);
        assert_eq!(label(Some(30), "NmlAtkC_5C"), None);
        assert_eq!(label(Some(6), "NiceShot_NoHasei"), None);
        assert_eq!(label(Some(6), "HikimodoshiExe"), None);
    }

    #[test]
    fn reviewed_family_and_stance_starts_exclude_interruptions_and_unseen_variants() {
        let csv = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,1,1,420,420,Kuebiko,ABA_SP1_Land_Moroha
2,60,1,2,420,420,Kuebiko,ABA_SP1_Land_exe
3,60,1,3,420,420,Kuebiko,ABA_SP2
4,60,1,4,420,420,Kuebiko,ABA_SP3_Moroha
5,60,1,5,420,420,CmnActNokezoriHighLv3,ABA_SP7
6,60,1,6,420,420,Kuebiko,ABA_SP8
7,60,1,7,420,420,Kuebiko_exe,ABA_SP2_Moroha";
        let mut log = crate::log::parse(csv.as_bytes(), true).unwrap();
        log.characters = Some([6, 26]);
        let usage = crate::log::usage::analyze(&log);
        assert_eq!(usage.moves[0].total, 2);
        assert_eq!(usage.moves[0].rows[0].indices, [0, 5]);
        assert_eq!(usage.moves[0].rows[0].label, "214P/K/S  Scarecrow");
        assert_eq!(usage.moves[1].total, 6);
        for (i, expected) in [
            (0, "JR 214H  JR Bonding and Dissolving"),
            (2, "63214P  Changing and Swaying"),
            (3, "JR 214K  JR Haul and Heed"),
            (4, "214S  Frenzy and Astonishment"),
            (5, "623H  Judgment and Sentiment"),
            (6, "JR 63214P  JR Changing and Swaying"),
        ] {
            let state = &log.samples[i].action[1];
            assert_eq!(label(Some(26), state).as_deref(), Some(expected));
            assert_eq!(hint(Some(26), state), None);
            assert_eq!(label(Some(6), state), None);
        }
        assert!(hint(Some(26), "ABA_ULT2_Moroha").is_some());
        assert!(hint(Some(6), "Kuebiko").is_none());
        assert_eq!(label(Some(26), "Kuebiko"), None);
    }

    #[test]
    fn reviewed_starts_skip_execution_recovery_and_unconfirmed_variants() {
        let csv = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,1,1,420,420,ABA_SP1_Land,UNI_SP03_Dipper
2,60,1,2,420,420,ABA_SP1_Land_exe,UNI_SP03_Dipper
3,60,1,3,420,420,ABA_Moroha_End,UNI_SP00_Edge
4,60,1,4,420,420,ABA_SP5_Moroha,UNI_SP04_Sever
5,60,1,5,420,420,ABA_SP6_Moroha,UNI_ULT00_MDBuster_exe
6,60,1,6,420,420,ABA_SP1_Air,UNI_SP05_Slash";
        let mut log = crate::log::parse(csv.as_bytes(), true).unwrap();
        log.characters = Some([26, 30]);
        let summary = crate::log::usage::analyze(&log);
        for (seat, indices) in [&[0, 3, 4][..], &[0, 2, 3, 5][..]].into_iter().enumerate() {
            let meter = &summary.moves[seat];
            assert_eq!(meter.total, indices.len());
            assert_eq!(
                meter
                    .rows
                    .iter()
                    .flat_map(|r| &r.indices)
                    .copied()
                    .collect::<Vec<_>>(),
                indices
            );
        }
        assert_eq!(
            label(Some(30), "UNI_SP00_Edge").as_deref(),
            Some("236H  A.M.T.G. Streak")
        );
        assert_eq!(
            label(Some(30), "UNI_ULT00_MDBuster").as_deref(),
            Some("632146S  Megadeath Buster")
        );
        assert_eq!(
            label(Some(1), "Lightning").as_deref(),
            Some("214P  Lightning Strike")
        );
        assert!(hint(Some(26), "ABA_SP1_Air").is_some());
        assert!(hint(Some(26), "ABA_SP1_Land").is_none());
    }

    #[test]
    fn normal_variants_and_unknown_states_are_distinct() {
        for (state, expected) in [
            ("NmlAtk5CNear", "c.S"),
            ("NmlAtk5CFar", "f.S"),
            ("NmlAtk5CFar_2nd", "f.S follow-up"),
            ("NmlAtkAir5C", "j.S"),
            ("NmlAtkAir2D", "j.2H"),
            ("NmlAtk6A", "6P"),
            ("NmlAtk2E", "2D"),
        ] {
            assert_eq!(label(None, state).as_deref(), Some(expected));
        }
        for state in [
            "Action 7",
            "CmnActStand",
            "NmlAtk2AExtra",
            "NmlAtk5Z",
            "NmlAtk5",
        ] {
            assert!(label(Some(1), state).is_none());
        }
        assert!(label(Some(20), "Diaekura").is_none());
        assert!(label(None, "Diaekura").is_none());
        assert!(label(Some(1), "Diaekura").unwrap().starts_with("214S"));
        assert!(
            label(Some(20), "YOYO_236S_Land")
                .unwrap()
                .starts_with("236S")
        );
    }
}
