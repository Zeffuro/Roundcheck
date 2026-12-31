use serde_json::{Value, json};
use std::{
    ffi::{CStr, c_char},
    fs::{self, File, TryLockError},
    io::{self, BufWriter, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const HEADER: &str = concat!(
    "qpc,qpc_freq,round,game_frame,",
    "p1_rec,p1_hp,p1_face,p1_x,p1_y,p1_tension,p1_burst,p1_risc,p1_act,",
    "p2_rec,p2_hp,p2_face,p2_x,p2_y,p2_tension,p2_burst,p2_risc,p2_act\n"
);
const MAX_SAFE: u64 = (1 << 53) - 1;
const MAX_ROWS: u32 = 100_000;
static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);

#[repr(C)]
pub struct RcJob {
    slot: u32,
    speed: u32,
    sha256: [u8; 65],
}

#[repr(C)]
pub struct RcSeat {
    rec: u32,
    hp: u32,
    face: i32,
    x: i32,
    y: i32,
    tension: i32,
    burst: i32,
    risc: i32,
    act: [u8; 192],
}

#[repr(C)]
pub struct RcFrame {
    qpc: u64,
    qpc_freq: u64,
    round: u32,
    game_frame: u32,
    p1: RcSeat,
    p2: RcSeat,
}

fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}

#[derive(PartialEq)]
struct Request {
    id: String,
    slot: u32,
    speed: u32,
    sha256: String,
}

impl Request {
    fn read(root: &Path) -> io::Result<Option<Self>> {
        let path = root.join("active.json");
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(meta) if !meta.is_file() => return Err(invalid()),
            Ok(_) => {}
        }
        let mut bytes = vec![];
        File::open(path)?.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(invalid());
        }
        let value: Value = serde_json::from_slice(&bytes)?;
        let hex = |key: &str, len| {
            value[key]
                .as_str()
                .filter(|s| {
                    s.len() == len
                        && s.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
                .map(str::to_owned)
                .ok_or_else(invalid)
        };
        let slot = value["slot"].as_u64().ok_or_else(invalid)?;
        let speed = value["speed"].as_u64().ok_or_else(invalid)?;
        if value["version"] != 1 || slot > 999 || !matches!(speed, 1 | 2 | 4 | 8) {
            return Err(invalid());
        }
        let id = hex("id", 32)?;
        let lease = root.join(format!("{id}.lease"));
        if !lease.symlink_metadata()?.is_file()
            || !matches!(
                File::open(lease)?.try_lock_shared(),
                Err(TryLockError::WouldBlock)
            )
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            id,
            slot: slot as u32,
            speed: speed as u32,
            sha256: hex("sha256", 64)?,
        }))
    }

    fn job(&self) -> RcJob {
        let mut sha256 = [0; 65];
        sha256[..64].copy_from_slice(self.sha256.as_bytes());
        RcJob {
            slot: self.slot,
            speed: self.speed,
            sha256,
        }
    }

    fn publish(&self, root: &Path, slot: u32, speed: u32, rows: u32, ok: bool) -> io::Result<()> {
        let done = root.join(format!("{}.done", self.id));
        let tmp = done.with_extension("done.tmp");
        let mut file = File::create_new(&tmp)?;
        let result = json!({"id":self.id, "slot":slot, "speed":speed, "rows":rows, "ok":ok});
        serde_json::to_writer(&mut file, &result)?;
        file.sync_all()?;
        drop(file);
        // A hard link publishes a complete file without replacing an earlier result.
        fs::hard_link(&tmp, done)?;
        fs::remove_file(tmp)
    }
}

impl RcSeat {
    fn action(&self) -> io::Result<&str> {
        if self.rec > 65535 || self.hp > 420 {
            return Err(invalid());
        }
        let bytes = CStr::from_bytes_until_nul(&self.act).map_err(|_| invalid())?;
        let act = bytes.to_str().map_err(|_| invalid())?;
        if act.is_empty()
            || act.trim() != act
            || act.contains([',', '"'])
            || act.contains(char::is_control)
        {
            return Err(invalid());
        }
        let digits = act.strip_prefix('-').unwrap_or(act);
        if !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && digits.parse::<u64>().map_or(true, |v| v > MAX_SAFE)
        {
            return Err(invalid());
        }
        Ok(act)
    }

    fn write(&self, file: &mut BufWriter<File>, act: &str) -> io::Result<()> {
        write!(
            file,
            ",{},{},{},{},{},{},{},{},{act}",
            self.rec, self.hp, self.face, self.x, self.y, self.tension, self.burst, self.risc
        )
    }
}

struct Capture {
    root: PathBuf,
    request: Request,
    csv: BufWriter<File>,
    rows: u32,
    tick: u64,
    hz: u64,
    round: u32,
    frame: u32,
    failed: bool,
}

