use super::Result;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stamp(pub u32, pub u32);

impl Stamp {
    pub fn from_save(modified: SystemTime) -> Result<Self> {
        let t = u64::try_from(modified.duration_since(UNIX_EPOCH)?.as_nanos() / 100)?
            .checked_add(116444736000000000)
            .ok_or("Date out of range")?;
        let raw = FILETIME {
            dwLowDateTime: t as u32,
            dwHighDateTime: (t >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        unsafe {
            if FileTimeToSystemTime(&raw, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
            {
                return Err("Cannot determine local match time".into());
            }
        }
        let pack = |a, b, c| u32::from(a) * 10000 + u32::from(b) * 100 + u32::from(c);
        Ok(Self(
            pack(local.wYear, local.wMonth, local.wDay),
            pack(local.wHour, local.wMinute, local.wSecond),
        ))
    }
}

pub(super) fn date(text: &str) -> Option<u32> {
    if text.len() != 10
        || !text.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 2 | 5) {
                b == b'/'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let month = text[..2].parse::<u32>().ok()?;
    let day = text[3..5].parse::<u32>().ok()?;
    let year = text[6..].parse::<u32>().ok()?;
    let days = match month {
        2 if year.is_multiple_of(4) && year != 2100 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    ((2000..=2100).contains(&year) && (1..=days).contains(&day))
        .then_some(year * 10000 + month * 100 + day)
}

#[derive(Default)]
pub(super) struct Search {
    previous: Option<Stamp>,
    steps: u8,
}

impl Search {
    pub fn step(&mut self, actual: Stamp, expected: Stamp) -> Result<u8> {
        let direction = expected.cmp(&actual);
        if self.steps >= 100
            || self.previous.is_some_and(|last| {
                last.cmp(&actual) != direction.reverse()
                    || last.cmp(&expected) != direction.reverse()
            })
        {
            return Err("Saved list did not advance toward this match. Check the sort order and save time, or use --manual.".into());
        }
        self.previous = Some(actual);
        self.steps += 1;
        Ok(if expected > actual { b'W' } else { b'S' })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_match_dates() {
        assert_eq!(date("12/30/2026"), Some(20261230));
        for text in [
            "31/12/2026",
            "12-30-2026",
            "02/29/2025",
            "1/1/202600",
            "12/3O/2026",
        ] {
            assert_eq!(date(text), None)
        }
    }
    #[test]
    fn search_stops_on_stalls_wrap_and_overshoot() {
        let t = |time| Stamp(20261230, time);
        for bad in [13, 12, 9] {
            let mut s = Search::default();
            assert_eq!(s.step(t(13), t(10)).unwrap(), b'S');
            assert_eq!(s.step(t(12), t(10)).unwrap(), b'S');
            assert!(s.step(t(bad), t(10)).is_err());
        }
        let mut s = Search::default();
        assert_eq!(s.step(t(4), t(10)).unwrap(), b'W');
        assert_eq!(s.step(t(6), t(10)).unwrap(), b'W');
        assert!(s.step(t(11), t(10)).is_err());
    }
}
