use super::{
    Outcome, Slot,
    settings::{Encoder, Options},
};
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

const MB: u64 = 1_000_000;

pub(in crate::ui) fn available(root: &Path) -> Outcome<u64> {
    let dir = root
        .ancestors()
        .find(|p| p.is_dir())
        .ok_or("Recording drive unavailable.")?;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(format!(
            "Cannot check recording space. {}",
            io::Error::last_os_error()
        ));
    }
    Ok(free)
}

pub(super) fn required(options: Options, frames: u32) -> u64 {
    estimate(options, frames, false).1
}

pub(super) fn minute(options: Options, live: bool) -> u64 {
    estimate(options, 3600, live).1
}

pub(super) fn peak(jobs: impl Iterator<Item = (Options, u32)>) -> u64 {
    let mut retained = 0u64;
    let mut peak = 0;
    for (options, frames) in jobs {
        let (output, working) = estimate(options, frames, false);
        peak = peak.max(retained.saturating_add(working));
        retained = retained.saturating_add(output);
    }
    peak
}

fn estimate(options: Options, frames: u32, live: bool) -> (u64, u64) {
    use Encoder::*;
    let rates = options
        .quality
        .rates(options.height as u32, options.fps as u32)
        .unwrap();
    let kbps = match options.encoder {
        Auto | H264 | NvidiaH264 | AmdH264 | IntelH264 => rates.h264,
        CpuH264 => rates.x264,
        _ => rates.av1,
    };
    let seconds = u64::from(frames).div_ceil(60) + 10;
    let video = u64::from(kbps) * 125 * seconds;
    // The silent MP4, 48 kHz stereo PCM and AAC mux can coexist until finalization.
    let mux = if options.game_audio {
        video + seconds * (192_000 + 16_000)
    } else if live {
        video
    } else {
        0
    };
    let output = video
        + if options.game_audio {
            seconds * 16_000
        } else {
            0
        };
    (output, video + mux + 64 * MB)
}

fn check(free: u64, need: u64) -> Outcome<()> {
    if free < need {
        return Err(format!(
            "Recording needs about {} MB including temporary files. {} MB free. Free space before retrying.",
            need.div_ceil(MB),
            free / MB
        ));
    }
    Ok(())
}

pub(in crate::ui) fn preflight(root: &Path, options: Options, frames: u32) -> Outcome<()> {
    check(available(root)?, required(options, frames))
}

pub(super) fn live_preflight(root: &Path, options: Options) -> Outcome<()> {
    check(available(root)?, minute(options, true))
}

pub(in crate::ui) fn frames(slot: &Slot) -> u32 {
    if slot.seat_frames[1] == 0 {
        let mut measured = slot.clone();
        if measured.inputs().is_ok() {
            return measured.frames;
        }
    }
    slot.frames.max(slot.seat_frames[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_includes_audio_mux_and_uses_the_volume_containing_the_target() {
        let options = Options::default();
        let silent = required(options, 3600);
        let audio = required(
            Options {
                game_audio: true,
                ..options
            },
            3600,
        );
        assert_eq!(silent, 64 * MB + 70 * 12000 * 125);
        assert_eq!(
            peak([(options, 3600); 3].into_iter()),
            silent + 2 * 70 * 12000 * 125
        );
        assert_eq!(minute(options, true), 64 * MB + 2 * 70 * 12000 * 125);
        assert_eq!(audio - silent, 70 * (12000 * 125 + 208_000));
        assert!(
            check(audio - 1, audio)
                .unwrap_err()
                .contains("temporary files")
        );
        assert!(check(audio, audio).is_ok());
        let target = std::env::temp_dir().join("roundcheck-no-such-directory/automatic");
        assert!(available(&target).is_ok());
    }
}
