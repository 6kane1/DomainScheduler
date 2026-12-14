//! NVML (nvml.dll, the NVIDIA driver's management library) for the undervolt mode (2.1.1-test2): the graphics clock
//! lock (`nvmlDeviceSetGpuLockedClocks` / `nvmlDeviceResetGpuLockedClocks`, the calls behind `nvidia-smi -lgc` / `-rgc`;
//! they need administrator rights, which Toolbox has) and the readings shown in the overclock window (graphics clock,
//! power, temperature, load, the clock range).
//!
//! The library is loaded at run time by its full path (System32, else the NVSMI folder of older drivers) and kept.
//! Only the first card is used, and only when it is the only NVIDIA card (NvOc writes the offset of the first NvAPI
//! card; with one card both libraries name the same one). The types are written from the NVML API reference: every
//! function returns nvmlReturn_t (0 = success), a device is an opaque handle, clocks are MHz, power mW.

use crate::base::hooks::lock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// One reading of the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmlLive {
    /// The graphics clock now, MHz.
    pub clock_mhz: u32,
    /// Power draw, milliwatts (0 when the card does not report it).
    pub power_mw: u32,
    /// °C (0 when not reported).
    pub temp_c: u32,
    /// GPU load in percent (the share of time a kernel ran in the last sample period).
    pub util_pct: u32,
}

/// The graphics clocks the driver offers: the lowest and highest supported clock and the card's maximum boost clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmlClocks {
    /// The lowest supported graphics clock (0 = the driver did not list them).
    pub min_mhz: u32,
    /// The highest graphics clock the card may run (nvmlDeviceGetMaxClockInfo).
    pub max_mhz: u32,
}

pub struct Nvml;

/// A failed start is tried again after this time (the driver is not ready at logon, or is being replaced).
pub(crate) const TRY_AGAIN: Duration = Duration::from_secs(10);
/// A call said that the card or the driver behind the handle is gone (a driver update, a restart of the card).
static LOST: AtomicBool = AtomicBool::new(false);

struct State {
    tried: Option<Instant>,
    error: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    api: Option<drv::Api>,
}

static GATE: Mutex<State> = Mutex::new(State { tried: None, error: String::new(), api: None });

impl Nvml {
    /// Loads nvml.dll and finds the card once. Err: why the clock lock is not offered (no library, no card, more than
    /// one NVIDIA card, the driver refused to start NVML).
    pub fn open() -> Result<(), String> {
        let _d = super::nv_oc::gate(); // 2.1.1-test4: one lock for every driver call
        let st = &mut *lock(&GATE);
        open_in(st)
    }

    /// The graphics clock range the driver offers.
    pub fn clocks() -> Result<NvmlClocks, String> {
        let _d = super::nv_oc::gate(); // 2.1.1-test4: one lock for every driver call
        let st = &mut *lock(&GATE);
        open_in(st)?;
        drv::clocks(st.api.as_ref())
    }

    /// The current readings; None when NVML is not there.
    pub fn live() -> Option<NvmlLive> {
        // 2.1.1-test4: the 1-second poll skips a reading while another driver call runs
        let Some(_d) = super::nv_oc::try_gate() else { return None };
        let st = &mut *lock(&GATE);
        open_in(st).ok()?;
        drv::live(st.api.as_ref())
    }

    /// Locks the graphics clock into min..max MHz.
    pub fn lock_clocks(min_mhz: u32, max_mhz: u32) -> Result<(), String> {
        let _d = super::nv_oc::gate(); // 2.1.1-test4: one lock for every driver call
        let st = &mut *lock(&GATE);
        open_in(st)?;
        drv::lock(st.api.as_ref(), min_mhz, max_mhz)
    }

    /// Removes the graphics clock lock (the driver's own boost behaviour again).
    pub fn unlock_clocks() -> Result<(), String> {
        let _d = super::nv_oc::gate(); // 2.1.1-test4: one lock for every driver call
        let st = &mut *lock(&GATE);
        open_in(st)?;
        drv::unlock(st.api.as_ref())
    }

