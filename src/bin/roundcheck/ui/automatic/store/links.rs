use super::*;
use crate::ui::{
    App, Outcome,
    automatic::{Automatic, Change},
    files,
};
use std::io::{Read, Seek, SeekFrom};
use windows_sys::Win32::Foundation::HWND;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) struct ClipRef(usize, usize);

pub(super) fn duration(mut file: &File) -> Option<u32> {
    let mut end = file.metadata().ok()?.len();
    let mut cursor = 0;
    for _ in 0..64 {
        if cursor + 8 > end {
            return None;
        }
        file.seek(SeekFrom::Start(cursor)).ok()?;
        let mut header = [0; 8];
        file.read_exact(&mut header).ok()?;
        let mut len = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let offset = if len == 1 {
            let mut big = [0; 8];
            file.read_exact(&mut big).ok()?;
            len = u64::from_be_bytes(big);
            16
        } else {
            8
        };
        if len < offset || len > end - cursor {
            return None;
        }
        match &header[4..] {
            b"moov" => {
                end = cursor + len;
                cursor += offset;
            }
            b"mvhd" => {
                let mut data = [0; 32];
                file.read_exact(&mut data).ok()?;
                let long = match data[0] {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                let i = if long { 20 } else { 12 };
                let rate = u64::from(u32::from_be_bytes(data[i..i + 4].try_into().ok()?));
                let ticks = if long {
                    u64::from_be_bytes(data[24..32].try_into().ok()?)
                } else {
                    u64::from(u32::from_be_bytes(data[16..20].try_into().ok()?))
                };
                let seconds = ticks.checked_add(rate / 2)?.checked_div(rate)?;
                return (1..=7200).contains(&seconds).then_some(seconds as u32);
            }
            _ => cursor += len,
        }
    }
    None
}

impl Item {
    pub(in crate::ui::automatic) fn time(&self) -> u64 {
        let [hi, lo] = self.identity.created;
        ((u64::from(hi) << 32) | u64::from(lo)).saturating_sub(116_444_736_000_000_000) / 10_000
    }

    fn caption(&self, slot: &Slot) -> String {
        let delta = self.time().abs_diff(slot.date);
        let duration = self
            .seconds
            .map(|n| format!("{}:{:02}", n / 60, n % 60))
            .unwrap_or_default();
        let size = self.identity.size.div_ceil(1_000_000);
        let hint = if delta <= 60000
            && self
                .seconds
                .is_some_and(|s| s.abs_diff(slot.frames.div_ceil(60)) <= 10)
        {
            "    Similar time and length"
        } else {
            ""
        };
        format!(
            "{}    {duration}    {size} MB    #{}{hint}",
            files::date(self.time()),
            &self.key[..6]
        )
    }
}

impl Store {
    fn checked_clip(&self, i: usize) -> io::Result<PathBuf> {
        let item = self.items.get(i).ok_or_else(invalid)?;
        if item.kind != Kind::Live {
            return Err(invalid());
        }
        let p = item.path(&self.root)?;
        crate::library::check_folder(p.parent().unwrap()).map_err(|_| invalid())?;
        let f = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&p)?;
        if identify(&f)? != item.identity {
            return Err(invalid());
        }
        Ok(p)
    }

    pub(in crate::ui::automatic) fn link(
        &mut self,
        i: usize,
        id: Option<&str>,
        manual: bool,
        health: bool,
    ) -> io::Result<()> {
        if let Some(id) = id {
            if !hex(id, 64) || self.live(id).is_some() {
                return Err(invalid());
            }
            self.checked_clip(i)?;
        }
        let keep = id.is_some_and(|s| self.protected(s) == Some(true));
        let item = self
            .items
            .get_mut(i)
            .filter(|it| it.kind == Kind::Live)
            .ok_or_else(invalid)?;
        if item.replay.is_some() == id.is_some() || !manual && item.confirmed {
            return Err(invalid());
        }
        let backup = (
            item.replay.take(),
            item.confirmed,
            item.by_health,
            item.keep,
        );
        item.replay = id.map(str::to_owned);
        item.confirmed = manual;
        item.by_health = health;
        item.keep |= keep;
        if let Err(e) = write_json(&self.index, &self.items) {
            let item = &mut self.items[i];
            (item.replay, item.confirmed, item.by_health, item.keep) = backup;
            return Err(e);
        }
        Ok(())
    }
}

impl Automatic {
    fn linked(&self, id: &str) -> Option<ClipRef> {
        self.stores.iter().enumerate().find_map(|(s, store)| {
            store
                .items
                .iter()
                .rposition(|i| i.kind == Kind::Live && i.replay.as_deref() == Some(id))
                .map(|i| ClipRef(s, i))
        })
    }
    pub(in crate::ui) fn has_clip(&self, id: &str) -> bool {
        self.linked(id).is_some()
    }

    pub(in crate::ui) fn label(&self, id: &str) -> Option<&'static str> {
        let ClipRef(s, i) = self.linked(id)?;
        let item = &self.stores[s].items[i];
        Some(if item.confirmed {
            "Play live clip (linked manually)"
        } else if item.by_health {
            "Play live clip (estimated by health)"
        } else {
            "Play live clip (estimated by time)"
        })
    }
    pub(in crate::ui) fn has_unlinked(&self) -> bool {
        self.stores.iter().any(|s| {
            s.items
                .iter()
                .any(|i| i.kind == Kind::Live && i.replay.is_none())
        })
    }
    pub(in crate::ui) fn candidates(&self, slot: &Slot) -> Vec<(ClipRef, String)> {
        let mut list = vec![];
        for (s, store) in self.stores.iter().enumerate() {
            for (i, item) in store.items.iter().enumerate() {
                if item.kind == Kind::Live && item.replay.is_none() {
                    let diff = item
                        .seconds
                        .map_or(u32::MAX, |n| n.abs_diff(slot.frames.div_ceil(60)));
                    let delta = item.time().abs_diff(slot.date);
                    list.push((
                        (delta > 60_000, diff, delta),
                        ClipRef(s, i),
                        item.caption(slot),
                    ));
                }
            }
        }
        list.sort_by_key(|r| r.0);
        list.into_iter()
            .map(|(_, key, label)| (key, label))
            .collect()
    }
}

impl App {
    pub(in crate::ui::automatic) fn live_link(
        &mut self,
        hwnd: HWND,
        action: Change,
    ) -> Outcome<()> {
        let slot = self.slots.get(self.selected).ok_or("Select a replay.")?;
        let current = self.auto.linked(&slot.id);
        let ClipRef(s, i) = match action {
            Change::Link(key) | Change::Preview(key) => key,
            _ => current.ok_or("No linked clip.")?,
        };
        let open = matches!(action, Change::Open | Change::Preview(_));
        if !open {
            self.auto.acquire()?;
        }
        let store = self
            .auto
            .stores
            .get_mut(s)
            .ok_or("Recording folder changed.")?;
        if open {
            let path = store
                .checked_clip(i)
                .map_err(|_| "Clip changed or is unavailable.")?;
            return Self::open_media(hwnd, &path, true);
        }
        let link = action != Change::Unlink;
        if link && current.is_some() {
            return Err("Unlink the current clip first.".into());
        }
        store
            .link(i, link.then_some(slot.id.as_str()), true, false)
            .map_err(|e| format!("Cannot change live link. {e}"))?;
        self.status = if link {
            "Linked by hand. Use Export & files to play the clip."
        } else {
            "Clip unlinked. It will stay available for manual linking."
        }
        .into();
        self.auto.status = self.status.clone();
        self.refilter();
        Ok(())
    }
}
