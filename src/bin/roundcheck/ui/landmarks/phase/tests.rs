use super::*;
use crate::ui::landmarks::tests::observed;

fn row(input: &str) -> Move {
    Move {
        input: input.into(),
        startup: "7".into(),
        active: "12(7)3".into(),
        recovery: "30".into(),
        name: String::new(),
        damage: String::new(),
        on_block: String::new(),
    }
}

#[test]
fn block_reference_can_survive_a_missing_start_without_inventing_a_phase() {
    let mut log = observed(7);
    for s in &mut log.samples[2..] {
        s.action[0] = "NmlAtk6A".into();
    }
    log.samples[1].observed.as_mut().unwrap().clocks = [2, 2];
    let mut six_p = row("6P");
    six_p.on_block = "-14".into();
    let rows = [six_p];
    let check = |log: &log::Log| block_command(log, 0, 5, Some(&rows)).unwrap().1;
    assert_eq!(check(&log).as_deref(), Some("-14"));
    assert!(inspect(&log, 0, 5, Some(&rows)).status(5).is_none());
    log.samples[4].observed.as_mut().unwrap().clocks = [5, 5];
    log.samples[4].action[0] = "CmnActStand".into();
    assert!(check(&log).is_none());
}

#[test]
fn block_reference_suppresses_variant_and_install_ambiguity() {
    let mut log = observed(4);
    let mut dipper = row("236K");
    dipper.on_block = "-19 [-14]".into();
    let rows = [dipper];
    log.samples[2].action[0] = "StunDipper".into();
    let check = |log: &log::Log| block_command(log, 0, 2, Some(&rows)).unwrap().1;
    assert_eq!(check(&log).as_deref(), Some("-19 [-14]"));
    log.samples[1].action[0] = "DragonInstall".into();
    assert!(check(&log).is_none());
    log.samples[2].action[0] = "NmlAtk5E".into();
    let mut dust = row("5D");
    dust.on_block = "-15".into();
    assert!(
        block_command(&log, 0, 2, Some(&[dust]))
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn reaction_cues_are_state_specific_and_independent_of_damage() {
    let mut log = observed(4);
    for (i, pose) in ["High", "Mid", "Crouch", "Air"].into_iter().enumerate() {
        let s = &mut log.samples[i];
        s.action = [
            format!("CmnAct{pose}GuardLoop"),
            "CmnActNokezoriLowLv3".into(),
        ];
        s.hp = Some([420 - i as u16, 420]);
        let guard = inspect(&log, 0, i, None);
        let hit = inspect(&log, 1, i, None);
        assert_eq!(guard.rail(), "Likely blockstun");
        assert_eq!(hit.rail(), "Likely hitstun");
        assert_eq!(guard.status(i as u32).unwrap().1, INFO);
        assert_eq!(hit.status(i as u32).unwrap().1, LILAC);
        assert_eq!(reaction(&format!("CmnAct{pose}GuardEnd")), None);
    }
    for name in [
        "CmnActNokezoriHighLv1",
        "CmnActNokezoriCrouchLv5",
        "CmnActNokezoriBottomLv4",
        "CmnActFloatDamage",
    ] {
        assert_eq!(reaction(name), Some(Reaction::Hit));
    }
    for name in [
        "CmnActGuardLanding",
        "CmnActMidGuardLoopEnd",
        "CmnActMidGuardPre",
        "CmnActBDownLoop",
        "CmnActNokezoriHighLv10",
        "CmnActNokezoriLowLv2End",
        "CmnActNokezoriOtherLv4",
        "CmnActLockWait",
        "GuardLoop",
        "Action 2",
        "",
    ] {
        assert_eq!(reaction(name), None, "{name}");
    }
}

#[test]
fn execution_keeps_the_parent_move_and_does_not_add_a_start() {
    for (id, from, to) in [
        (1, "NmlAtkThrow", "ThrowExe"),
        (5, "PotemkinBuster", "PotemkinBusterExe"),
        (26, "ABA_SP1_Land_Moroha", "ABA_SP1_Land_Moroha_exe"),
        (34, "KAO_SP12_NOY", "KAO_SP12_NOY_exe"),
    ] {
        let mut log = observed(6);
        log.characters = Some([id, 1]);
        log.samples[1].action[0] = from.into();
        for s in &mut log.samples[2..] {
            s.action[0] = to.into();
        }
        let usage = log::usage::analyze(&log);
        let detail = inspect(&log, 0, 4, None);
        assert_eq!(usage.moves[0].total, 1);
        assert_eq!(detail.label, usage.moves[0].rows[0].label);
        assert_eq!(detail.context.as_deref(), Some("Execution"));
        assert!(detail.status(4).is_none());
        log.samples[3].observed.as_mut().unwrap().clocks = [4, 3];
        assert_eq!(inspect(&log, 0, 4, None).context, None);
        log.samples[1].action[0] = "NmlAtk5B".into();
        assert_eq!(inspect(&log, 0, 2, None).context, None);
    }
}

#[test]
fn chained_actions_need_matching_states_character_and_continuity() {
    for (fighter, from, to) in [
        ("Baiken", "Kabari", "KabariHasei"),
        ("Elphelt", "ELP_Special3_Chudan", "ELP_Special3_Finish"),
        ("Ragna", "KAO_SP06_ID_Add1", "KAO_SP07_ID_Add2"),
        ("A.B.A", "ABA_SP5_Moroha", "ABA_SP6_Moroha"),
        ("Faust", "Hikimodoshi", "NiceShot"),
        ("Slayer", "sly_SP_03", "sly_SP_05"),
        ("Slayer", "sly_SP_04", "sly_SP_05"),
    ] {
        let id = crate::roster::id(fighter).unwrap() as u8;
        let mut log = observed(5);
        log.characters = Some([id, 1]);
        log.samples[1].action = [from.into(), from.into()];
        for s in &mut log.samples[2..] {
            s.action = [to.into(), to.into()];
        }
        let parent = log::moves::label(Some(id), from).unwrap();
        let detail = inspect(&log, 0, 4, None);
        assert_eq!(detail.context, Some(format!("Follow-up to {parent}")));
        assert_eq!(inspect(&log, 1, 4, None).context, None);
        assert_eq!(log::usage::analyze(&log).moves[0].total, 2);
        log.samples[1].round = 0;
        assert_eq!(inspect(&log, 0, 3, None).context, None);
        log.samples[1].round = 1;
        log.samples[1].frame = 0;
        assert_eq!(inspect(&log, 0, 3, None).context, None);
    }
}

#[test]
fn zoom_reuses_the_true_start_and_stops_estimating_at_discontinuities() {
    let mut log = observed(62);
    let rows = [row("236K")];
    for s in &mut log.samples[1..] {
        s.action[0] = "StunDipper".into();
    }
    let status = |log: &log::Log, i| inspect(log, 0, i, Some(&rows)).status(log.samples[i].frame);
    assert_eq!(status(&log, 19), Some(("Inactive gap (est.)".into(), TEXT)));
    assert_eq!(
        status(&log, 26),
        Some(("Active window 2 (est.)".into(), PRIMARY))
    );
    assert_eq!(status(&log, 29), Some(("Recovery (est.)".into(), DIM)));
    assert_eq!(status(&log, 59), None);
    assert_eq!(inspect(&log, 0, 26, None).status(26), None);
    for s in &mut log.samples[13..] {
        s.frame -= 1;
        s.observed.as_mut().unwrap().clocks = [s.frame; 2];
    }
    assert_eq!(status(&log, 26).unwrap().1, TEXT);
    assert_eq!(status(&log, 27).unwrap().1, PRIMARY);
    log.samples[10].observed.as_mut().unwrap().clocks = [10, 11];
    assert_eq!(status(&log, 27), None);
    log.samples[10].observed.as_mut().unwrap().clocks = [10, 10];
    log.samples[0].action[0] = "Action 2".into();
    assert_eq!(status(&log, 27), None);
    log.samples[0].action[0] = "CmnActStand".into();
    log.samples.remove(10);
    assert_eq!(status(&log, 26), None);
}

#[test]
fn ambiguous_commands_and_install_variants_keep_reference_timing_unknown() {
    let mut log = observed(4);
    log.samples[2].action[0] = "StunDipper".into();
    let rows = [row("236K"), row("236K")];
    assert!(!inspect(&log, 0, 2, Some(&rows)).has_reference);
    let rows = [row("236K"), row("DI 236K")];
    log.samples[1].action[0] = "DragonInstall".into();
    let detail = inspect(&log, 0, 2, Some(&rows));
    assert!(detail.context.unwrap().contains("variant unknown"));
    assert!(!detail.has_reference);
    assert!(!inspect(&log, 0, 2, Some(&rows[..1])).has_reference);
    log.samples[2].action[0] = "NmlAtk5E".into();
    assert!(!inspect(&log, 0, 2, Some(&[row("5D")])).has_reference);
    log.characters = Some([6, 1]);
    log.samples[2].action[0] = "Kuebiko".into();
    let detail = inspect(&log, 0, 2, Some(&[row("214P/K/S")]));
    assert_eq!(detail.context.as_deref(), Some("Variant unknown"));
    assert!(!detail.has_reference);
}

#[test]
fn slash_follow_up_uses_the_observed_route_before_matching_a_reference() {
    let mut log = observed(5);
    log.characters = Some([20, 1]);
    let rows = [row("f.SS")];
    log.samples[1].action[0] = "NmlAtk5CFar".into();
    log.samples[2].action[0] = "NmlAtk5CFar_2nd".into();
    let detail = inspect(&log, 0, 2, Some(&rows));
    assert_eq!(detail.label, "f.SS");
    assert!(detail.has_reference);
    assert_eq!(detail.context.as_deref(), Some("Follow-up to f.S"));
    log.samples[1].action[0] = "NmlAtk2C".into();
    let detail = inspect(&log, 0, 2, Some(&rows));
    assert_eq!(detail.label, "Slash follow-up");
    assert_eq!(Cache::new(&log).last_move(0, 3), "Slash follow-up");
    assert_eq!(detail.context.as_deref(), Some("Follow-up to 2S"));
    assert!(!detail.has_reference);
    log.characters = None;
    assert!(!inspect(&log, 0, 2, Some(&rows)).has_reference);
}

#[test]
fn same_clock_disagreements_never_anchor_a_phase_or_a_chain() {
    for (from, to) in [("NmlAtkThrow", "ThrowExe"), ("CmnActStand", "StunDipper")] {
        let mut log = observed(6);
        log.samples[1].action[0] = from.into();
        for s in &mut log.samples[2..] {
            s.action[0] = to.into();
        }
        let rows = [row("236K")];
        let before = inspect(&log, 0, 3, Some(&rows));
        assert!(before.context.is_some() || before.status(3).is_some());
        log.samples[1].observed.as_mut().unwrap().clocks = [2, 2];
        let held = inspect(&log, 0, 4, Some(&rows));
        assert!(held.context.is_none() && held.status(4).is_none());
        assert_eq!(
            inspect(&log, 0, 2, None).context.as_deref(),
            Some("Conflicting states")
        );
        log.samples[1].observed.as_mut().unwrap().clocks = [1, 1];
        log.samples[0].observed.as_mut().unwrap().clocks = [1, 1];
        log.samples[0].action[0] = "CmnActCrouchGuardLoop".into();
        assert!(inspect(&log, 0, 0, None).status(0).is_none());
        assert_eq!(
            inspect(&log, 0, 1, None).context.as_deref(),
            Some("Conflicting states")
        );
        let held = inspect(&log, 0, 3, Some(&rows));
        assert!(held.context.is_none() && held.status(3).is_none());
    }
}