    /// The handle is taken anew at the next call (the card was restarted by this program).
    pub fn reopen() {
        LOST.store(true, Ordering::SeqCst);
    }

    /// NVML's return codes in words (the ones these calls give).
    pub fn status_text(rc: i32) -> String {
        use crate::base::l::L;
        match rc {
            3 => L::t("this graphics card or driver does not support it").to_string(),
            4 => L::t("administrator rights are needed").to_string(),
            2 => L::t("the driver refused the value").to_string(),
            _ => crate::lf!("driver code {0}", rc),
        }
    }
}

fn open_in(st: &mut State) -> Result<(), String> {
    if LOST.swap(false, Ordering::SeqCst) {
        drv::close(st.api.take());
        st.tried = None;
    }
    if let Some(at) = st.tried {
        if st.error.is_empty() {
            return Ok(());
        }
        if at.elapsed() < TRY_AGAIN {
            return Err(st.error.clone());
        }
    }
    st.tried = Some(Instant::now());
    st.error.clear();
    match drv::open() {
        Ok(api) => {
            #[cfg(windows)]
            {
                st.api = Some(api);
            }
            #[cfg(not(windows))]
            let _ = api;
            Ok(())
        }
        Err(e) => {
            st.error = e.clone();
            Err(e)
        }
    }
}

