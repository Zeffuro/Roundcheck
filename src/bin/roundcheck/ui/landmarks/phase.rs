use super::*;
use crate::moves::{
    Move,
    timing::{Phase, Timing, timing},
};
use crate::ui::{brief, units};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Reaction {
    Hit,
    Block,
}

impl Reaction {
    fn style(self) -> (&'static str, u32) {
        match self {
            Self::Hit => ("Likely hitstun", LILAC),
            Self::Block => ("Likely blockstun", INFO),
        }
    }
}

fn reaction(name: &str) -> Option<Reaction> {
    match name {
        guard if log::guard::holding(guard) => Some(Reaction::Block),
        "CmnActFloatDamage" => Some(Reaction::Hit),
        _ => {
            let (pose, level) = name.strip_prefix("CmnActNokezori")?.split_once("Lv")?;
            (matches!(pose, "High" | "Low" | "Bottom" | "Crouch")
                && matches!(level, "1" | "2" | "3" | "4" | "5")
                && (pose != "Bottom" || level != "5"))
                .then_some(Reaction::Hit)
        }
    }
}

pub(super) fn reaction_color(name: &str) -> Option<u32> {
    reaction(name).map(|r| r.style().1)
}

fn execution(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("NmlAtkThrow", "ThrowExe")
            | ("NmlAtkAirThrow", "AirThrowExe")
            | ("ABA_SP1_Land", "ABA_SP1_Land_exe")
            | ("ABA_SP1_Land_Moroha", "ABA_SP1_Land_Moroha_exe")
            | ("PotemkinBuster", "PotemkinBusterExe")
            | ("TsuraneSanzuWatashi", "TsuraneSanzuWatashiExe")
            | ("KAO_SP12_NOY", "KAO_SP12_NOY_exe")
            | ("sly_ULT_01", "sly_ULT_01_exe")
            | ("UNI_ULT00_MDBuster", "UNI_ULT00_MDBuster_exe")
    )
}

fn follow_up(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("NmlAtk5D", "NmlAtk5D_2nd" | "NmlAtk5D2nd")
            | ("NmlAtk5CFar" | "NmlAtk2C", "NmlAtk5CFar_2nd")
            | ("NmlAtk2C", "NmlAtk2C_2nd")
            | ("ABA_SP5", "ABA_SP6")
            | ("ABA_SP5_Moroha", "ABA_SP6_Moroha")
            | ("Kabari", "KabariHasei")
            | ("Tsukimasu", "Hikimodoshi")
            | ("Hikimodoshi", "NiceShot")
            | ("Rensengeki", "Rensen_Bomb_Just")
            | ("HammerFall", "HammerFallBrake")
            | ("IrukasanYokoC" | "IrukasanYokoD", "IrukasanJump")
            | (
                "sly_SP_03" | "sly_SP_04",
                "sly_SP_05" | "sly_SP_06" | "sly_SP_07" | "sly_SP_08"
            )
            | ("ELP_Special3_Start", "ELP_Special3_Start_easy_2nd")
            | (
                "ELP_Special3_Start" | "ELP_Special3_Start_easy_2nd",
                "ELP_Special3_Chudan" | "ELP_Special3_Gedan"
            )
            | (
                "ELP_Special3_Chudan" | "ELP_Special3_Gedan",
                "ELP_Special3_Finish" | "ELP_Special3_Chudan_2nd" | "ELP_Special3_Gedan_2nd"
            )
            | ("KAO_SP01_HF", "KAO_SP02_HF_Add")
            | ("KAO_SP03_GH_Land" | "KAO_SP03_GH_Air", "KAO_SP04_GH_Add")
            | (
                "KAO_SP05_ID_HS_Air" | "KAO_SP05_ID_HS_Land",
                "KAO_SP06_ID_Add1"
            )
            | ("KAO_SP06_ID_Add1", "KAO_SP07_ID_Add2")
            | ("KAO_SP10_NE", "KAO_SP11_NE_Add")
            | ("USG_Special_05", "USG_Special_07")
            | ("BeakDriver", "BeakDriver_Add")
            | ("ElkHunt", "ElkHunt_Add")
            | ("HawkBaker", "HawkBaker_Add")
    )
}