impl Capture {
    fn claim(root: &Path) -> io::Result<Option<Self>> {
        let root = root.canonicalize()?;
        let Some(request) = Request::read(&root)? else {
            return Ok(None);
        };
        let base = root.join(&request.id);
        let claim = base.with_extension("claim");
        match File::create_new(&claim) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(None),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        if base.with_extension("done").try_exists()?
            || Request::read(&root)?.as_ref() != Some(&request)
        {
            fs::remove_file(claim)?;
            return Ok(None);
        }
        let open = || {
            let mut csv = BufWriter::new(File::create_new(base.with_extension("csv"))?);
            csv.write_all(HEADER.as_bytes())?;
            Ok(csv)
        };
        let csv = match open() {
            Ok(file) => file,
            Err(err) => {
                request.publish(&root, request.slot, request.speed, 0, false)?;
                return Err(err);
            }
        };
        Ok(Some(Self {
            root,
            request,
            csv,
            rows: 0,
            tick: 0,
            hz: 0,
            round: 0,
            frame: 0,
            failed: false,
        }))
    }

    fn record(&mut self, f: &RcFrame) -> io::Result<()> {
        if self.failed
            || self.rows >= MAX_ROWS
            || f.qpc > MAX_SAFE
            || !(1..=MAX_SAFE).contains(&f.qpc_freq)
        {
            return Err(invalid());
        }
        if self.rows.is_multiple_of(60)
            && Request::read(&self.root)?.as_ref() != Some(&self.request)
        {
            return Err(invalid());
        }
        if self.rows == 0 {
            if f.game_frame > 1 {
                return Err(invalid());
            }
        } else if f.qpc <= self.tick
            || f.qpc_freq != self.hz
            || !matches!(f.round.checked_sub(self.round), Some(0 | 1))
            || self.frame.checked_add(1) != Some(f.game_frame)
        {
            return Err(invalid());
        }
        let a = f.p1.action()?;
        let b = f.p2.action()?;
        write!(
            self.csv,
            "{},{},{},{}",
            f.qpc, f.qpc_freq, f.round, f.game_frame
        )?;
        f.p1.write(&mut self.csv, a)?;
        f.p2.write(&mut self.csv, b)?;
        writeln!(self.csv)?;
        self.tick = f.qpc;
        self.hz = f.qpc_freq;
        self.round = f.round;
        self.frame = f.game_frame;
        self.rows += 1;
        Ok(())
    }

    fn close(mut self, end: Option<(u32, u32, u32)>) -> io::Result<()> {
        let flushed = self.csv.flush().and_then(|_| self.csv.get_ref().sync_all());
        drop(self.csv);
        let req = &self.request;
        let (slot, speed, rows) = end.unwrap_or((req.slot, req.speed, self.rows));
        let ok = end.is_some()
            && !self.failed
            && flushed.is_ok()
            && rows != 0
            && (slot, speed, rows) == (req.slot, req.speed, self.rows)
            && Request::read(&self.root).ok().flatten().as_ref() == Some(req);
        req.publish(&self.root, slot, speed, rows, ok)?;
        flushed?;
        if end.is_some() && !ok {
            return Err(invalid());
        }
        Ok(())
    }
}

/// # Safety
/// Provide a readable NUL-terminated path and a writable, aligned job.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_poll(root_utf8: *const c_char, out: *mut RcJob) -> i32 {
    if root_utf8.is_null() || out.is_null() || !out.is_aligned() {
        return -1;
    }
    let Ok(root) = unsafe { CStr::from_ptr(root_utf8) }.to_str() else {
        return -1;
    };
    let Ok(mut active) = CAPTURE.lock() else {
        return -1;
    };
    if active.is_some() || root.is_empty() {
        return -1;
    }
    match Capture::claim(Path::new(root)) {
        Ok(None) => 0,
        Err(_) => -1,
        Ok(Some(capture)) => {
            unsafe { out.write(capture.request.job()) };
            *active = Some(capture);
            1
        }
    }
}

/// # Safety
/// A non-null frame must be fully initialized, aligned and readable for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_frame(frame: *const RcFrame) -> i32 {
    let Ok(mut active) = CAPTURE.lock() else {
        return -1;
    };
    let Some(capture) = active.as_mut() else {
        return -1;
    };
    if frame.is_null() || !frame.is_aligned() || capture.record(unsafe { &*frame }).is_err() {
        capture.failed = true;
        return -1;
    }
    0
}