#[cfg(windows)]
mod drv {
    use super::{Nvml, NvmlClocks, NvmlLive, LOST};
    use crate::base::l::L;
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};

    type Dev = *mut c_void;
    type InitFn = unsafe extern "C" fn() -> i32;
    type CountFn = unsafe extern "C" fn(*mut u32) -> i32;
    type HandleFn = unsafe extern "C" fn(u32, *mut Dev) -> i32;
    type ClockFn = unsafe extern "C" fn(Dev, u32, *mut u32) -> i32;
    type U32Fn = unsafe extern "C" fn(Dev, *mut u32) -> i32;
    type UtilFn = unsafe extern "C" fn(Dev, *mut [u32; 2]) -> i32;
    type MemClocksFn = unsafe extern "C" fn(Dev, *mut u32, *mut u32) -> i32;
    type GfxClocksFn = unsafe extern "C" fn(Dev, u32, *mut u32, *mut u32) -> i32;
    type LockFn = unsafe extern "C" fn(Dev, u32, u32) -> i32;
    type ResetFn = unsafe extern "C" fn(Dev) -> i32;

    const CLOCK_GRAPHICS: u32 = 0;
    const TEMPERATURE_GPU: u32 = 0;

    pub struct Api {
        shutdown: Option<InitFn>,
        dev: usize,
        clock: Option<ClockFn>,
        max_clock: Option<ClockFn>,
        power: Option<U32Fn>,
        temp: Option<ClockFn>,
        util: Option<UtilFn>,
        mem_clocks: Option<MemClocksFn>,
        gfx_clocks: Option<GfxClocksFn>,
        lock: Option<LockFn>,
        reset: Option<ResetFn>,
    }

    // SAFETY: the handle is an NVML device handle, valid for the life of the process and usable from any thread
    // (NVML is thread-safe); every call goes through the module's mutex anyway.
    unsafe impl Send for Api {}

    fn load() -> Option<isize> {
        let sys = crate::native::sys::system_directory();
        let mut paths = vec![sys.join("nvml.dll")];
        paths.push(std::path::PathBuf::from(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll"));
        for p in paths {
            if !p.is_file() {
                continue;
            }
            let w = crate::native::win::wide(&p.to_string_lossy());
            // SAFETY: a NUL-terminated absolute path; its dependencies come from its own folder and System32.
            let m = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if !m.is_null() {
                return Some(m as isize);
            }
        }
        None
    }

    fn sym<T: Copy>(m: isize, name: &[u8]) -> Option<T> {
        // SAFETY: m is a loaded module, the name is NUL-terminated; T is the function's signature (size of a pointer).
        let p = unsafe { GetProcAddress(m as _, name.as_ptr()) }?;
        debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
        Some(unsafe { std::mem::transmute_copy::<usize, T>(&(p as usize)) })
    }

    pub fn open() -> Result<Api, String> {
        let Some(m) = load() else { return Err(L::t("nvml.dll of the NVIDIA driver was not found").to_string()) };
        let init: Option<InitFn> = sym(m, b"nvmlInit_v2\0");
        let count: Option<CountFn> = sym(m, b"nvmlDeviceGetCount_v2\0");
        let handle: Option<HandleFn> = sym(m, b"nvmlDeviceGetHandleByIndex_v2\0");
        let (Some(init), Some(count), Some(handle)) = (init, count, handle) else {
            return Err(L::t("The NVIDIA driver does not offer the needed functions").to_string());
        };
        // SAFETY: the NVML signatures above.
        let rc = unsafe { init() };
        if rc != 0 {
            return Err(crate::lf!("NVML did not start: {0}", Nvml::status_text(rc)));
        }
        let mut n = 0u32;
        // SAFETY: as above.
        if unsafe { count(&mut n) } != 0 || n == 0 {
            return Err(L::t("No NVIDIA graphics card was found").to_string());
        }
        if n > 1 {
            return Err(L::t("More than one NVIDIA graphics card: undervolt mode is offered only with one").to_string());
        }
        let mut dev: Dev = std::ptr::null_mut();
        // SAFETY: as above.
        if unsafe { handle(0, &mut dev) } != 0 || dev.is_null() {
            return Err(L::t("No NVIDIA graphics card was found").to_string());
        }
        Ok(Api {
            shutdown: sym(m, b"nvmlShutdown\0"),
            dev: dev as usize,
            clock: sym(m, b"nvmlDeviceGetClockInfo\0"),
            max_clock: sym(m, b"nvmlDeviceGetMaxClockInfo\0"),
            power: sym(m, b"nvmlDeviceGetPowerUsage\0"),
            temp: sym(m, b"nvmlDeviceGetTemperature\0"),
            util: sym(m, b"nvmlDeviceGetUtilizationRates\0"),
            mem_clocks: sym(m, b"nvmlDeviceGetSupportedMemoryClocks\0"),
            gfx_clocks: sym(m, b"nvmlDeviceGetSupportedGraphicsClocks\0"),
            lock: sym(m, b"nvmlDeviceSetGpuLockedClocks\0"),
            reset: sym(m, b"nvmlDeviceResetGpuLockedClocks\0"),
        })
    }

    pub fn close(a: Option<Api>) {
        if let Some(f) = a.and_then(|a| a.shutdown) {
            // SAFETY: no arguments; the library itself stays loaded.
            unsafe { f() };
        }
    }

    /// UNINITIALIZED, DRIVER_NOT_LOADED, GPU_IS_LOST, RESET_REQUIRED: the handle is taken anew at the next call.
    fn seen(rc: i32) -> i32 {
        if matches!(rc, 1 | 9 | 15 | 16) {
            LOST.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        rc
    }

    fn missing() -> String {
        L::t("The NVIDIA driver does not offer the needed functions").to_string()
    }

    pub fn clocks(a: Option<&Api>) -> Result<NvmlClocks, String> {
        let a = a.ok_or_else(missing)?;
        let dev = a.dev as Dev;
        let mut max = 0u32;
        let f = a.max_clock.ok_or_else(missing)?;
        // SAFETY: NVML signatures; dev is the device handle.
        let rc = seen(unsafe { f(dev, CLOCK_GRAPHICS, &mut max) });
        if rc != 0 || max == 0 {
            return Err(crate::lf!("The driver did not report the highest graphics clock: {0}", Nvml::status_text(rc)));
        }
        // The lowest supported graphics clock: listed per memory clock; the lowest over the highest memory clock's list.
        let mut min = 0u32;
        if let (Some(mc), Some(gc)) = (a.mem_clocks, a.gfx_clocks) {
            let mut mems = [0u32; 32];
            let mut n = mems.len() as u32;
            // SAFETY: the buffer holds n values.
            if unsafe { mc(dev, &mut n, mems.as_mut_ptr()) } == 0 && n > 0 {
                let mem = mems[..(n as usize).min(mems.len())].iter().copied().max().unwrap_or(0);
                let mut gfx = vec![0u32; 512];
                let mut g = gfx.len() as u32;
                // SAFETY: as above.
                if unsafe { gc(dev, mem, &mut g, gfx.as_mut_ptr()) } == 0 && g > 0 {
                    min = gfx[..(g as usize).min(gfx.len())].iter().copied().filter(|&c| c > 0).min().unwrap_or(0);
                }
            }
        }
        Ok(NvmlClocks { min_mhz: min, max_mhz: max })
    }

    pub fn live(a: Option<&Api>) -> Option<NvmlLive> {
        let a = a?;
        let dev = a.dev as Dev;
        let mut l = NvmlLive::default();
        // SAFETY: NVML signatures; a failed reading leaves 0.
        unsafe {
            if let Some(f) = a.clock {
                if seen(f(dev, CLOCK_GRAPHICS, &mut l.clock_mhz)) != 0 {
                    l.clock_mhz = 0;
                }
            }
            if let Some(f) = a.power {
                if f(dev, &mut l.power_mw) != 0 {
                    l.power_mw = 0;
                }
            }
            if let Some(f) = a.temp {
                if f(dev, TEMPERATURE_GPU, &mut l.temp_c) != 0 {
                    l.temp_c = 0;
                }
            }
            if let Some(f) = a.util {
                let mut u = [0u32; 2];
                if f(dev, &mut u) == 0 {
                    l.util_pct = u[0].min(100);
                }
            }
        }
        Some(l)
    }

    pub fn lock(a: Option<&Api>, min: u32, max: u32) -> Result<(), String> {
        let a = a.ok_or_else(missing)?;
        let f = a.lock.ok_or_else(missing)?;
        // SAFETY: NVML signature.
        let rc = seen(unsafe { f(a.dev as Dev, min, max) });
        if rc == 0 {
            Ok(())
        } else {
            Err(crate::lf!("The driver refused the clock limit: {0}", Nvml::status_text(rc)))
        }
    }

    pub fn unlock(a: Option<&Api>) -> Result<(), String> {
        let a = a.ok_or_else(missing)?;
        let f = a.reset.ok_or_else(missing)?;
        // SAFETY: NVML signature.
        let rc = seen(unsafe { f(a.dev as Dev) });
        if rc == 0 {
            Ok(())
        } else {
            Err(crate::lf!("The driver did not remove the clock limit: {0}", Nvml::status_text(rc)))
        }
    }
}

#[cfg(not(windows))]
mod drv {
    use super::{NvmlClocks, NvmlLive};

    pub struct Api;

    pub fn close(_a: Option<Api>) {}

    fn none() -> String {
        crate::base::l::L::t("nvml.dll of the NVIDIA driver was not found").to_string()
    }
    pub fn open() -> Result<Api, String> {
        Err(none())
    }
    pub fn clocks(_a: Option<&Api>) -> Result<NvmlClocks, String> {
        Err(none())
    }
    pub fn live(_a: Option<&Api>) -> Option<NvmlLive> {
        None
    }
    pub fn lock(_a: Option<&Api>, _min: u32, _max: u32) -> Result<(), String> {
        Err(none())
    }
    pub fn unlock(_a: Option<&Api>) -> Result<(), String> {
        Err(none())
    }
}