pub(in crate::ui) struct Meter {
    pub(in crate::ui) label: String,
    pub(in crate::ui) context: Option<String>,
    pub(in crate::ui) has_reference: bool,
    reaction: Option<Reaction>,
    estimate: Option<(u32, Timing)>,
}

impl Meter {
    fn phase(&self, frame: u32) -> Option<(Phase, u32)> {
        let (start, timing) = self.estimate.as_ref()?;
        let phase = timing.phase(frame.checked_sub(*start)?)?;
        let color = match phase {
            Phase::Startup => WARNING,
            Phase::Active(_) => PRIMARY,
            Phase::Gap => TEXT,
            Phase::Recovery => DIM,
        };
        Some((phase, color))
    }

    pub(in crate::ui) fn status(&self, frame: u32) -> Option<(String, u32)> {
        if let Some(reaction) = self.reaction {
            let (text, color) = reaction.style();
            return Some((text.into(), color));
        }
        let (phase, color) = self.phase(frame)?;
        let name = match phase {
            Phase::Startup => "Startup".into(),
            Phase::Active(n) => format!("Active window {n}"),
            Phase::Gap => "Inactive gap".into(),
            Phase::Recovery => "Recovery".into(),
        };
        Some((format!("{name} (est.)"), color))
    }

    pub(super) fn rail(&self) -> String {
        if let Some(reaction) = self.reaction {
            return reaction.style().0.into();
        }
        if let Some(context) = &self.context {
            return format!("{}    {context}", self.label);
        }
        self.label.clone()
    }

    pub(super) fn paint_estimate(
        &self,
        c: &Canvas,
        log: &log::Log,
        axis: &Axis,
        range: std::ops::Range<usize>,
        seat: usize,
        y: i32,
    ) {
        for i in range {
            if !log::usage::consistent_action(&log.samples, seat, i) {
                break;
            }
            let Some((_, color)) = self.phase(log.samples[i].frame) else {
                break;
            };
            let left = axis.x(i);
            c.fill([left, y, (axis.x(i + 1) - left).max(1), 3], color);
        }
    }
}

pub(in crate::ui) fn meter(a: &App, log: &log::Log, seat: usize, i: usize) -> Meter {
    let rows = a.linked_log().and_then(|_| a.reference.rows(seat));
    inspect(log, seat, i, rows)
}

fn after_install(log: &log::Log, seat: usize, start: usize) -> bool {
    let sample = &log.samples[start];
    let name = sample.action[seat].as_str();
    matches!(
        name,
        "StunEdge1"
            | "StunEdge2"
            | "AirStunEdge1"
            | "AirStunEdge2"
            | "VaporThrustC"
            | "VaporThrustD"
            | "AirVaporThrustC"
            | "AirVaporThrustD"
            | "StunDipper"
            | "FadulArc"
            | "Diaekura"
            | "SacredEdge"
            | "RideTheLightning"
            | "AirRideTheLightning"
    ) && log.samples[..start]
        .iter()
        .rev()
        .take_while(|s| s.round == sample.round)
        .any(|s| s.action[seat] == "DragonInstall")
}

// A stable named move can identify a reference even when its startup clock is missing.
pub(in crate::ui) fn block_command(
    log: &log::Log,
    seat: usize,
    i: usize,
    rows: Option<&[Move]>,
) -> Option<(String, Option<String>)> {
    let state = &log.samples[i].action[seat];
    let id = log.characters?[seat];
    let (label, allowed) = if state == "NmlAtk5CFar_2nd" {
        let detail = inspect(log, seat, i, rows);
        (detail.label, detail.has_reference)
    } else {
        let label = data::move_label(Some(id), state)?;
        let command = label.split("  ").next()?;
        let known =
            !command.contains(['X', '/']) && state != "NmlAtk5E" && !after_install(log, seat, i);
        (command.into(), known)
    };
    let value = rows
        .filter(|_| allowed && log::usage::consistent_action(&log.samples, seat, i))
        .and_then(|rows| brief::unique(rows, &label))
        .map(|m| brief::field(&m.on_block))
        .filter(|value| value != "?");
    Some((label, value))
}

