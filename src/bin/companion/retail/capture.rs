use super::{Game, Result, progress, queue};
pub(super) mod overlay;
use roundcheck::strive::{CANCEL_COLUMNS, TIMING_COLUMNS, battle, player};
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

mod routes;
const LIMIT: u32 = 100_000;
const CSV_HEADER: &str = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs";

fn state_name(command: &[u8; 36]) -> Option<[u8; 32]> {
    if command[..4] != [0; 4] {
        return None;
    }
    let name = command[4..].split(|&b| b == 0).next()?;
    if !name.first()?.is_ascii_alphabetic()
        || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return None;
    }
    let mut value = [0; 32];
    value[..name.len()].copy_from_slice(name);
    Some(value)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct Player {
    mask: u16,
    action: u32,
    bbs: [u8; 32],
    x: i32,
    y: i32,
    facing: u32,
    tension: u32,
    burst: u32,
    hp: u32,
    action_time: i32,
    hitstop: i32,
    enable_flags: u32,
    attack_flags: u32,
    contact: bool,
    routes: Option<u32>,
    blockstun: i32,
    hitstun: i32,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct Step {
    round: u32,
    frame: u32,
    clock: [u32; 2],
    players: [Player; 2],
}

impl Step {
    fn write_csv(&self, csv: &mut impl Write) -> io::Result<()> {
        write!(
            csv,
            "{},{},{},{}",
            self.round, self.frame, self.clock[0], self.clock[1]
        )?;
        for p in self.players {
            write!(csv, ",{},{},{},{},{}", p.mask, p.action, p.x, p.y, p.facing)?;
        }
        for p in self.players {
            write!(csv, ",{},{}", p.tension, p.burst)?;
        }
        write!(csv, ",{},{}", self.players[0].hp, self.players[1].hp)?;
        for p in &self.players {
            write!(
                csv,
                ",{}",
                std::str::from_utf8(&p.bbs).unwrap().trim_end_matches('\0')
            )?;
        }
        for p in &self.players {
            write!(
                csv,
                ",{},{},{},{},{}",
                p.action_time, p.hitstop, p.enable_flags, p.blockstun, p.hitstun
            )?;
        }
        for p in &self.players {
            write!(csv, ",{},{}", p.attack_flags, u8::from(p.contact))?;
        }
        for p in &self.players {
            write!(csv, ",")?;
            if let Some(bits) = p.routes {
                write!(csv, "{bits}")?;
            }
        }
        writeln!(csv)
    }
}

impl Game {
    fn script_state(&self, entity: usize) -> Option<[u8; 32]> {
        // BBScript commands are bytecode, so a valid address need not be pointer-aligned.
        let address = || {
            self.bytes(entity + player::SCRIPT)
                .ok()
                .map(usize::from_le_bytes)
        };
        let ptr = address()?;
        let command = self.bytes::<36>(ptr).ok()?;
        if address()? != ptr {
            return None;
        }
        state_name(&command)
    }

    fn player(&self, engine: usize, index: usize) -> Result<Option<Player>> {
        let entity = self.pointer(engine + battle::ENTITY + index * battle::SEAT)?;
        if entity == 0 {
            return Ok(None);
        }
        let position = self.bytes::<12>(entity + player::POSITION)?;
        let facing = u32::from_le_bytes(position[..4].try_into()?);
        let action = self.counter(entity + player::ACTION)?;
        // Three 0x7e-byte controller histories per seat. The first holds the current flags.
        let mask =
            u16::from_le_bytes(self.bytes(engine + battle::INPUT + index * battle::INPUT_STRIDE)?);
        let hp = self.counter(entity + player::HP)?;
        if hp > 420 || facing > 1 || (action > 4096 && action != u32::MAX) {
            return Err("Unexpected player layout in offline replay".into());
        }
        let attack_flags = self.counter(entity + player::ATTACK_FLAGS)?;
        let contact = self.counter(entity + player::CONTACT_FLAGS)? & player::CONTACT != 0;
        Ok(Some(Player {
            mask,
            hp,
            action_time: self.counter(entity + player::ACTION_TIME)? as i32,
            hitstop: self.counter(entity + player::HITSTOP)? as i32,
            attack_flags,
            contact,
            routes: routes::matching(attack_flags, contact, |offset| {
                self.counter(entity + offset).ok()
            }),
            enable_flags: self.counter(entity + player::ENABLE_FLAGS)?,
            blockstun: self.counter(entity + player::BLOCKSTUN)? as i32,
            hitstun: self.counter(entity + player::HITSTUN)? as i32,
            action,
            bbs: self.script_state(entity).unwrap_or_default(),
            tension: self.counter(engine + battle::TENSION + index * battle::SEAT)?,
            burst: self.counter(engine + battle::BURST + index * 4)?,
            facing,
            x: i32::from_le_bytes(position[4..8].try_into()?),
            y: i32::from_le_bytes(position[8..].try_into()?),
        }))
    }

    fn sample(&self, battle: (usize, usize)) -> Result<Option<Step>> {
        if self.battle()? != Some(battle) {
            return Err("Offline battle ended or changed".into());
        }
        let (engine, rounds) = battle;
        let Some(clock) = self.cursors()? else {
            return Ok(None);
        };
        let frame = self.counter(engine + battle::FRAME)?;
        let round = self.counter(rounds + battle::ROUND)?;
        if round > 32 || frame > LIMIT || clock.iter().any(|&v| v > LIMIT) {
            return Err("Replay counters out of range".into());
        }
        let (Some(a), Some(b)) = (self.player(engine, 0)?, self.player(engine, 1)?) else {
            return Ok(None);
        };
        if frame != self.counter(engine + battle::FRAME)?
            || round != self.counter(rounds + battle::ROUND)?
            || self.cursors()? != Some(clock)
        {
            return Ok(None);
        }
        if self.battle()? != Some(battle) {
            return Err("Offline battle changed while sampling".into());
        }
        Ok(Some(Step {
            round,
            frame,
            clock,
            players: [a, b],
        }))
    }
}

#[derive(Default)]
struct Diagnostic {
    last: Option<Step>,
    samples: u32,
    conflicts: u32,
}

impl Diagnostic {
    fn record(
        &mut self,
        mut csv: impl Write,
        total: [u32; 2],
        mut poll: impl FnMut() -> Result<Option<Step>>,
        mut report: impl FnMut([u32; 2]),
    ) -> Result<()> {
        writeln!(csv, "{CSV_HEADER}{TIMING_COLUMNS}{CANCEL_COLUMNS}")?;
        if !total.iter().all(|n| (1..=LIMIT).contains(n)) {
            return Err("Replay length out of range".into());
        }
        while self.samples < LIMIT {
            let Some(step) = poll()?.filter(|s| Some(*s) != self.last) else {
                if let Some(last) = self.last {
                    report(last.clock);
                }
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            if let Some(prev) = self.last
                && (step.round < prev.round
                    || step.round > prev.round + 1
                    || (step.round == prev.round && step.frame < prev.frame)
                    || (0..2).any(|s| step.clock[s] < prev.clock[s]))
            {
                return Err("Replay round, frame or clock reset".into());
            }
            step.write_csv(&mut csv)?;
            self.samples += 1;
            if let Some(prev) = self.last.replace(step)
                && step.round == prev.round
                && step.frame == prev.frame
            {
                self.conflicts += 1;
            }
            report(step.clock);
            if step.clock.iter().zip(total).all(|(&clock, n)| clock >= n) {
                return Ok(());
            }
        }
        Err("Replay sample limit reached".into())
    }
}

pub(super) fn diagnose(
    (game, mut on_tick): (&Game, impl FnMut([u32; 2]) -> Result<()>),
    battle: (usize, usize),
    dir: &Path,
    total: [u32; 2],
    timeout: Duration,
    timeline: &mut overlay::Timeline,
    mut video: Option<&mut super::video::Recorder>,
) -> Result<()> {
    let started = Instant::now();
    let mut log = Diagnostic::default();
    let poll = || {
        super::pad::check()?;
        if let Some(video) = video.as_deref_mut() {
            video.check(game)?;
        }
        if started.elapsed() >= timeout {
            return Err("Playback timeout".into());
        }
        let step = game.sample(battle)?;
        if let Some(step) = step {
            timeline.observe(step);
            on_tick(step.clock)?;
        }
        Ok(step)
    };
    let mut progress = progress::Capture::new(total);
    let report = |clock| progress.report(clock, started.elapsed());
    let result = fs::File::create_new(dir.join("observed.csv"))
        .map_err(Into::into)
        .and_then(|file| log.record(io::LineWriter::new(file), total, poll, report));
    let reason = match &result {
        Ok(()) => "both clocks reached the requested length".to_owned(),
        Err(error) => error.to_string(),
    };
    println!(
        "Diagnostic stopped: {reason}. {} samples, {} same-frame conflicts, last clocks {:?}.",
        log.samples,
        log.conflicts,
        log.last.map(|s| s.clock)
    );
    result
}

#[derive(Default)]
struct Log {
    steps: Vec<Step>,
    missing: usize,
    mismatch: usize,
}

impl Log {
    fn push(&mut self, step: Step) -> Result<()> {
        if let Some(prev) = self.steps.last() {
            if step.frame == prev.frame && step.round == prev.round {
                if step != *prev {
                    self.mismatch += 1;
                    return Err("Conflicting data for the same simulation frame".into());
                }
                return Ok(());
            }
            if step.round < prev.round || step.round > prev.round + 1 {
                return Err("Round index changed unexpectedly".into());
            }
            let delta = if step.round != prev.round && step.frame <= 1 {
                1
            } else {
                step.frame
                    .checked_sub(prev.frame)
                    .filter(|n| *n > 0)
                    .ok_or("Replay rewound")?
            };
            self.missing += delta as usize - 1;
            for side in 0..2 {
                if step.clock[side].checked_sub(prev.clock[side]) != Some(delta) {
                    self.mismatch += 1;
                }
            }
        } else if step.clock[0] != step.clock[1] {
            self.mismatch += 1;
        }
        if self.steps.len() >= LIMIT as usize {
            return Err("Replay sample limit reached".into());
        }
        self.steps.push(step);
        Ok(())
    }

    fn advancing(&self) -> bool {
        if let (Some(first), Some(last)) = (self.steps.first(), self.steps.last()) {
            return (0..2).all(|s| last.clock[s] > first.clock[s]);
        }
        false
    }

    fn stream(&self) -> Option<serde_json::Value> {
        if self.missing != 0 || self.mismatch != 0 || !self.advancing() {
            return None;
        }
        let mut seats: [Vec<u32>; 2] = [vec![], vec![]];
        for step in &self.steps {
            for (runs, player) in seats.iter_mut().zip(step.players) {
                if let Some(word) = runs.last_mut()
                    && *word as u16 == player.mask
                    && *word >> 16 < 65535
                {
                    *word += 1 << 16;
                } else {
                    runs.push((1 << 16) | u32::from(player.mask));
                }
            }
        }
        let row = json!({"type":"inputs","source":"observed","error":null,
                       "frames":[self.steps.len(),self.steps.len()],"seats":seats});
        roundcheck::decode_inputs(&serde_json::to_vec(&row).ok()?)?;
        Some(row)
    }

    fn save(&self, root: &Path, reference: Option<&queue::Slot>, end: &str) -> Result<()> {
        if !self.advancing() {
            return Err("No advancing two-seat replay observed".into());
        }
        let dest = root.join("observations").join(queue::id());
        fs::create_dir_all(&dest)?;
        let mut csv = Vec::new();
        writeln!(csv, "{CSV_HEADER}{TIMING_COLUMNS}{CANCEL_COLUMNS}")?;
        for step in &self.steps {
            step.write_csv(&mut csv)?;
        }
        fs::write(dest.join("observed.csv"), csv)?;
        let stream = self.stream();
        if let Some(row) = &stream {
            let mut bytes = Vec::new();
            for entry in [
                json!({"type":"header","schema":1,"scope":"observed segment"}),
                row.clone(),
                json!({"type":"footer","end":end,"rows":self.steps.len()}),
            ] {
                serde_json::to_writer(&mut bytes, &entry)?;
                writeln!(bytes)?;
            }
            fs::write(dest.join("observed.frames.jsonl"), bytes)?;
        }
        queue::publish(
            &dest.join("observation.json"),
            &json!({
                "version":1,"build":27491703,"requested":reference.map(queue::Slot::name),"requestedSha256":reference.map(|s|&s.hash),
                "slotConfirmed":false,"completeMatch":false,"end":end,"samples":self.steps.len(),
                "missingSteps":self.missing,"clockDisagreements":self.mismatch,"inputSegment":stream.is_some()
            }),
        )?;
        println!(
            "{} observed frames, {} missing steps, {} clock disagreements. Unassigned data: {}",
            self.steps.len(),
            self.missing,
            self.mismatch,
            dest.display()
        );
        Ok(())
    }
}

fn result_ready(log: &Log, idle: Duration) -> bool {
    log.steps.len() >= 120
        && log.advancing()
        && idle >= Duration::from_secs(8)
        && log
            .steps
            .iter()
            .rev()
            .take(60)
            .take_while(|s| Some(s.round) == log.steps.last().map(|last| last.round))
            .any(|s| s.players.iter().any(|p| p.action == 107))
}

#[derive(Default)]
struct Stability {
    since: Option<Instant>,
    last: Option<Instant>,
}

impl Stability {
    fn elapsed(&mut self, now: Instant, consistent: bool) -> Duration {
        if !consistent
            || self
                .last
                .is_none_or(|t| now.duration_since(t) > Duration::from_millis(250))
        {
            self.since = None;
        }
        self.last = Some(now);
        if consistent {
            now.duration_since(*self.since.get_or_insert(now))
        } else {
            Duration::ZERO
        }
    }
}

fn restarted(previous: [u32; 2], step: Step) -> bool {
    (0..2).all(|side| step.clock[side] < previous[side])
}

fn collect(
    game: &Game,
    log: &mut Log,
    timeout: Duration,
    previous: Option<[u32; 2]>,
    mode: Option<&str>,
) -> Result<()> {
    let started = Instant::now();
    let mut window = super::placement::PlaybackWindow::prepare(game, mode)?;
    let battle = loop {
        super::pad::check()?;
        if started.elapsed() >= timeout {
            return Err("No offline replay started".into());
        }
        if let Some(battle) = game.battle()? {
            break battle;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let mut idle = Stability::default();
    loop {
        super::pad::check()?;
        if started.elapsed() >= timeout {
            return Err("Playback timeout".into());
        }
        let sample = game.sample(battle)?;
        let elapsed = idle.elapsed(
            Instant::now(),
            sample.is_some() && sample.as_ref() == log.steps.last(),
        );
        if let Some(step) = sample {
            if log.steps.is_empty() && previous.is_some_and(|p| !restarted(p, step)) {
                return Err("Replay clocks did not restart".into());
            }
            let prev = log.steps.len();
            log.push(step)?;
            if prev == 1 && log.steps.len() == 2 {
                println!("Receiving simulation steps.")
            }
            if log.steps.len() != prev && (prev == 1 || prev.is_multiple_of(30) && prev > 0) {
                if let Some(window) = &mut window {
                    window.hide_if_background()?;
                }
                if prev.is_multiple_of(300) {
                    println!(
                        "Round {}, frame {}, {} samples, {} missing steps.",
                        step.round,
                        step.frame,
                        log.steps.len(),
                        log.missing
                    );
                }
            }
            if result_ready(log, elapsed) && game.sample(battle)? == Some(step) {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn wait_for_transition(game: &Game, timeout: Duration) -> Result<()> {
    let started = Instant::now();
    let mut stable = Stability::default();
    while started.elapsed() < timeout {
        super::pad::check()?;
        let between = matches!(game.mode()?, Some((_, 0x17)))
            && game.battle()?.is_none()
            && game.cursors()?.is_none();
        if stable.elapsed(Instant::now(), between) >= Duration::from_secs(2) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("No stable break between replays".into())
}

pub fn observe(
    q: &queue::Queue,
    index: usize,
    timeout: Duration,
    limit: usize,
    launch: bool,
    mode: Option<&str>,
) -> Result<()> {
    let reference = &q.slots[index];
    reference.unchanged()?;
    super::pad::listen()?;
    let game = Game::prepare(launch, timeout)?;
    println!(
        "Waiting for GGST offline playback. First reference {}, identity unconfirmed.",
        reference.name()
    );
    let mut seen = std::collections::HashSet::new();
    let mut previous = None;
    for count in 0..limit {
        if count > 0 {
            wait_for_transition(&game, timeout)?;
        }
        let mut log = Log::default();
        let result = collect(&game, &mut log, timeout, previous, mode);
        let source = (count == 0).then_some(reference);
        if let Err(error) = result {
            if log.advancing() {
                log.save(&q.root, source, &format!("interrupted: {error}"))?;
            }
            return Err(error);
        }
        log.save(&q.root, source, "win action and idle clock")?;
        reference.unchanged()?;
        if log.missing != 0 || log.mismatch != 0 {
            return Err("Frame or clock discontinuity. Preserved partial observations.".into());
        }
        let masks: Vec<_> = log
            .steps
            .iter()
            .flat_map(|s| s.players.iter().flat_map(|p| p.mask.to_le_bytes()))
            .collect();
        if !seen.insert(queue::digest(&masks)) {
            return Err("Repeated input sequence. Stopping before another replay.".into());
        }
        previous = log.steps.last().map(|s| s.clock);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn step(n: u32) -> Step {
        let p = Player {
            mask: 2,
            action: 9,
            bbs: [0; 32],
            x: 0,
            y: 0,
            facing: 1,
            tension: 0,
            burst: 0,
            hp: 420,
            action_time: 0,
            hitstop: 0,
            enable_flags: 0,
            attack_flags: 0,
            contact: false,
            routes: Some(0),
            blockstun: 0,
            hitstun: 0,
        };
        Step {
            round: 1,
            frame: n,
            clock: [n, n],
            players: [p, p],
        }
    }
    #[test]
    fn result_requires_a_stopped_clock_and_recent_win_in_this_round() {
        let mut log = Log::default();
        let wait = Duration::from_secs(8);
        for i in 0..120 {
            log.push(step(i)).unwrap()
        }
        assert!(!result_ready(&log, wait));
        let mut win = step(120);
        win.players[0].action = 107;
        log.push(win).unwrap();
        assert!(!result_ready(&log, Duration::from_secs(7)));
        assert!(result_ready(&log, wait));
        log.push(Step {
            round: 2,
            ..step(121)
        })
        .unwrap();
        assert!(!result_ready(&log, wait));
    }
    #[test]
    fn invalid_or_sparse_samples_restart_settling_time() {
        let mut idle = Stability::default();
        let at = Instant::now();
        for n in 0..=80 {
            let time = Duration::from_millis(100 * n);
            assert_eq!(idle.elapsed(at + time, true), time);
        }
        let next = at + Duration::from_millis(8100);
        assert!(idle.elapsed(next, false).is_zero());
        assert!(
            idle.elapsed(next + Duration::from_millis(50), true)
                .is_zero()
        );
        assert!(idle.elapsed(next + Duration::from_secs(9), true).is_zero());
    }

    #[test]
    fn conflicting_clocks_or_players_suppress_input_segments() {
        for mut conflict in [
            step(2),
            Step {
                clock: [2, 3],
                ..step(2)
            },
        ] {
            if conflict.clock == [2, 2] {
                conflict.players[1].mask = 4;
            }
            let mut log = Log::default();
            log.push(step(1)).unwrap();
            log.push(step(2)).unwrap();
            assert!(log.push(conflict).is_err());
            assert!(log.stream().is_none());
        }
    }

    #[test]
    fn diagnostic_keeps_changes_until_both_clocks_finish() {
        let mut changed = step(1);
        changed.players[1].x = -5;
        let mut ahead = changed;
        ahead.clock = [2, 1];
        let mut steps = [step(1), step(1), changed, ahead, step(2)].into_iter();
        let mut log = Diagnostic::default();
        let mut csv = Vec::new();
        let poll = || Ok(Some(steps.next().ok_or("overrun")?));
        let mut clocks = Vec::new();
        log.record(&mut csv, [2, 2], poll, |c| clocks.push(c))
            .unwrap();
        assert_eq!(clocks, [[1, 1], [1, 1], [1, 1], [2, 1], [2, 2]]);
        assert_eq!((log.samples, log.conflicts), (4, 2));
        let csv = String::from_utf8(csv).unwrap();
        assert_eq!(csv.lines().count(), 5);
        assert_eq!(
            csv.lines().nth(3),
            Some("1,1,2,1,2,9,0,0,1,2,9,-5,0,1,0,0,0,0,420,420,,,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0")
        );
    }

    #[test]
    fn only_state_commands_can_contribute_csv_labels() {
        let mut bytes = [0; 36];
        assert!(state_name(&bytes).is_none());
        bytes[4..12].copy_from_slice(b"Diaekura");
        bytes[13] = 255;
        let mut sample = step(1);
        sample.players[1].bbs = state_name(&bytes).unwrap();
        sample.players[0].hitstop = 7;
        sample.players[1].enable_flags = player::NORMAL_ATTACK;
        sample.players[0].attack_flags = 5;
        sample.players[0].contact = true;
        sample.players[0].routes = Some(1);
        sample.players[1].routes = None;
        let mut csv = Vec::new();
        sample.write_csv(&mut csv).unwrap();
        assert!(csv.ends_with(b",,Diaekura,0,7,0,0,0,0,0,4096,0,0,5,1,0,0,1,\n"));
        bytes[0] = 1;
        assert!(state_name(&bytes).is_none());
        bytes[0] = 0;
        for invalid in [b',', b'\n', b'=', 255] {
            bytes[8] = invalid;
            assert!(state_name(&bytes).is_none());
        }
    }

    #[test]
    fn diagnostic_retains_rows_on_reset_or_poll_error() {
        let mut reset = step(3);
        reset.clock[1] = 1;
        for next in [Some(reset), Some(step(1)), None] {
            let mut steps = [Some(step(2)), next].into_iter();
            let mut log = Diagnostic::default();
            let mut csv = Vec::new();
            let poll = || Ok(Some(steps.next().flatten().ok_or("lost")?));
            let mut clocks = Vec::new();
            let error = log
                .record(&mut csv, [3, 3], poll, |c| clocks.push(c))
                .unwrap_err();
            assert_eq!(clocks, [[2, 2]]);
            assert_eq!(error.to_string().contains("reset"), next.is_some());
            assert_eq!(String::from_utf8(csv).unwrap().lines().count(), 2);
            assert_eq!(log.last, Some(step(2)));
        }
    }

    #[test]
    fn each_seat_finishes_at_its_own_length() {
        let mut log = Diagnostic::default();
        let mut last = step(3);
        last.clock = [3, 2];
        let mut steps = [step(2), last].into_iter();
        let poll = || Ok(Some(steps.next().ok_or("overrun")?));
        log.record(Vec::new(), [3, 2], poll, |_| {}).unwrap();
        assert_eq!(log.last, Some(last));
    }

    #[test]
    fn persistent_clock_offset_suppresses_runs() {
        let mut log = Log::default();
        for n in 1..=3 {
            let mut sample = step(n);
            sample.clock[1] += 1;
            log.push(sample).unwrap();
        }
        assert!(log.advancing());
        assert!(log.stream().is_none());
    }

    #[test]
    fn next_replay_requires_two_reset_clocks() {
        assert!(!restarted([120, 120], step(121)));
        assert!(!restarted([120, 2], step(2)));
        assert!(restarted([120, 120], step(1)));
    }

    #[test]
    fn held_inputs_and_round_reset() {
        let mut log = Log::default();
        for n in [1, 1, 2, 3] {
            log.push(step(n)).unwrap()
        }
        let mut next = step(4);
        next.round = 2;
        next.frame = 0;
        next.players[1].mask = 42;
        log.push(next).unwrap();
        let row = log.stream().unwrap();
        assert_eq!(row["frames"], json!([4, 4]));
        assert_eq!(row["seats"], json!([[262146], [196610, 65578]]));
    }
    #[test]
    fn missing_frames_or_stale_peer_suppress_runs() {
        for next in [
            step(3),
            Step {
                clock: [2, 1],
                ..step(2)
            },
            Step {
                clock: [2, 3],
                ..step(2)
            },
        ] {
            let mut log = Log::default();
            log.push(step(1)).unwrap();
            log.push(next).unwrap();
            assert!(log.stream().is_none());
        }
        let mut log = Log::default();
        log.push(step(3)).unwrap();
        assert!(log.push(step(1)).is_err());
    }
}
