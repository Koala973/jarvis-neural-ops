use crate::affinity::{read_qos, set_qos};
use std::{
    sync::{mpsc, Mutex},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::System::{
    Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED},
    Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as IGNORE_TIMER,
    },
};

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryTimerResolution(coarsest: *mut u32, finest: *mut u32, current: *mut u32) -> i32;
    fn NtSetTimerResolution(request: u32, enable: u8, actual: *mut u32) -> i32;
}

/// Current system timer interval in 100 ns units. Other processes can also request it.
pub fn query_timer_resolution_100ns() -> Option<u32> {
    let (mut coarse, mut fine, mut current) = (0, 0, 0);
    let status = unsafe { NtQueryTimerResolution(&mut coarse, &mut fine, &mut current) };
    (status >= 0).then_some(current)
}

struct TimerResolutionLease {
    requested: u32,
    actual: u32,
    previous: Option<(u32, u32)>,
}

impl TimerResolutionLease {
    fn acquire() -> Option<Self> {
        let process = unsafe { GetCurrentProcess() };
        let previous = read_qos(process).ok().filter(|&(control, state)| {
            set_qos(process, (control | IGNORE_TIMER, state & !IGNORE_TIMER)).is_ok()
        });
        // Avoid the 0.5000 ms boundary. Older Windows may reject the finer request.
        for requested in [5070, 10000] {
            let mut actual = 0;
            if unsafe { NtSetTimerResolution(requested, 1, &mut actual) } >= 0 {
                return Some(Self {
                    requested,
                    actual,
                    previous,
                });
            }
        }
        if let Some(state) = previous {
            let _ = set_qos(process, state);
        }
        None
    }
}

impl Drop for TimerResolutionLease {
    fn drop(&mut self) {
        unsafe { NtSetTimerResolution(self.requested, 0, &mut self.actual) };
        if let Some(state) = self.previous {
            let _ = set_qos(unsafe { GetCurrentProcess() }, state);
        }
    }
}

struct DisplayAwake;
impl DisplayAwake {
    fn acquire() -> Option<Self> {
        let flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
        (unsafe { SetThreadExecutionState(flags) } != 0).then(|| Self)
    }
}
impl Drop for DisplayAwake {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

// NtSetTimerResolution is process-wide, not reference counted by Windows.
// Serialize changes and keep both guards on the same sleeping owner thread.
struct Request {
    timer: bool,
    display: bool,
    reply: mpsc::Sender<(Option<u32>, bool)>,
}

struct Worker {
    tx: mpsc::Sender<Request>,
    thread: JoinHandle<()>,
    timers: usize,
    displays: usize,
}

static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

impl Worker {
    fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Request>();
        let thread = thread::Builder::new()
            .name("game-runtime".into())
            .spawn(move || {
                let mut timer = None;
                let mut display = None;
                for request in rx {
                    if !request.timer {
                        timer = None;
                    } else if timer.is_none() {
                        timer = TimerResolutionLease::acquire();
                    }
                    if !request.display {
                        display = None;
                    } else if display.is_none() {
                        display = DisplayAwake::acquire();
                    }
                    let _ = request
                        .reply
                        .send((timer.as_ref().map(|t| t.actual), display.is_some()));
                }
            })?;
        Ok(Self {
            tx,
            thread,
            timers: 0,
            displays: 0,
        })
    }

    fn sync(&self, timer: bool, display: bool) -> (Option<u32>, bool) {
        let (reply, status) = mpsc::channel();
        if self
            .tx
            .send(Request {
                timer: self.timers > 0 || timer,
                display: self.displays > 0 || display,
                reply,
            })
            .is_err()
        {
            return (None, false);
        }
        status.recv().unwrap_or_default()
    }

    fn stop_if_idle(slot: &mut Option<Self>) {
        if slot
            .as_ref()
            .is_some_and(|w| w.timers == 0 && w.displays == 0)
        {
            let worker = slot.take().unwrap();
            drop(worker.tx);
            let _ = worker.thread.join();
        }
    }
}

/// A share of the process timer request and/or display wake lock.
#[derive(Default)]
pub struct SessionRuntimeLease {
    actual: Option<u32>,
    awake: bool,
}

impl SessionRuntimeLease {
    /// Best effort, with independent status for each capability.
    pub fn acquire(timer: bool, display: bool) -> Self {
        if !timer && !display {
            return Self::default();
        }
        let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Worker::start().ok();
        }
        let Some(worker) = slot.as_mut() else {
            return Self::default();
        };
        let (actual, awake) = worker.sync(timer, display);
        let actual = actual.filter(|_| timer);
        let awake = display && awake;
        worker.timers += usize::from(actual.is_some());
        worker.displays += usize::from(awake);
        Worker::stop_if_idle(&mut slot);
        Self { actual, awake }
    }

    pub fn timer_actual_100ns(&self) -> Option<u32> {
        self.actual
    }
    pub fn display_awake_active(&self) -> bool {
        self.awake
    }

    pub fn release(&mut self) {
        if self.actual.is_none() && !self.awake {
            return;
        }
        let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = slot.as_mut() {
            worker.timers -= usize::from(self.actual.take().is_some());
            worker.displays -= usize::from(std::mem::take(&mut self.awake));
            if worker.timers > 0 || worker.displays > 0 {
                worker.sync(false, false);
            }
            Worker::stop_if_idle(&mut slot);
        }
    }
}
impl Drop for SessionRuntimeLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_readback_cross_thread_release_and_drop() {
        let process = unsafe { GetCurrentProcess() };
        let before = read_qos(process).ok();
        let initial = query_timer_resolution_100ns().unwrap();
        let mut lease = SessionRuntimeLease::acquire(true, true);
        assert!(lease.display_awake_active());
        let actual = lease.timer_actual_100ns().unwrap();
        let current = query_timer_resolution_100ns().unwrap();
        println!("100ns initial={initial} actual={actual} current={current}");
        assert!(actual > 0 && current > 0);
        let other = SessionRuntimeLease::acquire(true, false);
        assert!(!other.display_awake_active());
        thread::spawn(move || {
            lease.release();
            lease.release();
            assert_eq!(lease.timer_actual_100ns(), None);
            assert!(!lease.display_awake_active());
        })
        .join()
        .unwrap();
        {
            let slot = WORKER.lock().unwrap();
            let worker = slot.as_ref().unwrap();
            assert_eq!((worker.timers, worker.displays), (1, 0));
            assert_eq!(worker.sync(false, false), (Some(actual), false));
        }
        println!(
            "100ns overlapping={}",
            query_timer_resolution_100ns().unwrap()
        );
        drop(other);
        assert!(WORKER.lock().unwrap().is_none());
        assert_eq!(read_qos(process).ok(), before);
        println!("100ns released={}", query_timer_resolution_100ns().unwrap());
    }
}
