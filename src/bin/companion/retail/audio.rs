use super::{Game, Result, game_pid};
use std::path::PathBuf;
use windows::{
    Win32::{
        Media::Audio::{
            DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            ISimpleAudioVolume, MMDeviceEnumerator, eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
    },
    core::Interface,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) struct GameAudio {
    devices: IMMDeviceEnumerator,
    _apartment: Apartment,
    image: PathBuf,
    reported: bool,
}

impl GameAudio {
    pub fn new() -> Result<Self> {
        let image = Game::verified_path()?;
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let apartment = Apartment;
        let devices = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        Ok(Self {
            devices,
            _apartment: apartment,
            image,
            reported: false,
        })
    }

    pub fn quiet(&mut self) -> Result<bool> {
        let Some(pid) = game_pid()? else {
            return Ok(false);
        };
        let _game = Game::open_process(pid, &self.image)?;
        let mut count = 0;
        unsafe {
            let outputs = self
                .devices
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..outputs.GetCount()? {
                let device = outputs.Item(i)?;
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                let sessions = manager.GetSessionEnumerator()?;
                for j in 0..sessions.GetCount()? {
                    let session = sessions.GetSession(j)?;
                    let control: IAudioSessionControl2 = session.cast()?;
                    if control.GetProcessId()? != pid {
                        continue;
                    }
                    let volume: ISimpleAudioVolume = session.cast()?;
                    if !volume.GetMute()?.as_bool() {
                        volume.SetMute(true, std::ptr::null())?;
                        if !volume.GetMute()?.as_bool() {
                            return Err("GGST audio session is still audible".into());
                        }
                    }
                    count += 1;
                }
            }
        }
        if count > 0 && !self.reported {
            println!("Verified GGST muted on {count} audio session(s).");
            self.reported = true;
        }
        Ok(count > 0)
    }
}

pub fn mute() -> Result<()> {
    if !GameAudio::new()?.quiet()? {
        return Err("No active GGST audio sessions found".into());
    }
    Ok(())
}
