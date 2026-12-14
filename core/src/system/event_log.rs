//! The System event log, read in this process (wevtapi.dll, loaded at run time from System32): one query ("was there such
//! an event?") and a subscription. Used by the boot guard (unexpected shutdowns) and by the undervolt mode (driver
//! resets); before 2.1.1-test7 the first one started wevtutil.exe up to three times at every start.
//!
//! A query that fails is an error of its own (`Err`), never "nothing was logged": the callers then do not apply an
//! overclock on a log they could not read.

/// Whether the System log holds an event for the XPath, newest first. Err: the log could not be read.
pub fn any(xpath: &str) -> Result<bool, String> {
    drv::any(xpath)
}

/// Calls f (on the event log's own thread) for every new event of the XPath, for the life of the process.
pub fn subscribe(xpath: &str, f: fn()) -> bool {
    drv::subscribe(xpath, f)
}

#[cfg(windows)]
mod drv {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

    type QueryFn = unsafe extern "system" fn(isize, *const u16, *const u16, u32) -> isize;
    type NextFn = unsafe extern "system" fn(isize, u32, *mut isize, u32, u32, *mut u32) -> i32;
    type CloseFn = unsafe extern "system" fn(isize) -> i32;
    type Cb = unsafe extern "system" fn(i32, *const c_void, isize) -> u32;
    type SubscribeFn = unsafe extern "system" fn(isize, *mut c_void, *const u16, *const u16, isize, *const c_void, Option<Cb>, u32) -> isize;

    struct Api {
        query: QueryFn,
        next: NextFn,
        close: CloseFn,
        subscribe: SubscribeFn,
    }

    const QUERY_CHANNEL_PATH: u32 = 1;
    const QUERY_REVERSE: u32 = 0x200;
    const SUBSCRIBE_FUTURE: u32 = 1;
    const ACTION_DELIVER: i32 = 1;

    static API: OnceLock<Option<Api>> = OnceLock::new();

    fn api() -> Option<&'static Api> {
        API.get_or_init(|| {
            let w = crate::native::win::wide("wevtapi.dll");
            // SAFETY: a NUL-terminated name, searched in System32 only.
            let m = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if m.is_null() {
                return None;
            }
            let get = |n: &[u8]| -> Option<usize> {
                // SAFETY: a loaded module and a NUL-terminated name.
                unsafe { GetProcAddress(m, n.as_ptr()) }.map(|p| p as usize)
            };
            let (q, n, c, s) = (get(b"EvtQuery\0")?, get(b"EvtNext\0")?, get(b"EvtClose\0")?, get(b"EvtSubscribe\0")?);
            // SAFETY: the wevtapi exports have these signatures.
            unsafe {
                Some(Api {
                    query: std::mem::transmute::<usize, QueryFn>(q),
                    next: std::mem::transmute::<usize, NextFn>(n),
                    close: std::mem::transmute::<usize, CloseFn>(c),
                    subscribe: std::mem::transmute::<usize, SubscribeFn>(s),
                })
            }
        })
        .as_ref()
    }

    const ERROR_NO_MORE_ITEMS: u32 = 259;

    fn failed() -> String {
        crate::lf!("the event log could not be read (error {0})", crate::native::win::last_error())
    }

    pub fn any(xpath: &str) -> Result<bool, String> {
        let Some(a) = api() else { return Err(failed()) };
        let ch = crate::native::win::wide("System");
        let q = crate::native::win::wide(xpath);
        // SAFETY: NUL-terminated strings; the handles are closed below.
        unsafe {
            let h = (a.query)(0, ch.as_ptr(), q.as_ptr(), QUERY_CHANNEL_PATH | QUERY_REVERSE);
            if h == 0 {
                return Err(failed());
            }
            let mut ev = 0isize;
            let mut got = 0u32;
            let found = (a.next)(h, 1, &mut ev, 10_000, 0, &mut got) != 0 && got > 0;
            let r = if found || crate::native::win::last_error() as u32 == ERROR_NO_MORE_ITEMS { Ok(found) } else { Err(failed()) };
            if found && ev != 0 {
                (a.close)(ev);
            }
            (a.close)(h);
            r
        }
    }

    unsafe extern "system" fn on_event(action: i32, ctx: *const c_void, _ev: isize) -> u32 {
        if action == ACTION_DELIVER && !ctx.is_null() {
            // SAFETY: the context is the fn() given to `subscribe`.
            unsafe { std::mem::transmute::<*const c_void, fn()>(ctx)() };
        }
        0
    }

    pub fn subscribe(xpath: &str, f: fn()) -> bool {
        let Some(a) = api() else { return false };
        let ch = crate::native::win::wide("System");
        let q = crate::native::win::wide(xpath);
        // SAFETY: NUL-terminated strings; the subscription stays open for the life of the process.
        let h = unsafe { (a.subscribe)(0, std::ptr::null_mut(), ch.as_ptr(), q.as_ptr(), 0, f as *const c_void, Some(on_event), SUBSCRIBE_FUTURE) };
        h != 0
    }
}

#[cfg(not(windows))]
mod drv {
    pub fn any(_xpath: &str) -> Result<bool, String> {
        Ok(false)
    }
    pub fn subscribe(_xpath: &str, _f: fn()) -> bool {
        false
    }
}