fn close(end: Option<(u32, u32, u32)>) -> i32 {
    let Ok(mut active) = CAPTURE.lock() else {
        return -1;
    };
    match active.take() {
        Some(capture) => capture.close(end).map_or(-1, |_| 0),
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rc_finish(actual_slot: u32, actual_speed: u32, expected_rows: u32) -> i32 {
    close(Some((actual_slot, actual_speed, expected_rows)))
}

#[unsafe(no_mangle)]
pub extern "C" fn rc_abort() -> i32 {
    close(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::CString,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn seat() -> RcSeat {
        let mut act = [0; 192];
        act[..5].copy_from_slice(b"Stand");
        RcSeat {
            rec: 65535,
            hp: 420,
            face: 1,
            x: -40,
            y: 30,
            tension: 2,
            burst: 8,
            risc: -4,
            act,
        }
    }

    fn frame() -> RcFrame {
        RcFrame {
            qpc: 500,
            qpc_freq: 60,
            round: 1,
            game_frame: 0,
            p1: seat(),
            p2: seat(),
        }
    }

    #[test]
    fn rejects_invalid_seat_fields_and_unrepresentable_actions() {
        for bytes in [
            &b""[..],
            b"Hit,Stand",
            b"Hit\rStand",
            b"\xff",
            b"-9007199254740992",
        ] {
            let mut s = seat();
            s.act.fill(0);
            s.act[..bytes.len()].copy_from_slice(bytes);
            assert!(s.action().is_err());
        }
        let mut s = seat();
        s.act.fill(b'A');
        assert!(s.action().is_err());
        s = seat();
        s.hp = 421;
        assert!(s.action().is_err());
        s = seat();
        s.rec = 65536;
        assert!(s.action().is_err());
    }

    #[test]
    fn callback_lifecycle_and_failures() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let name = format!("roundcheck-{}-{}", std::process::id(), now.as_nanos());
        let root = std::env::temp_dir().join(name);
        fs::create_dir(&root).unwrap();
        let path = CString::new(root.to_str().unwrap()).unwrap();
        let active = root.join("active.json");
        let poll = || {
            let mut out = RcJob {
                slot: 0,
                speed: 0,
                sha256: [0; 65],
            };
            let result = unsafe { rc_poll(path.as_ptr(), &mut out) };
            if result == 1 {
                assert_eq!((out.slot, out.speed), (999, 4));
                assert_eq!(&out.sha256[..64], &[b'a'; 64]);
                assert_eq!(out.sha256[64], 0);
            }
            result
        };
        let record = |f: &RcFrame| unsafe { rc_frame(f) };
        assert_eq!(poll(), 0);
        assert!(record(&frame()) < 0);
        for case in 0..=10 {
            let id = format!("{case:032x}");
            let base = root.join(&id);
            let csv = base.with_extension("csv");
            let done = base.with_extension("done");
            let lease = File::create_new(base.with_extension("lease")).unwrap();
            let req = json!({
                "version":1,"id":id,"slot":999,"speed":4,"sha256":"a".repeat(64)
            });
            fs::write(&active, req.to_string()).unwrap();
            assert!(poll() < 0);
            assert!(!base.with_extension("claim").exists());
            lease.try_lock().unwrap();
            if case == 10 {
                fs::write(&csv, b"preserve").unwrap();
                assert!(poll() < 0);
                assert_eq!(fs::read(&csv).unwrap(), b"preserve");
            } else {
                assert_eq!(poll(), 1);
                assert!(poll() < 0);
                let mut f = frame();
                assert_eq!(record(&f), 0);
                assert!(!done.exists());
                match case {
                    0 => {
                        f.game_frame += 1;
                        f.qpc += 1;
                        f.round += 1;
                        assert_eq!(record(&f), 0);
                        assert_eq!(rc_finish(999, 4, 2), 0);
                        let text = fs::read_to_string(&csv).unwrap();
                        assert!(text.starts_with(HEADER));
                        assert!(text.contains("501,60,2,1,65535,420,1,-40,30,2,8,-4,Stand,"));
                    }
                    1 => assert_eq!(rc_abort(), 0),
                    2 => assert!(rc_finish(998, 4, 1) < 0),
                    3 => assert!(rc_finish(999, 2, 1) < 0),
                    4 => assert!(rc_finish(999, 4, 2) < 0),
                    5 => {
                        lease.unlock().unwrap();
                        assert!(rc_finish(999, 4, 1) < 0);
                    }
                    6 => {
                        fs::remove_file(&active).unwrap();
                        assert!(rc_finish(999, 4, 1) < 0);
                    }
                    7 => {
                        fs::write(&done, b"preserve").unwrap();
                        assert!(rc_finish(999, 4, 1) < 0);
                        assert_eq!(fs::read(&done).unwrap(), b"preserve");
                        continue;
                    }
                    8 | 9 => {
                        f.game_frame = if case == 8 { 2 } else { 1 };
                        f.qpc += u64::from(case == 8);
                        assert!(record(&f) < 0);
                        assert!(rc_finish(999, 4, 1) < 0);
                    }
                    _ => unreachable!(),
                }
            }
            assert!(rc_abort() < 0);
            let result: Value = serde_json::from_slice(&fs::read(&done).unwrap()).unwrap();
            assert_eq!(result["id"], id);
            assert_eq!(result["ok"], case == 0);
            if case != 5 {
                assert_eq!(poll(), 0);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
