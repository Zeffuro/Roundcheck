use super::{Policy, Slot, storage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::*;
pub(super) mod identify;
pub(super) mod links;

fn invalid() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn prepare(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    if !storage::local_directory(root) {
        return Err(invalid());
    }
    super::super::library::check_folder(root).map_err(|_| invalid())?;
    let marker = root.join(".roundcheck-v1");
    if !marker.try_exists()? && fs::read_dir(root)?.next().is_none() {
        File::create_new(&marker)?;
    }
    if !marker.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Identity {
    volume: u32,
    index: [u32; 2],
    created: [u32; 2],
    written: [u32; 2],
    size: u64,
}

fn identify(file: &File) -> io::Result<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || info.nNumberOfLinks != 1
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
    {
        return Err(invalid());
    }
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index: [info.nFileIndexHigh, info.nFileIndexLow],
        created: [
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime,
        ],
        written: [
            info.ftLastWriteTime.dwHighDateTime,
            info.ftLastWriteTime.dwLowDateTime,
        ],
        size: u64::from(info.nFileSizeHigh) << 32 | u64::from(info.nFileSizeLow),
    })
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
enum Kind {
    Replay,
    Live,
    Offline,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Item {
    kind: Kind,
    key: String,
    replay: Option<String>,
    identity: Identity,
    keep: bool,
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    by_health: bool,
    #[serde(default)]
    seconds: Option<u32>,
}

impl Item {
    fn path(&self, root: &Path) -> io::Result<PathBuf> {
        if self.replay.as_ref().is_some_and(|id| !hex(id, 64)) {
            return Err(invalid());
        }
        let path = match self.kind {
            Kind::Replay => {
                let id = self.replay.as_ref().ok_or_else(invalid)?;
                super::super::playback::slot_number(&self.key).map_err(|_| invalid())?;
                root.join("archive").join(id).join(&self.key)
            }
            Kind::Live | Kind::Offline => {
                if !hex(&self.key, 32) {
                    return Err(invalid());
                }
                let dir = if self.kind == Kind::Live {
                    root.join("live")
                } else {
                    root.join("automatic/observations")
                };
                dir.join(&self.key).join("replay.mp4")
            }
        };
        Ok(path)
    }

    fn remove(&self, root: &Path) -> io::Result<()> {
        let path = self.path(root)?;
        super::super::library::check_folder(path.parent().unwrap()).map_err(|_| invalid())?;
        // Verify and delete through the same exclusive handle. Never follow a replacement.
        let file = File::options()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        if identify(&file)? != self.identity {
            return Err(invalid());
        }
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write_bytes(path, &serde_json::to_vec(value)?)
}

pub(super) fn write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), super::now_ms()));
    let mut f = File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(super) struct Store {
    pub root: PathBuf,
    index: PathBuf,
    items: Vec<Item>,
}

impl Store {
    pub fn load(dir: &Path, root: PathBuf) -> io::Result<Self> {
        let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let index = dir.join(format!("automatic-{hash:x}.json"));
        let mut items: Vec<Item> = if index.try_exists()? {
            let bytes = super::super::read(&index, 16 << 20).map_err(|_| invalid())?;
            serde_json::from_slice(&bytes)?
        } else {
            Vec::new()
        };
        for item in &items {
            item.path(&root)?;
        }
        items.retain(|i| {
            i.path(&root)
                .is_ok_and(|p| !matches!(p.try_exists(), Ok(false)))
        });
        Ok(Self { root, index, items })
    }

    pub fn check_current(&self, dir: &Path) -> io::Result<()> {
        if Self::load(dir, self.root.clone())?.items != self.items {
            return Err(io::Error::other(
                "The recording index changed. Reopen Roundcheck to load it.",
            ));
        }
        Ok(())
    }

    pub fn live(&self, id: &str) -> Option<PathBuf> {
        self.items
            .iter()
            .rev()
            .find(|i| i.kind == Kind::Live && i.replay.as_deref() == Some(id))?
            .path(&self.root)
            .ok()
    }

    pub fn protected(&self, id: &str) -> Option<bool> {
        let mut entries = self
            .items
            .iter()
            .filter(|i| i.replay.as_deref() == Some(id));
        let first = entries.next()?;
        Some(first.keep && entries.all(|i| i.keep))
    }

    pub fn protect(&mut self, id: &str, keep: bool) -> io::Result<()> {
        let previous = self.items.iter().map(|i| i.keep).collect::<Vec<_>>();
        for item in &mut self.items {
            if item.replay.as_deref() == Some(id) {
                item.keep = keep;
            }
        }
        if let Err(e) = write_json(&self.index, &self.items) {
            for (item, flag) in self.items.iter_mut().zip(previous) {
                item.keep = flag;
            }
            return Err(e);
        }
        Ok(())
    }

