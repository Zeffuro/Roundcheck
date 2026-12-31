use std::{
    env,
    path::{Component, Path, PathBuf, Prefix},
};
pub fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

pub fn executable(dir: &Path, excluded: Option<&Path>) -> Option<PathBuf> {
    if !local(dir) {
        return None;
    }
    let exe = dir.join("ffmpeg.exe").canonicalize().ok()?;
    if !local(&exe) || !exe.is_file() || !exe.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    if let Some(cwd) = excluded
        && exe
            .parent()?
            .as_os_str()
            .eq_ignore_ascii_case(cwd.as_os_str())
    {
        return None;
    }
    Some(exe)
}

pub fn find() -> Option<PathBuf> {
    if let Some(exe) = executable(env::current_exe().ok()?.parent()?, None) {
        return Some(exe);
    }
    let cwd = env::current_dir().ok()?.canonicalize().ok()?;
    env::split_paths(&env::var_os("PATH")?).find_map(|dir| executable(&dir, Some(&cwd)))
}
