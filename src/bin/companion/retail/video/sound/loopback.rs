use super::{Pcm, Result, Track, create};
use std::{
    mem::ManuallyDrop,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::Audio::*,
        System::{
            Com::{StructuredStorage::PROPVARIANT, *},
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Variant::VT_BLOB,
        },
    },
    core::{HRESULT, Interface, Ref, implement},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_PCM as _,
    nChannels: 2,
    nSamplesPerSec: 48000,
    nAvgBytesPerSec: 192000,
    nBlockAlign: 4,
    wBitsPerSample: 16,
    cbSize: 0,
};
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Complete {
    tx: mpsc::Sender<()>,
    params: AUDIOCLIENT_ACTIVATION_PARAMS,
}
impl IActivateAudioInterfaceCompletionHandler_Impl for Complete_Impl {
    fn ActivateCompleted(
        &self,
        _: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows_core::Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }
}

fn activate(pid: u32) -> Result<IAudioClient> {
    unsafe {
        let (tx, rx) = mpsc::channel();
        let obj = windows_core::ComObject::new(Complete {
            tx,
            params: AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                        TargetProcessId: pid,
                        ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                    },
                },
            },
        });
        // The COM callback owns the blob even if activation times out. The variant only borrows it.
        let mut v = ManuallyDrop::new(PROPVARIANT::default());
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as _,
            pBlobData: std::ptr::addr_of!(obj.get().params).cast_mut().cast(),
        };
        let handler: IActivateAudioInterfaceCompletionHandler = obj.into_interface();

        let op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*v),
            &handler,
        )?;
        rx.recv_timeout(Duration::from_secs(3))?;
        let (mut hr, mut unk) = (HRESULT(-1), None);
        op.GetActivateResult(&mut hr, &mut unk)?;
        hr.ok()?;
        let client: IAudioClient = unk.ok_or("No Windows audio client.")?.cast()?;

        Ok(client)
    }
}

fn timestamp(tick: u64) -> Result<Instant> {
    let (mut counter, mut frequency) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut frequency)?;
        QueryPerformanceCounter(&mut counter)?;
    }
    let now = Instant::now();
    let delta = tick as i128 - (counter as i128 * 10_000_000 / frequency as i128);
    if delta.abs() > 50_000_000 {
        return Err("Invalid game audio clock.".into());
    }
    let elapsed = Duration::from_nanos(delta.unsigned_abs() as u64 * 100);
    Ok(if delta > 0 {
        now + elapsed
    } else {
        now - elapsed
    })
}

fn receive(
    capture: &IAudioCaptureClient,
    pcm: &mut Pcm<impl std::io::Write>,
    first: &mut impl FnMut(Instant),
) -> Result<()> {
    let (mut data, mut count, mut flags, mut tick) = (std::ptr::null_mut(), 0, 0, 0);
    unsafe {
        capture.GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut tick))?;
    }
    if count == 0 {
        return Ok(());
    }
    let result = (|| -> Result<()> {
        if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
            return Err("Windows could not timestamp game audio.".into());
        }
        if pcm.origin.is_none() {
            first(timestamp(tick)?);
        }
        let bytes = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
            None
        } else if data.is_null() {
            return Err("Missing game audio buffer.".into());
        } else {
            // The negotiated format has four bytes per stereo frame until ReleaseBuffer.
            Some(unsafe { std::slice::from_raw_parts(data, count as usize * 4) })
        };
        pcm.packet(tick, count, bytes)
    })();
    unsafe {
        capture.ReleaseBuffer(count)?;
    }
    result
}

pub(super) fn record(pid: u32, path: PathBuf, stop: mpsc::Receiver<()>) -> Result<Track> {
    let (mut track, file) = create(path)?;
    stream(pid, stop, file, |at| track.first = at)?;
    Ok(track)
}

pub(super) fn stream(
    pid: u32,
    stop: mpsc::Receiver<()>,
    file: impl std::io::Write,
    mut first: impl FnMut(Instant),
) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? }
    let _apartment = Apartment;
    let client = activate(pid)
        .map_err(|error| format!("Windows process audio requires build 20348 or later. {error}"))?;
    let capture: IAudioCaptureClient = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            1_000_000,
            0,
            &FORMAT,
            None,
        )?;
        client.GetService()?
    };
    let mut pcm = Pcm::new(file);
    unsafe {
        client.Start()?;
    }
    let result = (|| -> Result<()> {
        loop {
            if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
                break;
            }
            if unsafe { capture.GetNextPacketSize()? } == 0 {
                if stop.recv_timeout(Duration::from_millis(4))
                    != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    break;
                }
            } else {
                receive(&capture, &mut pcm, &mut first)?;
            }
        }
        Ok(())
    })();
    unsafe {
        client.Stop()?;
    }
    result?;
    pcm.finish()
}
