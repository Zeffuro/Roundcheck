use super::*;
use std::path::{Component, Path, Prefix};
use windows::Win32::{
    Foundation::{ERROR_CANCELLED, HWND as Window},
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    },
    UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
        IFileOpenDialog, SIGDN_FILESYSPATH,
    },
};
use windows::core::{HRESULT, w};

fn pick(hwnd: HWND) -> windows::core::Result<Option<PathBuf>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(w!(
            "Choose where to create the Roundcheck recordings folder"
        ))?;
        if let Err(e) = dialog.Show(Some(Window(hwnd))) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e);
        }
        let text = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(Some(PathBuf::from(value?)))
    }
}

fn local_drive(dir: &Path) -> bool {
    dir.is_absolute()
        && matches!(dir.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        && !dir.components().any(|c| matches!(c, Component::ParentDir))
}

fn local_volume(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, 58, 92, 0];
    // Removable, fixed and RAM disks.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
}

pub(super) fn local_directory(path: &Path) -> bool {
    local_volume(path) && path.canonicalize().is_ok_and(|p| local_volume(&p)) && path.is_dir()
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Storage {
    active: Option<PathBuf>,
    previous: Vec<PathBuf>,
}

pub(super) fn default_root() -> Outcome<PathBuf> {
    Ok(local()?.join("Roundcheck/roundcheck-data"))
}

impl Storage {
    pub fn load() -> Self {
        local()
            .and_then(|d| read(&d.join("Roundcheck/recordings.json"), 1 << 20))
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .filter(|s| {
                s.active
                    .iter()
                    .chain(&s.previous)
                    .all(|p| local_drive(p) && p.ends_with("Roundcheck recordings"))
            })
            .unwrap_or_default()
    }

    pub fn label(&self) -> String {
        self.active.as_ref().map_or_else(
            || "Default   Local app data".into(),
            |p| p.display().to_string(),
        )
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for p in self
            .active
            .iter()
            .chain(&self.previous)
            .cloned()
            .chain(default_root())
        {
            if !roots.contains(&p) {
                roots.push(p)
            }
        }
        roots
    }

    fn set(&self, active: Option<PathBuf>) -> Self {
        let mut previous = self.previous.clone();
        if let Some(old) = &self.active
            && !previous.contains(old)
        {
            previous.push(old.clone());
        }
        previous.retain(|p| Some(p) != active.as_ref());
        Self { active, previous }
    }

    pub fn output(&self, mode: settings::Mode, cached: Option<&Vec<PathBuf>>) -> Outcome<PathBuf> {
        if mode == settings::Mode::Record
            && let Some(root) = &self.active
        {
            if !root.parent().is_some_and(local_directory)
                || root.symlink_metadata().is_ok_and(|m| !m.is_dir())
            {
                return Err(
                    "Recording folder unavailable. Choose a local folder in Settings.".into(),
                );
            }
            return Ok(root.clone());
        }
        if mode == settings::Mode::Fast
            && let Some(paths) = cached
        {
            let roots = self.roots();
            for path in paths {
                if let Some(root) = path.ancestors().nth(3)
                    && roots
                        .iter()
                        .any(|r| r == root || r.join("automatic") == root)
                    && local_directory(root)
                {
                    return Ok(root.to_owned());
                }
            }
        }
        default_root()
    }
}

impl App {
    pub(super) fn choose_storage(&mut self, hwnd: HWND, reset: bool) -> Outcome<()> {
        if self.playback.running() {
            return Err("Wait for the current queue to finish before changing folders.".into());
        }
        let active = if reset {
            None
        } else {
            let Some(folder) = pick(hwnd).map_err(|e| e.to_string())? else {
                return Ok(());
            };
            if !local_drive(&folder)
                || !local_directory(&folder)
                || folder.starts_with(local()?.join("GGST/Saved/SaveGames"))
            {
                return Err("Choose a local folder outside Strive saves.".into());
            }
            let root = folder.join("Roundcheck recordings");
            if root.try_exists().map_err(|e| e.to_string())?
                && (!root.symlink_metadata().is_ok_and(|m| m.is_dir())
                    || (!root.join(".roundcheck-v1").is_file()
                        && std::fs::read_dir(&root)
                            .map_err(|e| e.to_string())?
                            .next()
                            .is_some()))
            {
                return Err(
                    "That folder contains unrelated files. Choose a different location.".into(),
                );
            }
            Some(root)
        };
        let next = self.storage.set(active);
        if !self.preview {
            let dir = local()?.join("Roundcheck");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(
                dir.join("recordings.json"),
                serde_json::to_vec(&next).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        }
        self.storage = next;
        self.status = if self.preview {
            "Folder preview only.".into()
        } else {
            "New recordings will use this folder. Previous recordings stay in place.".into()
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_roots_remain_searchable_and_never_redirect_to_untrusted_csv() {
        let one = PathBuf::from(r"D:\First\Roundcheck recordings");
        let two = PathBuf::from(r"E:\Second\Roundcheck recordings");
        assert!(local_drive(&one));
        assert!(local_directory(&std::env::temp_dir()));
        assert!(!local_volume(Path::new(r"\\?\UNC\server\share")));
        assert!(!local_drive(Path::new(r"\\server\recordings")));
        assert!(!local_drive(Path::new(r"C:\test\..\bad")));
        let storage = Storage::default()
            .set(Some(one.clone()))
            .set(Some(two.clone()))
            .set(None);
        assert!(storage.roots().contains(&one) && storage.roots().contains(&two));
        let paths = vec![PathBuf::from(r"C:\Other\observations\id\observed.csv")];
        assert_eq!(
            storage.output(settings::Mode::Fast, Some(&paths)).unwrap(),
            default_root().unwrap()
        );
    }
}
