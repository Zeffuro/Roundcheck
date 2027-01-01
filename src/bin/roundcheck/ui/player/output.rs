use windows::{
    Win32::{
        Media::Audio::*,
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
    },
    core::Result,
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) struct Output {
    render: IAudioRenderClient,
    client: IAudioClient,
    pub capacity: u32,
    started: bool,
    _apartment: Apartment,
}

impl Output {
    pub fn open() -> Result<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as _,
            nChannels: 2,
            nSamplesPerSec: 48000,
            nAvgBytesPerSec: 192000,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let apartment = Apartment;
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                600_000,
                0,
                &format,
                None,
            )?;
            Ok(Self {
                render: client.GetService()?,
                capacity: client.GetBufferSize()?.min(2880),
                client,
                started: false,
                _apartment: apartment,
            })
        }
    }

    pub fn queued(&self) -> Result<u32> {
        unsafe { self.client.GetCurrentPadding() }
    }

    pub fn write(&mut self, pcm: &[u8]) -> Result<()> {
        assert!(!pcm.is_empty() && pcm.len().is_multiple_of(4));
        assert!(pcm.len() <= self.capacity as usize * 4);
        let count = (pcm.len() / 4) as u32;
        unsafe {
            let dest = self.render.GetBuffer(count)?;
            let flags = if cfg!(test) {
                dest.write_bytes(0, pcm.len());
                AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
            } else {
                dest.copy_from_nonoverlapping(pcm.as_ptr(), pcm.len());
                0
            };
            self.render.ReleaseBuffer(count, flags)?;
            if !self.started {
                self.client.Start()?;
                self.started = true;
            }
        }
        Ok(())
    }

    fn reset(&mut self) -> Result<()> {
        unsafe {
            let stopped = self.client.Stop();
            self.client.Reset()?;
            self.started = false;
            stopped
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.reset();
    }
}

#[test]
#[ignore = "Requires a Windows playback endpoint. Writes only silence."]
fn reset_discards_the_native_queue() {
    let mut output = Output::open().unwrap();
    assert!((480..=2880).contains(&output.capacity));
    for _ in 0..3 {
        output
            .write(&vec![0; output.capacity as usize * 4])
            .unwrap();
        assert!(output.queued().unwrap() > 0);
        output.reset().unwrap();
        assert_eq!(output.queued().unwrap(), 0);
    }
}
