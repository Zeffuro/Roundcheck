use super::{
    Result, frames,
    queue::{self, Queue, Slot},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

struct Request {
    root: PathBuf,
    id: String,
    lease: fs::File,
}
impl Request {
    fn file(&self, ext: &str) -> PathBuf {
        self.root.join(format!("{}.{ext}", self.id))
    }
    fn clear(&self) -> Result<()> {
        fs::remove_file(self.root.join("active.json"))?;
        for ext in ["csv", "done", "claim"] {
            let path = self.file(ext);
            if path.try_exists()? {
                fs::remove_file(path)?
            }
        }
        Ok(())
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(self.root.join("active.json"))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("Could not retire request {}: {e}", self.id)
        }
        if let Err(e) = self
            .lease
            .unlock()
            .and_then(|_| fs::remove_file(self.file("lease")))
        {
            eprintln!("Could not retire lease {}: {e}", self.id)
        }
    }
}

struct Session {
    timeout: Duration,
    #[cfg(windows)]
    launch: Option<super::windows::Launch>,
}

impl Session {
    fn new(timeout: Duration, launch: bool) -> Result<Self> {
        #[cfg(not(windows))]
        if launch {
            return Err("--launch requires Windows".into());
        }
        Ok(Self {
            timeout,
            #[cfg(windows)]
            launch: launch.then(super::windows::Launch::start).transpose()?,
        })
    }

    fn capture(&mut self, root: &Path, slot: &Slot, speed: u32) -> Result<Attempt> {
        slot.unchanged()?;
        let id = queue::id();
        let req = json!({"version":1,"id":id,"slot":slot.number,"speed":speed,"sha256":slot.hash});
        let lease = fs::File::create_new(root.join(format!("{id}.lease")))?;
        lease.try_lock()?;
        let job = Request {
            root: root.to_owned(),
            id,
            lease,
        };
        queue::publish(&root.join("active.json"), &req)?;
        println!("{}  waiting for offline playback at {speed}x", slot.name());
        let start = Instant::now();
        let done = job.file("done");
        #[cfg(windows)]
        let mut next_window_check = Duration::ZERO;
        while !done.try_exists()? {
            if start.elapsed() >= self.timeout {
                return Err(if job.file("claim").try_exists()? {
                    "Timed out during playback. Stop the offline session before retrying."
                } else {
                    "No offline playback host claimed the request. Stock GGST does not supply frame callbacks."
                }.into());
            }
            #[cfg(windows)]
            if let Some(launch) = self.launch.as_mut()
                && start.elapsed() >= next_window_check
            {
                launch.background();
                next_window_check = start.elapsed() + Duration::from_secs(1);
            }
            thread::sleep(Duration::from_millis(50));
        }
        let report: Value = serde_json::from_slice(&queue::read(&done, 4096)?)?;
        slot.unchanged()?;
        if report["id"] != job.id || !job.file("claim").try_exists()? {
            return Err("Unexpected playback response".into());
        }
        if report["ok"] == false {
            return Ok(Attempt::Rejected(format!(
                "Playback aborted or frames rejected ({})",
                job.id
            )));
        }
        if report["ok"] != true || report["slot"] != slot.number || report["speed"] != speed {
            return Err("Playback slot or speed mismatch".into());
        }
        let csv = queue::read(&job.file("csv"), queue::CSV_LIMIT)?;
        match frames::inspect(&csv) {
            Ok(stats) if stats.match_end && report["rows"] == stats.rows => {
                Ok(Attempt::Complete(job, csv))
            }
            Ok(_) => Ok(Attempt::Rejected(
                "Missing win marker or frame count mismatch".into(),
            )),
            Err(e) => Ok(Attempt::Rejected(e)),
        }
    }
}

enum Attempt {
    Complete(Request, Vec<u8>),
    Rejected(String),
}

fn normal(session: &mut Session, q: &Queue, index: usize) -> Result<(Request, Vec<u8>)> {
    match session.capture(&q.root, &q.slots[index], 1)? {
        Attempt::Complete(job, bytes) => Ok((job, bytes)),
        Attempt::Rejected(reason) => Err(format!("1x capture failed. {reason}").into()),
    }
}

fn calibrate(
    session: &mut Session,
    q: &mut Queue,
    index: usize,
    requested: Option<u32>,
) -> Result<u32> {
    let (job, baseline) = normal(session, q, index)?;
    q.finish(index, &baseline, 1, "offline")?;
    job.clear()?;
    drop(job);
    if requested == Some(1) {
        return Ok(1);
    }
    let slot = &q.slots[index];
    let mut shortest = frames::inspect(&baseline)?.seconds;
    let mut selected = 1;
    let mut trials = vec![json!({"speed":1,"seconds":shortest})];
    for speed in [2, 4, 8] {
        if requested.is_some_and(|s| s != speed) {
            continue;
        }
        let result = match session.capture(&q.root, slot, speed)? {
            Attempt::Complete(fast, csv) => match frames::equivalent(&baseline, &csv) {
                Ok(()) => {
                    let seconds = frames::inspect(&csv)?.seconds;
                    fast.clear()?;
                    Ok(seconds)
                }
                Err(e) => Err(e),
            },
            Attempt::Rejected(e) => Err(e),
        };
        match result {
            Ok(seconds) => {
                println!("{speed}x matched every gameplay field in {seconds:.3}s.");
                trials.push(json!({"speed":speed,"seconds":seconds}));
                if seconds > 0.0 && seconds < shortest {
                    selected = speed;
                    shortest = seconds
                }
            }
            Err(reason) => {
                eprintln!("Calibration failed at {speed}x: {reason}.");
                trials.push(json!({"speed":speed,"error":reason}));
            }
        }
    }
    queue::publish(
        &q.root.join("calibration.json"),
        &json!({
            "version":1,"sha256":slot.hash,"trials":trials,"selected":selected
        }),
    )?;
    println!("Selected {selected}x for the rest of this batch.");
    Ok(selected)
}

pub fn run(
    q: &mut Queue,
    indices: Vec<usize>,
    limit: usize,
    requested: Option<u32>,
    timeout: Duration,
    launch: bool,
) -> Result<()> {
    let mut pending = indices.into_iter();
    let Some(first) = pending.find(|&i| !q.slots[i].ready) else {
        println!("No pending slots selected.");
        return Ok(());
    };
    let mut session = Session::new(timeout, launch)?;
    let mut speed = calibrate(&mut session, q, first, requested)?;
    let mut completed = 1;
    for index in pending {
        if completed >= limit {
            break;
        }
        if q.slots[index].ready {
            continue;
        }
        let (job, bytes) = match session.capture(&q.root, &q.slots[index], speed)? {
            Attempt::Complete(job, csv) => (job, csv),
            Attempt::Rejected(reason) if speed > 1 => {
                eprintln!("Fast capture rejected: {reason}. Retrying at 1x.");
                speed = 1;
                normal(&mut session, q, index)?
            }
            Attempt::Rejected(reason) => return Err(reason.into()),
        };
        q.finish(index, &bytes, speed, "offline")?;
        job.clear()?;
        completed += 1;
    }
    println!("{completed} new captures.");
    Ok(())
}
