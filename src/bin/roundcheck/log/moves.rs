mod book;
mod hints;

pub(crate) fn hint(character: Option<u8>, name: &str) -> Option<&'static str> {
    let fighter = *roundcheck::CHARACTERS.get(usize::from(character?))?;
    let i = hints::HINTS
        .binary_search_by_key(&(fighter, name), |&(c, s, _)| (c, s))
        .ok()?;
    Some(hints::HINTS[i].2)
}

fn normal(fighter: Option<&str>, name: &str) -> Option<&'static str> {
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
            let &(_, notation, fighters) =
                book::VARIANTS.iter().find(|&&(key, _, _)| key == command)?;
            if fighter.is_some_and(|id| !fighters.contains(&id)) {
                return None;
            }
            notation
        }
    })
}

pub(crate) fn label(character: Option<u8>, name: &str) -> Option<String> {
    let fighter = character.and_then(|id| roundcheck::CHARACTERS.get(usize::from(id)).copied());
    match name {
        "NmlAtkThrow" => return Some("Throw  Ground Throw".into()),
        "NmlAtkAirThrow" => return Some("j.Throw  Air Throw".into()),
        _ => {}
    }
    if let Some(normal) = normal(fighter, name) {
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
        && let Some(attack) = normal(fighter, base)
    {
        return Some(format!("JR {attack}"));
    }
    let index = book::MOVES
        .binary_search_by_key(&(character, name), |&(fighter, state, _)| (fighter, state))
        .ok()?;
    Some(book::MOVES[index].2.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roundcheck::CHARACTERS;

    #[test]
    fn inferred_states_do_not_enter_the_move_meter() {
        for &(fighter, state, expected) in hints::HINTS {
            let id = CHARACTERS.iter().position(|&s| s == fighter).unwrap() as u8;
            assert_eq!(hint(Some(id), state), Some(expected));
            assert_eq!(label(Some(id), state), None);
            assert_eq!(hint(None, state), None);
        }
        for fighter in CHARACTERS {
            assert!(
                book::MOVES
                    .iter()
                    .chain(hints::HINTS)
                    .any(|&(c, _, _)| c == fighter),
                "{fighter}"
            );
        }
    }

    #[test]
    fn roster_keys_are_unique_sorted_and_reachable() {
        let mut previous = None;
        for &(fighter, state, expected) in book::MOVES {
            assert!(previous < Some((fighter, state)), "{fighter} {state}");
            previous = Some((fighter, state));
            let id = CHARACTERS.iter().position(|&n| n == fighter).unwrap() as u8;
            assert!(state.len() <= 32);
            assert!(
                state
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            );
            assert_eq!(label(Some(id), state).as_deref(), Some(expected));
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
            for state in ["ThrowExe", "AirThrowExe", "CounterBlitz", "NmlAtkThrowEnd"] {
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
            (19, "TST_Special5"),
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
