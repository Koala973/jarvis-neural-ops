//! Optional NVIDIA telemetry. Keep the driver library alive for the whole session.
use std::{
    ffi::{c_char, c_void, OsString},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::{
        LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LoadLibraryW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        },
        SystemInformation::GetSystemDirectoryW,
    },
};

use crate::wide;

type Device = *mut c_void;
type Lifecycle = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Name = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
type Temperature = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Query<T> = unsafe extern "C" fn(Device, *mut T) -> i32;

#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

struct Library {
    module: HMODULE,
    shutdown: Option<Lifecycle>,
}

impl Library {
    fn load() -> Option<Self> {
        let mut dir = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
        let mut module = null_mut();
        if (1..dir.len()).contains(&len) {
            let path = PathBuf::from(OsString::from_wide(&dir[..len])).join("nvml.dll");
            module = unsafe { LoadLibraryW(wide(path).as_ptr()) };
        }
        if module.is_null() {
            let path = wide(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll");
            module = unsafe { LoadLibraryW(path.as_ptr()) };
        }
        if module.is_null() {
            // Never let the bare-name fallback search the current working directory.
            module = unsafe {
                LoadLibraryExW(
                    wide("nvml.dll").as_ptr(),
                    null_mut(),
                    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
        }
        if module.is_null() {
            return None;
        }
        Some(Self {
            module,
            shutdown: None,
        })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // Only a successful init installs shutdown, including on later discovery failure.
        unsafe {
            if let Some(shutdown) = self.shutdown {
                shutdown();
            }
            FreeLibrary(self.module);
        }
    }
}

pub(crate) struct NvmlSensor {
    _library: Library,
    device: Device,
    name: Option<Name>,
    temperature: Option<Temperature>,
    power: Option<Query<u32>>,
    enforced_limit: Option<Query<u32>>,
    management_limit: Option<Query<u32>>,
    fan: Option<Query<u32>>,
    memory: Option<Query<NvmlMemory>>,
    utilization: Option<Query<NvmlUtilization>>,
}

// SAFETY: NVML is thread-safe. Its device handles and the Win32 module reference
// are not thread-affine. Moving the collector keeps the owning library and all
// pointers together; no pointer escapes the sensor or outlives shutdown.
unsafe impl Send for NvmlSensor {}

use crate::telemetry::Readings;

impl NvmlSensor {
    pub fn new() -> Option<Self> {
        let mut library = Library::load()?;
        // SAFETY: Each symbol below is paired with its NVML C prototype.
        // The library remains loaded until all calls, including shutdown, finish.
        macro_rules! symbol {
            ($name:literal, $ty:ty) => {
                unsafe { GetProcAddress(library.module, $name.as_ptr().cast()) }.map(|ptr| unsafe {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(ptr)
                })
            };
        }
        let init =
            symbol!(c"nvmlInit_v2", Lifecycle).or_else(|| symbol!(c"nvmlInit", Lifecycle))?;
        let shutdown = symbol!(c"nvmlShutdown", Lifecycle)?;
        let count = symbol!(c"nvmlDeviceGetCount_v2", Count)
            .or_else(|| symbol!(c"nvmlDeviceGetCount", Count))?;
        let handle = symbol!(c"nvmlDeviceGetHandleByIndex_v2", Handle)
            .or_else(|| symbol!(c"nvmlDeviceGetHandleByIndex", Handle))?;
        if unsafe { init() } != 0 {
            return None;
        }
        library.shutdown = Some(shutdown);
        let mut devices = 0;
        if unsafe { count(&mut devices) } != 0 {
            return None;
        }
        let device = (0..devices).find_map(|index| {
            let mut device = null_mut();
            (unsafe { handle(index, &mut device) } == 0 && !device.is_null()).then_some(device)
        })?;
        Some(Self {
            device,
            name: symbol!(c"nvmlDeviceGetName", Name),
            temperature: symbol!(c"nvmlDeviceGetTemperature", Temperature),
            power: symbol!(c"nvmlDeviceGetPowerUsage", Query<u32>),
            enforced_limit: symbol!(c"nvmlDeviceGetEnforcedPowerLimit", Query<u32>),
            management_limit: symbol!(c"nvmlDeviceGetPowerManagementLimit", Query<u32>),
            fan: symbol!(c"nvmlDeviceGetFanSpeed", Query<u32>),
            memory: symbol!(c"nvmlDeviceGetMemoryInfo", Query<NvmlMemory>),
            utilization: symbol!(c"nvmlDeviceGetUtilizationRates", Query<NvmlUtilization>),
            _library: library,
        })
    }

    pub fn name(&self) -> Option<String> {
        let mut buf = [0u8; 128];
        if unsafe { self.name?(self.device, buf.as_mut_ptr().cast(), buf.len() as u32) } != 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0)?;
        let name = std::str::from_utf8(&buf[..end]).ok()?.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    fn query<T: Default>(&self, query: Option<Query<T>>) -> Option<T> {
        let mut value = T::default();
        (unsafe { query?(self.device, &mut value) } == 0).then_some(value)
    }

    pub fn sample(&self) -> Readings {
        let memory = self.query(self.memory);
        let watts = |mw: u32| mw as f32 / 1000.0;
        Readings {
            temp_c: self.temperature.and_then(|read| {
                let mut temp = 0;
                (unsafe { read(self.device, 0, &mut temp) } == 0).then_some(temp as f32)
            }),
            power_w: self.query(self.power).map(watts),
            power_limit_w: self
                .query(self.enforced_limit)
                .or_else(|| self.query(self.management_limit))
                .map(watts),
            fan_pct: self.query(self.fan),
            util_pct: self.query(self.utilization).map(|u| u.gpu),
            vram_used_bytes: memory.as_ref().map(|m| m.used),
            vram_total_bytes: memory.map(|m| m.total),
        }
    }
}