fn inspect(log: &log::Log, seat: usize, i: usize, rows: Option<&[Move]>) -> Meter {
    let sample = &log.samples[i];
    let name = sample.action[seat].as_str();
    let id = log.characters.map(|c| c[seat]);
    let label = data::move_label(id, name);
    let recognized = label.is_some();
    let mut meter = Meter {
        has_reference: false,
        label: label.unwrap_or_else(|| units::label(log, sample, seat)),
        context: None,
        reaction: reaction(name),
        estimate: None,
    };
    if !log::usage::consistent_action(&log.samples, seat, i) {
        meter.reaction = None;
        meter.context = Some("Conflicting states".into());
        return meter;
    }
    if !recognized && !name.ends_with("Exe") && !name.ends_with("_exe") {
        meter.context = match name {
            guard if log::guard::ending(guard) => Some("Guard ending".into()),
            "CmnActGuardLanding" => Some("Guard landing".into()),
            _ if name.starts_with("WSB_") || name.starts_with("WorldSideBreak_") => None,
            _ => log::moves::context(id, name).map(str::to_owned),
        };
        return meter;
    }
    let mut start = i;
    while start > 0 {
        let prev = &log.samples[start - 1];
        if prev.round != sample.round || !data::adjacent(prev, &log.samples[start]) {
            return meter;
        }
        if prev.action[seat] != name {
            break;
        }
        start -= 1;
    }
    if (start > 0 && !log::usage::consistent_action(&log.samples, seat, start - 1))
        || (start != i && !log::usage::consistent_action(&log.samples, seat, start))
    {
        return meter;
    }
    let prev = start.checked_sub(1).map(|p| &log.samples[p]);
    let first = &log.samples[start];
    let from = prev.map_or("", |s| s.action[seat].as_str());
    if let Some(parent) = log::moves::label(id, from) {
        if execution(from, name) {
            meter.label = parent;
            meter.context = Some("Execution".into());
            return meter;
        }
        if id.is_some() && follow_up(from, name) && recognized {
            meter.context = Some(format!("Follow-up to {parent}"));
        }
    }
    if !recognized || id.is_none() {
        return meter;
    }
    if name == "NmlAtk5CFar_2nd" {
        match from {
            "NmlAtk5CFar" if rows.is_some_and(|r| brief::unique(r, "f.SS").is_some()) => {
                meter.label = "f.SS".into();
            }
            _ => return meter,
        }
    }
    let command = meter.label.split("  ").next().unwrap_or_default();
    if command.contains('X')
        || (command.contains('/') && meter.context.is_none())
        || name == "NmlAtk5E"
    {
        meter
            .context
            .get_or_insert_with(|| "Variant unknown".into());
        return meter;
    }
    if after_install(log, seat, start) {
        meter.context = Some("After Dragon Install, variant unknown".into());
        return meter;
    }
    let Some(rows) = rows else { return meter };
    let Some(row) = brief::unique(rows, &meter.label) else {
        return meter;
    };
    meter.has_reference = true;
    if prev.is_some_and(|s| first.frame.checked_sub(s.frame) == Some(1))
        && !matches!(from, "" | "Unknown action")
        && !from.starts_with("Action ")
        && let Some(timing) = timing(row)
    {
        meter.estimate = Some((first.frame, timing));
    }
    meter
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
    let t = timing(&m).unwrap();
    assert_eq!(t.phase(5), Some(Phase::Startup));
    assert_eq!(t.phase(6), Some(Phase::Active(1)));
    assert_eq!(t.phase(9), Some(Phase::Recovery));
    assert_eq!(t.phase(18), None);
    for unknown in ["6+2", "4~8", "0", "?"] {
        m.startup = unknown.into();
        assert_eq!(timing(&m), None);
    }
}