    pub fn stats(&self) -> (usize, u64, usize) {
        let mut videos = 0;
        let mut bytes = 0u64;
        for i in &self.items {
            if i.kind != Kind::Replay {
                videos += 1;
                bytes = bytes.saturating_add(i.identity.size);
            }
        }
        (videos, bytes, self.items.len() - videos)
    }

    fn register(
        &mut self,
        kind: Kind,
        key: String,
        replay: Option<String>,
        path: &Path,
    ) -> io::Result<()> {
        super::super::library::check_folder(path.parent().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let file = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let identity = identify(&file)?;
        if kind == Kind::Offline
            && let Some(old) = self.items.iter().find(|i| i.kind == kind && i.key == key)
        {
            return if old.replay == replay
                && old.identity == identity
                && old.path(&self.root)? == path
            {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        let keep = replay
            .as_deref()
            .is_some_and(|id| self.protected(id) == Some(true));
        let item = Item {
            kind,
            key,
            replay,
            identity,
            keep,
            confirmed: false,
            by_health: false,
            seconds: if kind == Kind::Live {
                links::duration(&file)
            } else {
                None
            },
        };
        if item.identity.size == 0
            || item.path(&self.root)? != path
            || self.items.iter().any(|i| i.identity == item.identity)
        {
            return Err(invalid());
        }
        self.items.push(item);
        if let Err(e) = write_json(&self.index, &self.items) {
            self.items.pop();
            return Err(e);
        }
        Ok(())
    }

    pub fn offline(&mut self, csv: &Path, id: &str) -> io::Result<()> {
        let dir = csv.parent().ok_or_else(invalid)?;
        let key = dir
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        self.register(
            Kind::Offline,
            key.into(),
            Some(id.into()),
            &dir.join("replay.mp4"),
        )
    }

    pub fn clip(&mut self, key: String, replay: Option<String>) -> io::Result<()> {
        if !hex(&key, 32) {
            return Err(invalid());
        }
        let path = self.root.join("live").join(&key).join("replay.mp4");
        self.register(Kind::Live, key, replay, &path)
    }

    pub fn archive(&mut self, slot: &Slot) -> io::Result<PathBuf> {
        let source = slot.path.as_deref().ok_or_else(invalid)?;
        let data = super::super::read(source, 8 << 20).map_err(|_| invalid())?;
        if format!("{:x}", Sha256::digest(&data)) != slot.id {
            return Err(invalid());
        }
        super::super::playback::slot_number(&slot.name).map_err(|_| invalid())?;
        let base = self.root.join("archive");
        fs::create_dir_all(&base)?;
        super::super::library::check_folder(&base).map_err(|_| invalid())?;
        let folder = base.join(&slot.id);
        fs::create_dir(&folder)?;
        let path = folder.join(&slot.name);
        let mut f = File::create_new(&path)?;
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        self.register(
            Kind::Replay,
            slot.name.clone(),
            Some(slot.id.clone()),
            &path,
        )?;
        Ok(path)
    }

    pub fn rotate(&mut self, policy: Policy, busy: &[&str]) -> io::Result<(Vec<String>, bool)> {
        let mut removed = Vec::new();
        let mut blocked = false;
        for saves in [true, false] {
            let limit = if saves { policy.copies } else { policy.videos };
            let cap = if saves {
                0
            } else {
                u64::from(policy.gb) * 1_000_000_000
            };
            if limit == 0 && cap == 0 {
                continue;
            }
            let applies = |i: &Item| (i.kind == Kind::Replay) == saves && !i.keep;
            let mut count = self.items.iter().filter(|i| applies(i)).count();
            let mut size = self
                .items
                .iter()
                .filter(|i| applies(i))
                .fold(0u64, |sum, i| sum.saturating_add(i.identity.size));
            let mut left = count;
            self.items.retain(|i| {
                if !applies(i) {
                    return true;
                }
                left -= 1;
                if (limit == 0 || count <= usize::from(limit)) && (cap == 0 || size <= cap) {
                    return true;
                }
                if left == 0 || i.replay.as_deref().is_some_and(|id| busy.contains(&id)) {
                    blocked = true;
                    return true;
                }
                match i.remove(&self.root) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => {
                        blocked = true;
                        return true;
                    }
                }
                count -= 1;
                size = size.saturating_sub(i.identity.size);
                if let Some(id) = &i.replay {
                    removed.push(id.clone());
                }
                false
            });
        }
        write_json(&self.index, &self.items)?;
        Ok((removed, blocked))
    }
}
