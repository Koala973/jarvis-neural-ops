use crate::{wav, VoiceError};
use jarvis_protocol::VoiceCaptureState;
use std::{
    cell::UnsafeCell,
    mem::{size_of, zeroed},
    ptr,
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::Media::Audio::*;

const MAX: usize = wav::RATE as usize * 60;
const BLOCK: usize = 1600;
const HEADER: u32 = size_of::<WAVEHDR>() as u32;
type Samples = Result<Vec<i16>, VoiceError>;
struct Active {
    stop: Sender<()>,
    worker: JoinHandle<Samples>,
}
#[derive(Default)]
pub struct Recorder(Mutex<Option<Active>>);

fn error(msg: &str) -> VoiceError {
    VoiceError::Audio(msg.into())
}

impl Recorder {
    pub fn start(&self) -> Result<VoiceCaptureState, VoiceError> {
        let mut slot = self.0.lock().map_err(|_| error("录音状态异常"))?;
        if slot.is_some() {
            return Err(error("请先结束上一次录音"));
        }
        let (stop, signal) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("jarvis-mic".into())
            .spawn(move || {
                let (mut device, name) = Device::open()?;
                device.record(signal, ready, name)
            })?;
        match started.recv() {
            Ok(state) => {
                *slot = Some(Active { stop, worker });
                Ok(state)
            }
            Err(_) => Err(worker
                .join()
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| error("录音线程启动失败"))),
        }
    }

    pub fn stop(&self) -> Samples {
        let mut slot = self.0.lock().map_err(|_| error("录音状态异常"))?;
        let active = slot.take().ok_or_else(|| error("尚未开始录音"))?;
        let _ = active.stop.send(());
        active.worker.join().map_err(|_| error("录音线程异常"))?
    }

    pub fn cancel(&self) -> Result<VoiceCaptureState, VoiceError> {
        let mut slot = self.0.lock().map_err(|_| error("录音状态异常"))?;
        if let Some(active) = slot.take() {
            let _ = active.stop.send(());
            let _ = active.worker.join();
        }
        Ok(VoiceCaptureState {
            recording: false,
            duration_ms: 0,
            rms_level: 0,
            device_name: String::new(),
        })
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

// WinMM owns queued blocks until WHDR_DONE or reset. The heap allocation never
// moves and only the recording thread accesses returned buffers.
#[repr(C, align(8))]
struct Buffer {
    header: UnsafeCell<WAVEHDR>,
    data: UnsafeCell<[i16; BLOCK]>,
}
struct Device {
    input: HWAVEIN,
    buffers: Box<[Buffer; 4]>,
    prepared: usize,
}
fn check(code: u32) -> Result<(), VoiceError> {
    if code == 0 {
        Ok(())
    } else {
        Err(error(&format!(
            "麦克风录音失败（WinMM {code}），请检查设备和权限"
        )))
    }
}

impl Device {
    fn open() -> Result<(Self, String), VoiceError> {
        unsafe {
            if waveInGetNumDevs() == 0 {
                return Err(error("未检测到可用麦克风设备"));
            }
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: wav::RATE,
                nAvgBytesPerSec: wav::RATE * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut input = ptr::null_mut();
            check(waveInOpen(&mut input, WAVE_MAPPER, &fmt, 0, 0, 0))?;
            let mut device = Self {
                input,
                buffers: Box::new(zeroed()),
                prepared: 0,
            };
            let mut caps: WAVEINCAPSW = zeroed();
            let mut id = 0;
            let name = if waveInGetID(input, ptr::addr_of_mut!(id)) == 0
                && waveInGetDevCapsW(id as usize, &mut caps, size_of::<WAVEINCAPSW>() as u32) == 0
            {
                let name = caps.szPname;
                String::from_utf16_lossy(&name)
                    .trim_end_matches('\0')
                    .to_owned()
            } else {
                "默认麦克风".into()
            };
            for block in device.buffers.iter() {
                let h = block.header.get();
                (*h).lpData = block.data.get().cast();
                (*h).dwBufferLength = (BLOCK * 2) as u32;
                check(waveInPrepareHeader(input, h, HEADER))?;
                device.prepared += 1;
                check(waveInAddBuffer(input, h, HEADER))?;
            }
            check(waveInStart(input))?;
            Ok((device, name))
        }
    }

    fn record(
        &mut self,
        stop: Receiver<()>,
        ready: Sender<VoiceCaptureState>,
        name: String,
    ) -> Samples {
        let start = Instant::now();
        let mut notify = Some((ready, name));
        let mut samples = Vec::new();
        let mut next = 0;
        loop {
            let finishing = samples.len() >= MAX
                || start.elapsed() >= Duration::from_secs(60)
                || !matches!(
                    stop.recv_timeout(Duration::from_millis(10)),
                    Err(RecvTimeoutError::Timeout)
                );
            unsafe {
                if finishing {
                    check(waveInStop(self.input))?;
                    check(waveInReset(self.input))?;
                }
                for _ in 0..self.prepared {
                    let block = &self.buffers[next];
                    let h = block.header.get();
                    // Buffer alignment also aligns the packed dwFlags field.
                    if ptr::addr_of!((*h).dwFlags).read_volatile() & WHDR_DONE == 0 {
                        break;
                    }
                    let n = ((*h).dwBytesRecorded as usize / 2)
                        .min(BLOCK)
                        .min(MAX - samples.len());
                    samples.extend_from_slice(&(&*block.data.get())[..n]);
                    if !finishing {
                        check(waveInAddBuffer(self.input, h, HEADER))?;
                    }
                    next = (next + 1) % self.prepared;
                }
            }
            // Report the first real level, without blocking startup on silent drivers.
            if !samples.is_empty() || start.elapsed() >= Duration::from_millis(250) {
                if let Some((ready, device_name)) = notify.take() {
                    ready
                        .send(VoiceCaptureState {
                            recording: true,
                            duration_ms: samples.len() as u64 * 1000 / u64::from(wav::RATE),
                            rms_level: wav::compute_rms_level(&samples),
                            device_name,
                        })
                        .map_err(|_| error("录音已取消"))?;
                }
            }
            if finishing {
                return Ok(samples);
            }
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            waveInReset(self.input);
            for block in self.buffers.iter().take(self.prepared) {
                waveInUnprepareHeader(self.input, block.header.get(), HEADER);
            }
            waveInClose(self.input);
        }
    }
}
