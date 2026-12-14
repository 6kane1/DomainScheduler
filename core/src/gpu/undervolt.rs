//! The undervolt mode of NVIDIA cards (2.1.1-test2).
//!
//! Undervolt mode = the core clock offset (+X MHz, the overclock window's core slider) PLUS a maximum graphics clock
//! lock at a limit F. The offset shifts the whole voltage/frequency curve up (every voltage point gets +X MHz); the lock
//! stops the card at F, so it reaches F at a lower voltage: the flat curve people draw by hand in curve editors. The
//! higher the offset, the lower the voltage at F. Measured on the owner's RTX 5060 (offset +150, limit 2900, CS2): the
//! loaded clock rose 2752 -> 2857 MHz while the power fell 104.8 -> 93.8 W and FPS stayed the same.
//!
//! What is written: the core offset through NvOc (the driver's P-state table, capped at `NvOc::CAP_UNDERVOLT_CORE_KHZ`
//! and the driver's range) and the clock lock through NVML (`nvmlDeviceSetGpuLockedClocks(min, F)`). Never the voltage
//! boost, the power limit or the temperature limit. Order: the lock first, then the offset (a raised offset without the
//! lock would be a plain overclock); switching off: the offset back first, then the lock removed.
//!
//! 2.1.1-test6 (owner: "memory overclocking while undervolt mode is on"): the memory clock offset is part of the mode.
//! It is written through the same P-state table (NvOc, memory domain 4, `NvAPI_GPU_SetPstates20`), inside the range the
//! driver reports and NvOc's +1500 MHz cap, AFTER the lock and the curve (a memory write never touches either). Applying
//! new core/limit values keeps the memory offset in force; a memory change alone writes only the memory domain (the
//! curve and the lock stay as they are). The memory offset goes through the same pending marker and 2-minute
//! confirmation: a driver reset or an unconfirmed restart puts it back to the confirmed value or to 0 with the rest.
//!
//! Safety (the owner's top rule):
//!  - before a new value is written, a pending marker is saved (gpu-undervolt.json in the protected state folder);
//!    the value is confirmed after `CONFIRM` (2 minutes) in force in the same boot with no driver reset;
//!  - at the start of Toolbox, an unconfirmed value from an earlier boot (Windows restarted or crashed within the
//!    2 minutes) puts the card back to stock (lock removed, offset 0); the last confirmed value stays the one offered;
//!  - a driver reset (`tdr`: all its events are one) goes back to the last confirmed value, or to stock when the
//!    confirmed value itself was in force; an error event of an application (nvlddmkm 13, 109 ...) stops only a value
//!    that is being tried;
//!  - at start only a confirmed value is applied again, and not when Windows crashed or the driver reset since;
//!  - 2.1.1-test7: what is "in force" is read back from the card (`on_card`): before a confirmation, when the window
//!    opens and when the caller asks (`check_card`). A card that did not take the confirmed values (the driver was not
//!    ready, the event log could not be read) keeps the mode on and gets them at the next start; every case where they
//!    are not on the card is kept with its time and reason (`SkippedUtc`, `SkippedWhy`) for the window;
//!  - Reset to stock, Put everything back, Factory reset and Undo remove the lock and the offset (`put_back`).

use super::nv_curve::{self, VfCurve};
use super::nv_oc::{NvClock, NvOc};
use super::nvml::{Nvml, NvmlClocks, NvmlLive};
use super::profiles::{GpuOcLogic, GpuRange};
use super::tdr::{self, Kind};
use super::clampi;
use crate::base::app_log::{AppLog, Sev};
use crate::base::hooks::{lock, Hook};
use crate::base::l::L;
use crate::base::state_dir::store_dir;
use crate::base::time::{DateTime, TimeSpan};
use crate::lf;
use crate::system::boot_guard::{stj_dt, BootGuard};
use crate::topo::reservation::Reservation;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What the mode keeps between runs (gpu-undervolt.json).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UvState {
    /// The mode is on: a clock lock of Toolbox is in force (the pending values while Pending, else the confirmed ones).
    #[serde(rename = "On")]
    pub on: bool,
    /// The last confirmed offset and limit (MHz): offered in the window and the only values applied again at start.
    #[serde(rename = "Confirmed")]
    pub confirmed: bool,
    #[serde(rename = "OffsetMhz")]
    pub offset_mhz: i32,
    #[serde(rename = "LimitMhz")]
    pub limit_mhz: i32,
    /// When the confirmed values were last put in force (a crash or a driver reset after it stops the next re-apply).
    #[serde(rename = "InForceUtc", with = "stj_dt")]
    pub in_force_utc: DateTime,
    /// The core offset before the mode was switched on (put back when it is switched off).
    #[serde(rename = "PrevOffsetMhz")]
    pub prev_offset_mhz: i32,
    /// A value written but not confirmed yet.
    #[serde(rename = "Pending")]
    pub pending: bool,
    #[serde(rename = "PendingOffsetMhz")]
    pub pending_offset_mhz: i32,
    #[serde(rename = "PendingLimitMhz")]
    pub pending_limit_mhz: i32,
    #[serde(rename = "AppliedUtc", with = "stj_dt")]
    pub applied_utc: DateTime,
    #[serde(rename = "AppliedBootUtc", with = "stj_dt")]
    pub applied_boot_utc: DateTime,
    /// The highest graphics clock seen with the card at least `BUSY_PCT` busy and the mode off (the limit's prefill).
    #[serde(rename = "SeenMaxMhz")]
    pub seen_max_mhz: i32,
    /// 2.1.1-test3: the values in force went through the V/F points (flat curve) rather than the global offset.
    #[serde(rename = "Curve")]
    pub curve: bool,
    /// The point deltas (kHz) before the mode, put back when it goes off (and by Reset/Undo).
    #[serde(rename = "OrigDeltasKhz")]
    pub orig_deltas: Vec<i32>,
    /// The card whose planned curve the user confirmed once (the first write on a card asks).
    #[serde(rename = "CurveCard")]
    pub curve_card: String,
    /// 2.1.1-test4: the values in force have no NVML clock lock (the driver refused it; the flat curve limits alone).
    #[serde(rename = "NoLock")]
    pub no_lock: bool,
    /// 2.1.1-test6: the memory clock offset (MHz): the confirmed one, the pending one, the one before the mode.
    #[serde(rename = "MemMhz")]
    pub mem_mhz: i32,
    #[serde(rename = "PendingMemMhz")]
    pub pending_mem_mhz: i32,
    #[serde(rename = "PrevMemMhz")]
    pub prev_mem_mhz: i32,
    /// The memory values above are real. False in a file written before test6 (nothing is known about the memory: the
    /// offset on the card, say of a start profile, is left alone until the next Apply).
    #[serde(rename = "MemSet")]
    pub mem_set: bool,
    /// 2.1.1-test7: the mode is on, but the confirmed values are not on the card (a start that failed): tried again at
    /// the next start.
    #[serde(rename = "NotInForce")]
    pub not_in_force: bool,
    /// Since when and why the confirmed values are not on the card ("" = nothing to say; see `skipped_text`).
    #[serde(rename = "SkippedUtc", with = "stj_dt")]
    pub skipped_utc: DateTime,
    #[serde(rename = "SkippedWhy")]
    pub skipped_why: String,
    #[serde(rename = "SkippedInfo")]
    pub skipped_info: String,
    /// The point deltas (kHz) as the card returned them after the write: what `on_card` compares with.
    #[serde(rename = "DeltasKhz")]
    pub deltas: Vec<i32>,
    /// The driver refused to remove the clock lock: Reset to stock tries again also when the mode is off.
    #[serde(rename = "LockLeft")]
    pub lock_left: bool,
}

impl UvState {
    /// The values in force while the mode is on.
    pub fn in_force(&self) -> Option<(i32, i32)> {
        if !self.on || self.not_in_force && !self.pending {
            None
        } else if self.pending {
            Some((self.pending_offset_mhz, self.pending_limit_mhz))
        } else {
            Some((self.offset_mhz, self.limit_mhz))
        }
    }

    /// 2.1.1-test6: the memory offset the mode has in force (None: off, or not known: `mem_set`).
    pub fn in_force_mem(&self) -> Option<i32> {
        if self.in_force().is_none() || !self.mem_set {
            None
        } else if self.pending {
            Some(self.pending_mem_mhz)
        } else {
            Some(self.mem_mhz)
        }
    }

    fn skip(&mut self, why: &str, info: &str) {
        self.skipped_utc = DateTime::utc_now();
        self.skipped_why = why.into();
        self.skipped_info = info.into();
    }

    fn clear_skip(&mut self) {
        self.not_in_force = false;
        self.skipped_utc = DateTime::MIN;
        self.skipped_why.clear();
        self.skipped_info.clear();
    }

    /// Why the values are not on the card, in the language of the window; None when there is nothing to say.
    pub fn skipped_text(&self) -> Option<String> {
        Some(match self.skipped_why.as_str() {
            "" => return None,
            "crash" => L::t("Windows went down unexpectedly after the values were set").to_string(),
            "reset" => L::t("the graphics driver was reset with the values in force").to_string(),
            "restart" => L::t("Windows restarted before the new values were confirmed").to_string(),
            "lost" => L::t("the new values were no longer on the card when they were due for the confirmation").to_string(),
            "log" => lf!("the event log could not be checked for crashes ({0}); tried again at the next start", self.skipped_info.as_str()),
            _ => lf!("the card did not take the values ({0}); tried again at the next start", self.skipped_info.as_str()),
        })
    }
}

/// What the overclock window shows of the mode, from one read of the card (2.1.1-test7: the curve was read three times).
pub struct CardView {
    /// Why the mode is not offered (None: it is).
    pub why: Option<String>,
    pub clocks: Option<NvmlClocks>,
    /// The number of curve points, or why the curve is not used.
    pub curve: Result<usize, String>,
    /// The values of the mode are on the card; None: nothing is meant to be there, or the card could not be read.
    pub on_card: Option<bool>,
}

/// What the start of Toolbox does with the saved state (pure decision: `decide_start`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartAction {
    Nothing,
    /// A value from an earlier boot was never confirmed: back to stock (the offset of that value).
    ResetUnconfirmed(i32),
    /// The value was written in this boot (Toolbox restarted, Windows did not): keep watching it until confirmed.
    KeepWaiting,
    /// The confirmed values are applied again.
    Reapply(i32, i32),
    /// The confirmed values crashed Windows or reset the driver since they were put in force: back to stock.
    SkipCrash(i32),
}

/// What a driver reset does (pure decision: `decide_tdr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrAction {
    Ignore,
    /// Back to the last confirmed values (offset, limit).
    BackToConfirmed(i32, i32),
    Stock,
    /// An error event with a confirmed value in force: named in the journal, nothing is written.
    Warn,
}

/// The card side of the mode; tests replace it with a fake (`DRIVER_HOOK`).
pub trait UvDriver: Send + Sync {
    /// The core clock entry of the driver's P-state table (offset and allowed range).
    fn core(&self) -> Result<NvClock, String>;
    /// Writes the core offset (kHz) and returns the offset in force (read back). cap None: the usual NvOc caps.
    fn set_core(&self, khz: i32, cap: Option<i32>) -> Result<i32, String>;
    /// The graphics clock range of the card (NVML).
    fn clocks(&self) -> Result<NvmlClocks, String>;
    fn lock(&self, min_mhz: u32, max_mhz: u32) -> Result<(), String>;
    fn unlock(&self) -> Result<(), String>;
    fn live(&self) -> Option<NvmlLive>;
    /// 2.1.1-test3: the V/F curve (points + deltas); Err when the interface is missing or a check fails.
    fn curve(&self) -> Result<VfCurve, String>;
    /// Writes the point deltas (kHz) and returns them read back.
    fn set_curve(&self, deltas_khz: &[i32]) -> Result<Vec<i32>, String>;
    /// The card's name (the first curve write on a card asks).
    fn card(&self) -> String;
    /// 2.1.1-test6: the memory clock entry of the P-state table (offset and allowed range).
    fn mem(&self) -> Result<NvClock, String>;
    /// Writes the memory offset (kHz, clamped by NvOc to the driver's range and its cap); the offset read back.
    fn set_mem(&self, khz: i32) -> Result<i32, String>;
}

/// NvOc (offset) + NVML (lock, readings).
pub struct RealDriver;

impl UvDriver for RealDriver {
    fn core(&self) -> Result<NvClock, String> {
        match NvOc::read() {
            Some(l) => l.into_iter().find(|c| c.domain == NvOc::DOMAIN_CORE).ok_or_else(|| L::t("This card does not have that clock").to_string()),
            None => Err({
                let e = NvOc::error();
                if e.is_empty() { L::t("The driver did not report its clocks.").to_string() } else { e }
            }),
        }
    }
    fn set_core(&self, khz: i32, cap: Option<i32>) -> Result<i32, String> {
        NvOc::set_capped(NvOc::DOMAIN_CORE, khz, cap).ok_or_else(NvOc::error)
    }
    fn clocks(&self) -> Result<NvmlClocks, String> {
        Nvml::clocks()
    }
    fn lock(&self, min_mhz: u32, max_mhz: u32) -> Result<(), String> {
        Nvml::lock_clocks(min_mhz, max_mhz)
    }
    fn unlock(&self) -> Result<(), String> {
        Nvml::unlock_clocks()
    }
    fn live(&self) -> Option<NvmlLive> {
        Nvml::live()
    }
    fn curve(&self) -> Result<VfCurve, String> {
        nv_curve::read()
    }
    fn set_curve(&self, deltas_khz: &[i32]) -> Result<Vec<i32>, String> {
        nv_curve::write(deltas_khz)
    }
    fn card(&self) -> String {
        let n = NvOc::name();
        if n.is_empty() {
            "NVIDIA".into()
        } else {
            n
        }
    }
    fn mem(&self) -> Result<NvClock, String> {
        match NvOc::read() {
            Some(l) => l.into_iter().find(|c| c.domain == NvOc::DOMAIN_MEMORY).ok_or_else(|| L::t("This card does not have that clock").to_string()),
            None => Err({
                let e = NvOc::error();
                if e.is_empty() { L::t("The driver did not report its clocks.").to_string() } else { e }
            }),
        }
    }
    fn set_mem(&self, khz: i32) -> Result<i32, String> {
        NvOc::set(NvOc::DOMAIN_MEMORY, khz).ok_or_else(NvOc::error)
    }
}

/// Tests: the card.
pub static DRIVER_HOOK: Hook<dyn UvDriver> = Hook::new();
/// Tests: where the state file is.
pub static PATH_HOOK: Hook<dyn Fn() -> PathBuf + Send + Sync> = Hook::new();

fn driver() -> Arc<dyn UvDriver> {
    DRIVER_HOOK.get().unwrap_or_else(|| Arc::new(RealDriver))
}

/// One change at a time (apply, off, the start, a driver reset, the confirmation).
static GATE: Mutex<()> = Mutex::new(());
/// Each write starts a new generation; a confirmation timer of an older one does nothing.
static GEN: AtomicU64 = AtomicU64::new(0);
/// Bumped on every change the window did not ask for itself (a confirmation, a driver reset): the window reads again.
static REV: AtomicU64 = AtomicU64::new(0);

pub type Lines = Vec<(String, Sev)>;

pub struct Undervolt;

impl Undervolt {
    pub const FILE_NAME: &'static str = "gpu-undervolt.json";
    pub const CONFIRM: TimeSpan = TimeSpan::from_secs_i(120);
    pub const OFFSET_STEP: i32 = 5;
    /// The card counts as busy from this load on (the limit's prefill).
    pub const BUSY_PCT: u32 = 80;
    /// The lowest limit offered is half the card's highest clock (a limit typed by mistake must not crawl).
    pub const LIMIT_FLOOR_SHARE: u32 = 2;
    /// The lock's lower end when the driver does not list its clocks (the idle clock of current GeForce cards).
    pub const LOCK_MIN_FALLBACK: u32 = 210;

    pub fn file_path() -> Result<PathBuf, String> {
        if let Some(h) = PATH_HOOK.get() {
            return Ok(h());
        }
        Ok(store_dir()?.join(Self::FILE_NAME))
    }

    pub fn load() -> UvState {
        Self::try_load().unwrap_or_default()
    }

    /// The state; Err: the file is there and cannot be read (it holds the original curve: it is never overwritten).
    fn try_load() -> Result<UvState, String> {
        let p = Self::file_path()?;
        if !p.is_file() {
            return Ok(UvState::default());
        }
        let bad = |e: String| crate::system::util::unreadable(Self::FILE_NAME, &e);
        let text = std::fs::read_to_string(&p).map_err(|e| bad(e.to_string()))?;
        let mut s: UvState = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| bad(e.to_string()))?;
        // A file changed by hand is cut to what the program writes.
        s.offset_mhz = clampi(s.offset_mhz, 0, NvOc::CAP_UNDERVOLT_CORE_KHZ / 1000);
        s.pending_offset_mhz = clampi(s.pending_offset_mhz, 0, NvOc::CAP_UNDERVOLT_CORE_KHZ / 1000);
        s.prev_offset_mhz = clampi(s.prev_offset_mhz, NvOc::FLOOR_KHZ / 1000, NvOc::CAP_CORE_KHZ / 1000);
        s.limit_mhz = clampi(s.limit_mhz, 0, 10_000);
        s.pending_limit_mhz = clampi(s.pending_limit_mhz, 0, 10_000);
        s.seen_max_mhz = clampi(s.seen_max_mhz, 0, 10_000);
        let (mlo, mhi) = (NvOc::FLOOR_KHZ / 1000, NvOc::CAP_MEMORY_KHZ / 1000);
        s.mem_mhz = clampi(s.mem_mhz, mlo, mhi);
        s.pending_mem_mhz = clampi(s.pending_mem_mhz, mlo, mhi);
        s.prev_mem_mhz = clampi(s.prev_mem_mhz, mlo, mhi);
        if s.confirmed && s.limit_mhz == 0 {
            s.confirmed = false;
        }
        Ok(s)
    }

    fn save(s: &UvState) -> Result<(), String> {
        Self::try_load()?;
        let p = Self::file_path()?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = PathBuf::from(format!("{}.tmp", p.display()));
        std::fs::write(&tmp, serde_json::to_string(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    /// Changes the window did not ask for itself (it reads again when this moves).
    pub fn rev() -> u64 {
        REV.load(Ordering::SeqCst)
    }

    // ---- pure ---------------------------------------------------------------------------------------------------

    /// The offset range in the mode (MHz): 0 up to the driver's maximum, at most +500, on the 5 MHz grid.
    pub fn offset_range(c: &NvClock) -> GpuRange {
        // 2.1.1-test4: a core offset the P-state table does not let us edit (some laptops): the mode then runs on the
        // curve only, whose point deltas have their own range (±1000 MHz): 0..+500.
        let hi = if c.editable { NvOc::clamp_cap(c, i32::MAX, NvOc::CAP_UNDERVOLT_CORE_KHZ) / 1000 } else { NvOc::CAP_UNDERVOLT_CORE_KHZ / 1000 };
        let max = (hi.max(0) / Self::OFFSET_STEP) * Self::OFFSET_STEP;
        GpuRange::new(0, max, Self::OFFSET_STEP)
    }

    /// 2.1.1-test6: the memory offset range in the mode: the one of the normal overclock (the driver's reported range
    /// cut by NvOc's caps, 25 MHz steps).
    pub fn mem_range(c: &NvClock) -> GpuRange {
        GpuOcLogic::mem_range(Some(c))
    }

    /// Above this memory offset (MHz) the window asks for small steps (GDDR7 loses performance before artifacts).
    pub const MEM_BIG_STEP_MHZ: i32 = 1000;

    /// The limit range (MHz): half the card's highest clock (or its lowest listed clock, when higher) up to the highest.
    pub fn limit_range(k: &NvmlClocks) -> (i32, i32) {
        let hi = k.max_mhz as i32;
        let lo = (k.min_mhz.max(k.max_mhz / Self::LIMIT_FLOOR_SHARE) as i32).min(hi);
        (lo, hi)
    }

    pub fn clamp_limit(v: i32, k: &NvmlClocks) -> i32 {
        let (lo, hi) = Self::limit_range(k);
        clampi(v, lo, hi)
    }

    /// The lower end of the lock: the lowest clock the driver lists (the card still idles down).
    pub fn lock_min(k: &NvmlClocks) -> u32 {
        let m = if k.min_mhz > 0 { k.min_mhz } else { Self::LOCK_MIN_FALLBACK };
        m.min(k.max_mhz)
    }

    /// The limit offered in the window: the confirmed one, else the highest clock seen under load at stock; 0 (the
    /// field stays empty, nothing can be applied) when neither exists. 2.1.1-test3: never the card's highest clock:
    /// on the owner's RTX 5060 test2 offered 3090 MHz, which with +350 is an overclock at ~1000 mV, not an undervolt
    /// (at stock the card holds 2752-2900 MHz under load).
    pub fn prefill(s: &UvState, k: &NvmlClocks) -> i32 {
        let v = if s.confirmed && s.limit_mhz > 0 {
            s.limit_mhz
        } else if s.seen_max_mhz > 0 {
            s.seen_max_mhz
        } else {
            return 0;
        };
        Self::clamp_limit(v, k)
    }

    /// 2.1.1-test3: a limit above the highest clock Toolbox measured under load at stock raises the clock: an
    /// overclock, not an undervolt (still allowed, the window warns). False when nothing was measured yet.
    pub fn is_overclock(limit_mhz: i32, s: &UvState) -> bool {
        s.seen_max_mhz > 0 && limit_mhz > s.seen_max_mhz
    }

    /// At the start of Toolbox. crash: Windows went down unexpectedly since the value was put in force; reset: a driver
    /// reset was logged since then.
    pub fn decide_start(s: &UvState, boot_utc: DateTime, crash: bool, reset: bool) -> StartAction {
        if s.pending {
            if !crash && BootGuard::same_boot(boot_utc, s.applied_boot_utc) {
                return StartAction::KeepWaiting;
            }
            return StartAction::ResetUnconfirmed(s.pending_offset_mhz);
        }
        if !s.on || !s.confirmed {
            return StartAction::Nothing;
        }
        if crash || reset {
            return StartAction::SkipCrash(s.offset_mhz);
        }
        StartAction::Reapply(s.offset_mhz, s.limit_mhz)
    }

    /// A driver reset with the mode on: an unconfirmed value goes back to the confirmed one (when there is one and it
    /// differs); a confirmed value that was in force goes to stock. An error event that is no reset stops only a value
    /// that is being tried: it is usually the fault of an application.
    pub fn decide_tdr(s: &UvState, kind: Kind) -> TdrAction {
        if !s.pending && s.in_force().is_none() {
            return TdrAction::Ignore;
        }
        if !s.pending && kind == Kind::Error {
            return TdrAction::Warn;
        }
        if s.pending && s.confirmed && (s.pending_offset_mhz, s.pending_limit_mhz, s.pending_mem_mhz) != (s.offset_mhz, s.limit_mhz, s.mem_mhz) {
            return TdrAction::BackToConfirmed(s.offset_mhz, s.limit_mhz);
        }
        TdrAction::Stock
    }

    /// The pending value can be confirmed: 2 minutes in force in the boot it was written in.
    pub fn can_confirm(s: &UvState, now: DateTime, boot_utc: DateTime) -> bool {
        s.pending && BootGuard::same_boot(boot_utc, s.applied_boot_utc) && now - s.applied_utc >= Self::CONFIRM
    }

    // ---- the card -----------------------------------------------------------------------------------------------

    /// Why the mode is not offered (None: it is). vendor: the maker whose overclocking the window offers.
    /// 2.1.1-test4: the mode is offered when the V/F curve can be written (the flat curve limits the clock by itself;
    /// the NVML lock is then optional), or when NVML and an editable core offset are there (offset + lock). Only
    /// NVIDIA cards count (NVML and NvAPI see no other maker's GPU: an Intel/AMD iGPU next to the NVIDIA card does not
    /// block). The reason names every check that failed.
    pub fn unavailable(vendor: &str) -> Option<String> {
        if vendor != super::GpuOc::NVIDIA {
            return Some(L::t("Undervolt mode is for NVIDIA cards only.").to_string());
        }
        let d = driver();
        Self::unavailable_in(&d.clocks(), &d.curve(), &d.core())
    }

    fn unavailable_in(nvml: &Result<NvmlClocks, String>, curve: &Result<VfCurve, String>, core: &Result<NvClock, String>) -> Option<String> {
        // more than one NVIDIA card: NvAPI writes the first one, NVML cannot tell which; never guessed
        let many = L::t("More than one NVIDIA graphics card: undervolt mode is offered only with one");
        if matches!(nvml, Err(e) if e == many) {
            return Some(lf!("Undervolt mode is not available: {0}.", many));
        }
        if curve.is_ok() {
            return None;
        }
        if nvml.is_ok() && matches!(core, Ok(c) if c.editable) {
            return None;
        }
        let mut why = Vec::new();
        if let Err(e) = curve {
            why.push(lf!("V/F curve not readable ({0})", e));
        }
        if let Err(e) = nvml {
            why.push(lf!("no NVML clock lock ({0})", e));
        }
        match core {
            Ok(c) if c.editable => {}
            Ok(_) => why.push(L::t("core clock offset not editable on this card").to_string()),
            Err(e) => why.push(lf!("core clock offset not readable ({0})", e)),
        }
        Some(lf!("Undervolt mode is not available: {0}.", why.join("; ")))
    }

    /// The limit's range source: NVML's clocks, else the curve (its highest stock point; no listed lowest clock).
    fn limits(d: &Arc<dyn UvDriver>) -> Result<NvmlClocks, String> {
        match d.clocks() {
            Ok(k) => Ok(k),
            Err(e) => Self::limits_in(&Err(e), &d.curve(), &d.core()),
        }
    }

    fn limits_in(nvml: &Result<NvmlClocks, String>, curve: &Result<VfCurve, String>, core: &Result<NvClock, String>) -> Result<NvmlClocks, String> {
        match nvml {
            Ok(k) => Ok(*k),
            Err(e) => {
                let c = curve.as_ref().map_err(|_| e.clone())?;
                let g = core.as_ref().map(|c| c.delta_khz).unwrap_or(0);
                let top = nv_curve::stock(c, g).into_iter().max().unwrap_or(0).max(0) / 1000;
                Ok(NvmlClocks { min_mhz: 0, max_mhz: top as u32 })
            }
        }
    }

    pub fn live() -> Option<NvmlLive> {
        driver().live()
    }

    /// Everything the window needs of the card, each thing read once.
    pub fn view(vendor: &str, s: &UvState) -> CardView {
        if vendor != super::GpuOc::NVIDIA {
            return CardView { why: Self::unavailable(vendor), clocks: None, curve: Err(String::new()), on_card: None };
        }
        let d = driver();
        let (nvml, curve, core) = (d.clocks(), d.curve(), d.core());
        CardView {
            why: Self::unavailable_in(&nvml, &curve, &core),
            clocks: Self::limits_in(&nvml, &curve, &core).ok(),
            on_card: s.in_force().and_then(|_| Self::on_card_in(&d, s, &curve, &core).ok()),
            curve: curve.map(|c| c.points.len()),
        }
    }

    /// Whether the values the state calls "in force" are on the card: the point deltas (or the core offset) and the
    /// memory offset. The clock lock cannot be read back. Err: the card could not be read, nothing is known.
    fn on_card(d: &Arc<dyn UvDriver>, s: &UvState) -> Result<bool, String> {
        Self::on_card_in(d, s, &if s.curve { d.curve() } else { Err(String::new()) }, &if s.curve { Err(String::new()) } else { d.core() })
    }

    fn on_card_in(d: &Arc<dyn UvDriver>, s: &UvState, curve: &Result<VfCurve, String>, core: &Result<NvClock, String>) -> Result<bool, String> {
        let Some((off, _)) = s.in_force() else { return Ok(false) };
        let core_there = if s.curve {
            let now = &curve.as_ref().map_err(|e| e.clone())?.deltas;
            if s.deltas.is_empty() {
                // a state file of test6 and before: the points below the limit carry the offset itself
                now.iter().skip(1).any(|x| (x - off * 1000).abs() <= 15_000)
            } else {
                nv_curve::same(&s.deltas, now)
            }
        } else {
            core.as_ref().map_err(|e| e.clone())?.delta_khz / 1000 == off
        };
        if !core_there {
            return Ok(false);
        }
        Ok(match (s.in_force_mem(), Self::mem_entry(d)) {
            (Some(want), Some(c)) => c.delta_khz / 1000 == want,
            _ => true,
        })
    }

    /// One read of the card (for example when a game starts): a line for the journal when the confirmed values are no
    /// longer on it (the driver was restarted or updated). Nothing is written.
    pub fn check_card() -> Lines {
        let s = Self::load();
        if s.pending || s.in_force().is_none() || !matches!(Self::on_card(&driver(), &s), Ok(false)) {
            return Vec::new();
        }
        REV.fetch_add(1, Ordering::SeqCst);
        vec![(L::t("Undervolt mode: the values are not on the card any more: the graphics driver was restarted or updated. Apply them again in the Graphics card window.").to_string(), Sev::Warn)]
    }

    /// The button of the window: the last confirmed values again. They are tried like new ones (confirmed after 2
    /// minutes), because a crash or a driver reset may have put them out of force.
    pub fn reapply() -> Lines {
        let s = Self::load();
        if !s.confirmed {
            return Vec::new();
        }
        Self::apply_with_mem(s.offset_mhz, s.limit_mhz, s.mem_set.then_some(s.mem_mhz))
    }

    /// The graphics card was restarted by this program (a new interrupt pin, `Devices`): the driver is at stock, the old
    /// handles are dead. The values that were in force are written again.
    pub fn after_card_restart() -> Lines {
        let fake = DRIVER_HOOK.is_set();
        let reopen = || {
            if !fake {
                NvOc::reopen();
                Nvml::reopen();
            }
        };
        reopen();
        let _g = lock(&GATE);
        let mut s = Self::load();
        let Some((off, lim)) = s.in_force() else { return Vec::new() };
        let d = driver();
        // the driver needs a moment to come back
        for _ in 0..20 {
            if d.core().is_ok() || fake {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            reopen();
        }
        if let Ok(true) = Self::on_card(&d, &s) {
            return Vec::new();
        }
        let mem = s.in_force_mem();
        let r = Self::rewrite(&d, &mut s, off, lim, mem);
        REV.fetch_add(1, Ordering::SeqCst);
        match r {
            Ok(v) => {
                let now = DateTime::utc_now();
                let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
                if s.pending {
                    s.applied_utc = now; // the 2 minutes start again
                    Self::schedule_confirm(gen, now);
                } else {
                    s.in_force_utc = now;
                }
                let mut lines = vec![(lf!("The graphics card was restarted: undervolt mode written again (core offset {0:+0;-0;0} MHz, clock limit {1} MHz)", v, lim), Sev::Info)];
                if let Err(e) = Self::save(&s) {
                    lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
                }
                lines
            }
            Err(e) => {
                let mut lines = vec![(lf!("The graphics card was restarted and did not take the undervolt again: {0}", &e), Sev::Warn)];
                lines.extend(Self::not_applied(&mut s, "start", &e));
                lines
            }
        }
    }

    /// The card's clock range (for the window).
    pub fn clocks() -> Option<NvmlClocks> {
        Self::limits(&driver()).ok()
    }

    /// A reading of the window's poll: the highest clock under load with the mode off and the core offset at 0
    /// (at_stock) is remembered.
    pub fn observe(l: &NvmlLive, at_stock: bool) {
        if !at_stock || l.util_pct < Self::BUSY_PCT || l.clock_mhz == 0 {
            return;
        }
        // 2.1.1-test4: the window's poll never waits behind a write (that reading is skipped)
        let _g = match GATE.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let mut s = Self::load();
        if s.on || s.pending || l.clock_mhz as i32 <= s.seen_max_mhz {
            return;
        }
        s.seen_max_mhz = l.clock_mhz as i32;
        let _ = Self::save(&s);
    }

    /// Switches the mode on, or writes new values while it is on: offset_mhz (the core slider) and limit_mhz. The memory
    /// offset in force stays as it is (2.1.1-test6).
    pub fn apply(offset_mhz: i32, limit_mhz: i32) -> Lines {
        Self::apply_with_mem(offset_mhz, limit_mhz, None)
    }

    /// 2.1.1-test6: `apply` with the memory offset of the window's slider (None: keep the memory offset in force).
    pub fn apply_with_mem(offset_mhz: i32, limit_mhz: i32, mem_mhz: Option<i32>) -> Lines {
        let _g = lock(&GATE);
        let lines = Self::apply_in(offset_mhz, limit_mhz, mem_mhz);
        Self::after_write();
        lines
    }

    /// The memory clock entry when the driver lets it be changed (None: the mode leaves the memory alone).
    fn mem_entry(d: &Arc<dyn UvDriver>) -> Option<NvClock> {
        d.mem().ok().filter(|c| c.editable)
    }

    /// 2.1.1-test6: puts the memory offset (MHz) in force when it differs from the one the driver reports; returns the
    /// offset in force. No editable memory clock: nothing is written (Ok(0)). The point deltas are read before and after
    /// the write: a driver that dropped them with it gets them back.
    fn put_mem(d: &Arc<dyn UvDriver>, want_mhz: i32) -> Result<i32, String> {
        let Some(c) = Self::mem_entry(d) else { return Ok(0) };
        if c.delta_khz / 1000 == want_mhz {
            return Ok(want_mhz);
        }
        let want = NvOc::clamp(&c, want_mhz * 1000) / 1000;
        let deltas = d.curve().ok().map(|c| c.deltas);
        nv_curve::crumb(&format!("memory offset {:+} MHz", want));
        let r = d.set_mem(want * 1000);
        if let Some(old) = deltas {
            if !d.curve().is_ok_and(|c| nv_curve::same(&old, &c.deltas)) {
                nv_curve::crumb("the memory write changed the curve: the point deltas written again");
                let back = d.set_curve(&old)?;
                if !nv_curve::same(&old, &back) {
                    return Err(L::t("the curve read back differs from what was written").to_string());
                }
            }
        }
        let v = r? / 1000;
        if v != want {
            return Err(L::t("The offset read back differs from the request").to_string());
        }
        Ok(v)
    }

    /// Puts offset + limit in force (the lock first). With the V/F point interface (`nv_curve`): the global core
    /// offset 0 and per-point deltas (+offset up to the limit, flat at the limit above it), read back; else the global
    /// offset. Returns the offset in force (MHz). Saves the original point deltas in s the first time.
    fn put_in_force(d: &Arc<dyn UvDriver>, k: &NvmlClocks, s: &mut UvState, global_khz: i32, off: i32, lim: i32) -> Result<i32, String> {
        let curve = d.curve();
        if let Ok(c) = &curve {
            if s.curve_card != d.card() {
                return Err(L::t("the planned curve of this card was not confirmed yet: nothing was written").to_string());
            }
            if !s.curve || s.orig_deltas.len() != c.deltas.len() {
                s.orig_deltas = c.deltas.clone();
            }
        }
        nv_curve::crumb(&format!("NVML lock {}-{} MHz", Self::lock_min(k), lim));
        match d.lock(Self::lock_min(k), lim as u32) {
            Ok(()) => {
                s.no_lock = false;
                s.lock_left = false;
            }
            // 2.1.1-test4: no clock lock (a laptop driver, no NVML): the flat curve alone limits the clock
            Err(e) if curve.is_ok() => {
                nv_curve::crumb(&format!("no NVML lock ({}): the flat curve alone", e));
                // a lock of the values before must not stay next to the new curve
                if s.lock_left || s.on && !s.no_lock {
                    s.lock_left = d.unlock().is_err();
                }
                s.no_lock = true;
            }
            Err(e) => return Err(e),
        }
        match curve {
            Ok(c) => {
                let planned = nv_curve::plan(&nv_curve::stock(&c, global_khz), off * 1000, lim * 1000);
                if global_khz != 0 {
                    nv_curve::crumb("global core offset 0");
                    d.set_core(0, None)?;
                }
                s.curve = true;
                nv_curve::crumb(&format!("curve +{} MHz flat at {} MHz, {} points", off, lim, planned.len()));
                let back = d.set_curve(&planned)?;
                if !nv_curve::same(&planned, &back) {
                    return Err(L::t("the curve read back differs from what was written").to_string());
                }
                s.deltas = back;
                Ok(off)
            }
            Err(e) => {
                s.curve = false;
                s.deltas.clear();
                nv_curve::crumb(&format!("no curve ({}): global core offset {:+} MHz", e, off));
                d.set_core(off * 1000, Some(NvOc::CAP_UNDERVOLT_CORE_KHZ)).map(|v| v / 1000)
            }
        }
    }

    fn apply_in(offset_mhz: i32, limit_mhz: i32, mem_mhz: Option<i32>) -> Lines {
        let d = driver();
        let fail = |e: String| vec![(lf!("Undervolt mode: {0}", e), Sev::Warn)];
        let c = match d.core() {
            Ok(c) if c.editable || d.curve().is_ok() => c,
            Ok(_) => return fail(L::t("The driver does not allow changing the core clock on this card.").to_string()),
            Err(e) => return fail(e),
        };
        let k = match Self::limits(&d) {
            Ok(k) => k,
            Err(e) => return fail(e),
        };
        // 2.1.1-test3: no limit, no write (the card's highest clock is never taken by itself).
        if limit_mhz <= 0 {
            return fail(L::t("set the clock limit first: the clock the card holds in games at stock").to_string());
        }
        let off = Self::offset_range(&c).snap(offset_mhz as f64);
        let lim = Self::clamp_limit(limit_mhz, &k);
        // 2.1.1-test6: the memory offset: the slider's (inside the driver's range), else the one in force now
        let m = Self::mem_entry(&d);
        let now_mem = m.as_ref().map(|c| c.delta_khz / 1000).unwrap_or(0);
        let want_mem = match (&m, mem_mhz) {
            // the slider stands on the 25 MHz grid: one that was not moved keeps the exact offset of another tool
            (Some(_), Some(v)) if (v - now_mem).abs() < GpuOcLogic::MEM_STEP => now_mem,
            (Some(c), Some(v)) => Self::mem_range(c).snap(v as f64),
            _ => now_mem,
        };
        let mut before = Self::load();
        let mut s = before.clone();
        let now_offset = c.delta_khz / 1000;
        if !s.on {
            s.prev_offset_mhz = clampi(now_offset, NvOc::FLOOR_KHZ / 1000, NvOc::CAP_CORE_KHZ / 1000);
            // a curve the driver refused to take back keeps its original deltas
            if !s.curve {
                s.orig_deltas.clear();
            }
        }
        if !s.on || !s.mem_set {
            s.prev_mem_mhz = clampi(now_mem, NvOc::FLOOR_KHZ / 1000, NvOc::CAP_MEMORY_KHZ / 1000);
        }
        s.mem_set = true;
        // only the memory changes: the curve and the lock are not written again
        let mem_only = before.on && before.in_force() == Some((off, lim)) && want_mem != now_mem;
        // The marker first: a write that cannot be marked is not made.
        s.pending = true;
        s.pending_offset_mhz = off;
        s.pending_limit_mhz = lim;
        s.pending_mem_mhz = want_mem;
        s.applied_utc = DateTime::utc_now();
        s.applied_boot_utc = Reservation::boot_utc();
        if let Err(e) = Self::save(&s) {
            return fail(lf!("the marker was not saved, nothing was written: {0}", e));
        }
        if mem_only {
            return match Self::put_mem(&d, want_mem) {
                Ok(v) => {
                    s.pending_mem_mhz = v;
                    s.clear_skip();
                    if let Err(e) = Self::save(&s) {
                        AppLog::add_sev(lf!("Undervolt mode: {0}", e), Sev::Warn);
                    }
                    vec![(lf!("Undervolt mode: memory clock offset {0:+0;-0;0} MHz, the curve and the clock limit unchanged (confirmed after 2 minutes without a driver reset)", v), Sev::Info)]
                }
                Err(e) => {
                    let mut lines = fail(e);
                    if let Err(e2) = Self::put_mem(&d, now_mem) {
                        lines.push((lf!("Undervolt mode: {0}", e2), Sev::Warn));
                    }
                    let _ = Self::save(&before);
                    lines
                }
            };
        }
        // the curve and the lock first, then the memory (a memory write never touches either)
        let r = Self::put_in_force(&d, &k, &mut s, c.delta_khz, off, lim).and_then(|v| Self::put_mem(&d, want_mem).map(|m| (v, m)));
        let (in_force, mem_in_force) = match r {
            Ok(v) => v,
            Err(e) => {
                // Back to what was in force before this write: the point deltas, the global offset, the lock, the memory.
                let mut lines = fail(e);
                if s.curve && !s.orig_deltas.is_empty() {
                    let back = if before.on && before.curve {
                        // the curve of the values in force before (planned again from the original deltas' stock)
                        None
                    } else {
                        Some(s.orig_deltas.clone())
                    };
                    match back {
                        Some(o) => {
                            if let Err(e2) = d.set_curve(&o) {
                                lines.push((lf!("Undervolt mode: {0}", e2), Sev::Warn));
                                before.curve = true;
                                before.orig_deltas = o;
                            }
                        }
                        None => {
                            if let Some((o2, l2)) = before.in_force() {
                                let mut b2 = before.clone();
                                if Self::put_in_force(&d, &k, &mut b2, 0, o2, l2).is_ok() {
                                    (before.deltas, before.no_lock) = (b2.deltas, b2.no_lock);
                                }
                                before.lock_left = b2.lock_left;
                            }
                        }
                    }
                }
                if !(before.on && before.curve) {
                    match before.in_force() {
                        Some((_, old_lim)) => {
                            let _ = d.lock(Self::lock_min(&k), old_lim as u32);
                        }
                        None => before.lock_left = d.unlock().is_err(),
                    }
                    if let Err(e2) = d.set_core(now_offset * 1000, Some(NvOc::CAP_UNDERVOLT_CORE_KHZ)) {
                        lines.push((lf!("Undervolt mode: {0}", e2), Sev::Warn));
                    }
                }
                if let Err(e2) = Self::put_mem(&d, now_mem) {
                    lines.push((lf!("Undervolt mode: {0}", e2), Sev::Warn));
                }
                let _ = Self::save(&before);
                return lines;
            }
        };
        s.on = true;
        s.clear_skip();
        s.pending_offset_mhz = in_force;
        s.pending_mem_mhz = mem_in_force;
        if let Err(e) = Self::save(&s) {
            AppLog::add_sev(lf!("Undervolt mode: {0}", e), Sev::Warn);
        }
        let mut lines = vec![(
            if s.curve {
                lf!("Undervolt mode: curve +{0} MHz, flat from {1} MHz, clock locked at {1} MHz (confirmed after 2 minutes without a driver reset)", in_force, lim)
            } else {
                lf!("Undervolt mode: core offset {0:+0;-0;0} MHz, clock limit {1} MHz (confirmed after 2 minutes without a driver reset)", in_force, lim)
            },
            Sev::Info,
        )];
        if mem_in_force != now_mem {
            lines.push((lf!("Undervolt mode: memory clock offset {0:+0;-0;0} MHz, confirmed together with the curve", mem_in_force), Sev::Info));
        }
        if Self::is_overclock(lim, &s) {
            lines.push((lf!("The clock limit {0} MHz is above the {1} MHz the card held under load at stock: this is an overclock, not an undervolt", lim, s.seen_max_mhz), Sev::Warn));
        }
        lines
    }

    /// Switches the mode off: the point deltas and the offset back to what they were before the mode, then the lock
    /// removed.
    pub fn off() -> Lines {
        let _g = lock(&GATE);
        let s = Self::load();
        let lines = Self::off_in(s);
        Self::after_write();
        lines
    }

    /// The original point deltas back (when the curve was used).
    fn curve_back(d: &Arc<dyn UvDriver>, s: &mut UvState, lines: &mut Lines) {
        if s.curve && !s.orig_deltas.is_empty() {
            nv_curve::crumb(&format!("curve back to the original deltas, {} points", s.orig_deltas.len()));
            match d.set_curve(&s.orig_deltas) {
                Ok(back) if nv_curve::same(&s.orig_deltas, &back) => {
                    s.curve = false;
                    s.deltas.clear();
                }
                Ok(_) => lines.push((lf!("Undervolt mode: {0}", L::t("the curve read back differs from what was written")), Sev::Warn)),
                Err(e) => lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn)),
            }
        }
    }

    /// The clock lock removed (when there is one); a refusal is remembered, so Reset to stock tries again.
    fn lock_off(d: &Arc<dyn UvDriver>, s: &mut UvState, lines: &mut Lines) {
        if s.no_lock && !s.lock_left {
            return;
        }
        s.lock_left = match d.unlock() {
            Ok(()) => false,
            Err(e) => {
                lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
                true
            }
        };
    }

    fn off_in(mut s: UvState) -> Lines {
        let d = driver();
        let mut lines = Vec::new();
        Self::curve_back(&d, &mut s, &mut lines);
        nv_curve::crumb(&format!("off: global core offset {:+} MHz, unlock", s.prev_offset_mhz));
        let editable = d.core().map(|c| c.editable).unwrap_or(true);
        let back = match if editable { d.set_core(s.prev_offset_mhz * 1000, None) } else { Ok(s.prev_offset_mhz * 1000) } {
            Ok(v) => v / 1000,
            Err(e) => {
                lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
                s.prev_offset_mhz
            }
        };
        // 2.1.1-test6: the memory offset back to the one before the mode
        if s.mem_set {
            if let Err(e) = Self::put_mem(&d, s.prev_mem_mhz) {
                lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
            }
        }
        Self::lock_off(&d, &mut s, &mut lines);
        s.on = false;
        s.pending = false;
        s.clear_skip();
        if let Err(e) = Self::save(&s) {
            lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
        }
        lines.insert(0, (lf!("Undervolt mode off: clock limit removed, core offset back to {0:+0;-0;0} MHz", back), Sev::Info));
        lines
    }

    /// Stock: the point deltas back to the original ones, the offset 0, the memory offset 0 and the lock removed; the mode off. The
    /// confirmed values stay offered. keep_on (2.1.1-test7): the mode stays on without being in force, the next start
    /// applies the confirmed values again.
    fn stock_in(s: &mut UvState, keep_on: bool) -> Lines {
        let d = driver();
        let mut lines = Vec::new();
        Self::curve_back(&d, s, &mut lines);
        nv_curve::crumb("stock: global core offset 0, unlock");
        if d.core().map(|c| c.editable).unwrap_or(true) {
            if let Err(e) = d.set_core(0, None) {
                lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
            }
        }
        // 2.1.1-test6: the memory offset goes to 0 with the rest
        if let Err(e) = Self::put_mem(&d, 0) {
            lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
        }
        Self::lock_off(&d, s, &mut lines);
        s.on = keep_on;
        s.not_in_force = keep_on;
        s.pending = false;
        if let Err(e) = Self::save(s) {
            lines.push((lf!("Undervolt mode: {0}", e), Sev::Warn));
        }
        lines
    }

    /// The card is at stock because the confirmed values could not be applied for a reason that says nothing against
    /// them (why: "start" or "log"): the mode stays on and the next start tries again.
    fn not_applied(s: &mut UvState, why: &str, info: &str) -> Lines {
        s.skip(why, info);
        s.in_force_utc = DateTime::utc_now(); // what happens from here on does not count against them
        let keep = s.confirmed;
        Self::stock_in(s, keep)
    }

    /// Something of the mode could not be taken off the card (the lock, the curve): its state file must stay.
    pub fn left_on_card() -> bool {
        Self::try_load().map(|s| s.on || s.pending || s.lock_left || s.curve).unwrap_or(true)
    }

    /// Reset to stock, Put everything back, Factory reset, Undo: when the mode is on (or a value is pending) the lock
    /// is removed and the core offset and the memory offset set to 0.
    pub fn put_back() -> Lines {
        let _g = lock(&GATE);
        let mut s = Self::load();
        if !s.on && !s.pending && !s.lock_left && !s.curve {
            return Vec::new();
        }
        s.clear_skip();
        let mut lines = Self::stock_in(&mut s, false);
        lines.insert(0, (L::t("Undervolt mode off: clock limit removed, core offset 0").to_string(), Sev::Info));
        Self::after_write();
        lines
    }

    /// At the start of Toolbox (after the GPU profile of the start): see the module notes.
    pub fn at_start() -> Lines {
        let _g = lock(&GATE);
        let mut s = match Self::try_load() {
            Ok(s) => s,
            Err(e) => return vec![(lf!("Undervolt mode: {0}", e), Sev::Warn)],
        };
        if !s.on && !s.pending {
            return Vec::new();
        }
        let since = if s.pending { s.applied_utc } else { s.in_force_utc };
        let asked = BootGuard::crash_check(since).and_then(|c| tdr::since(since, if s.pending { Kind::Error } else { Kind::Reset }).map(|r| (c, r)));
        let mut lines = Vec::new();
        let (crash, reset) = match asked {
            Ok(v) => v,
            // Not known whether Windows crashed: nothing is applied on that. A value that was being tried goes to stock.
            Err(_) if s.pending => (true, false),
            Err(e) if s.on && s.confirmed => {
                lines.push((lf!("Undervolt mode was not applied at start: {0}", &e), Sev::Warn));
                lines.extend(Self::not_applied(&mut s, "log", &e));
                Self::watch();
                return lines;
            }
            Err(_) => (false, false),
        };
        let mut what = Self::decide_start(&s, Reservation::boot_utc(), crash, reset);
        if what == StartAction::KeepWaiting && !reset && matches!(Self::on_card(&driver(), &s), Ok(false)) {
            // Fast Startup: the uptime counts on over a shutdown, but the driver started anew without the values.
            what = StartAction::ResetUnconfirmed(s.pending_offset_mhz);
        }
        match what {
            StartAction::Nothing => {}
            StartAction::ResetUnconfirmed(off) => {
                s.skip("restart", "");
                lines.extend(Self::stock_in(&mut s, false));
                lines.insert(0, (lf!("Undervolt {0:+0;-0;0} MHz was reset after an unexpected restart", off), Sev::Warn));
            }
            StartAction::SkipCrash(off) => {
                s.skip(if crash { "crash" } else { "reset" }, "");
                lines.extend(Self::stock_in(&mut s, false));
                lines.insert(
                    0,
                    (
                        if crash {
                            lf!("Undervolt {0:+0;-0;0} MHz was not applied at start: Windows went down unexpectedly after it was set. The card is at stock.", off)
                        } else {
                            lf!("Undervolt {0:+0;-0;0} MHz was not applied at start: the graphics driver was reset after it was set. The card is at stock.", off)
                        },
                        Sev::Warn,
                    ),
                );
            }
            StartAction::KeepWaiting => {
                if reset {
                    lines.extend(Self::tdr_in(Kind::Reset));
                } else {
                    Self::schedule_confirm(GEN.fetch_add(1, Ordering::SeqCst) + 1, s.applied_utc);
                }
            }
            StartAction::Reapply(off, lim) => {
                let d = driver();
                let mem = s.mem_set.then_some(s.mem_mhz);
                let r = Self::rewrite(&d, &mut s, off, lim, mem);
                match r {
                    Ok(v) => {
                        s.in_force_utc = DateTime::utc_now();
                        s.clear_skip();
                        let _ = Self::save(&s);
                        lines.push((lf!("Undervolt mode applied at start: core offset {0:+0;-0;0} MHz, clock limit {1} MHz", v, lim), Sev::Info));
                    }
                    Err(e) => {
                        lines.push((lf!("Undervolt mode was not applied at start: {0}", &e), Sev::Warn));
                        lines.extend(Self::not_applied(&mut s, "start", &e));
                        Self::schedule_retry(GEN.fetch_add(1, Ordering::SeqCst) + 1);
                    }
                }
            }
        }
        Self::watch();
        lines
    }

    /// A start that failed is tried once more a minute later (the driver was not ready at logon).
    fn schedule_retry(gen: u64) {
        if DRIVER_HOOK.is_set() {
            return; // tests call retry_start themselves
        }
        let _ = std::thread::Builder::new().name("gpu-uv-retry".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(60));
            for (l, sev) in Self::retry_start(gen) {
                AppLog::add_sev(l, sev);
            }
        });
    }

    /// The confirmed values again, when nothing was changed since the start that failed (gen).
    pub fn retry_start(gen: u64) -> Lines {
        let _g = lock(&GATE);
        let mut s = Self::load();
        if GEN.load(Ordering::SeqCst) != gen || !s.on || !s.not_in_force || !s.confirmed || s.skipped_why != "start" {
            return Vec::new();
        }
        let (off, lim, mem) = (s.offset_mhz, s.limit_mhz, s.mem_set.then_some(s.mem_mhz));
        match Self::rewrite(&driver(), &mut s, off, lim, mem) {
            Ok(v) => {
                s.in_force_utc = DateTime::utc_now();
                s.clear_skip();
                let _ = Self::save(&s);
                REV.fetch_add(1, Ordering::SeqCst);
                vec![(lf!("Undervolt mode applied at start: core offset {0:+0;-0;0} MHz, clock limit {1} MHz", v, lim), Sev::Info)]
            }
            Err(e) => {
                let mut lines = vec![(lf!("Undervolt mode was not applied at start: {0}", &e), Sev::Warn)];
                lines.extend(Self::not_applied(&mut s, "start", &e));
                lines
            }
        }
    }

    /// Puts saved values in force again (the start, a driver reset): the global offset read now counts in the stock
    /// curve (0 while the curve is used).
    /// 2.1.1-test6: then the memory offset (None: not known, left alone).
    fn rewrite(d: &Arc<dyn UvDriver>, s: &mut UvState, off: i32, lim: i32, mem: Option<i32>) -> Result<i32, String> {
        let k = Self::limits(d)?;
        let g = d.core()?.delta_khz;
        let v = Self::put_in_force(d, &k, s, g, off, Self::clamp_limit(lim, &k))?;
        if let Some(m) = mem {
            Self::put_mem(d, m)?;
        }
        Ok(v)
    }

    /// A driver reset was logged.
    pub fn on_tdr() -> Lines {
        Self::on_event(Kind::Reset)
    }

    /// The driver logged a group of events (`tdr::watch`).
    pub fn on_event(kind: Kind) -> Lines {
        let _g = lock(&GATE);
        let lines = Self::tdr_in(kind);
        if !lines.is_empty() {
            REV.fetch_add(1, Ordering::SeqCst);
        }
        lines
    }

    fn tdr_in(kind: Kind) -> Lines {
        let mut s = Self::load();
        let what = Self::decide_tdr(&s, kind);
        match what {
            TdrAction::Ignore => return Vec::new(),
            TdrAction::Warn => {
                return vec![(L::t("The NVIDIA driver logged an error with the confirmed undervolt in force: the values stay. Such errors often come from a program; if they repeat, lower the offset.").to_string(), Sev::Warn)];
            }
            _ => {}
        }
        GEN.fetch_add(1, Ordering::SeqCst); // a running confirmation timer does nothing now
        let was = s.in_force().unwrap_or((s.pending_offset_mhz, s.pending_limit_mhz));
        match what {
            TdrAction::Ignore | TdrAction::Warn => Vec::new(),
            TdrAction::BackToConfirmed(off, lim) => {
                let d = driver();
                let mem = s.mem_set.then_some(s.mem_mhz);
                let r = Self::rewrite(&d, &mut s, off, lim, mem);
                match r {
                    Ok(_) => {
                        s.pending = false;
                        s.on = true;
                        s.in_force_utc = DateTime::utc_now();
                        s.clear_skip();
                        let _ = Self::save(&s);
                        vec![(lf!("The graphics driver was reset with undervolt {0:+0;-0;0} MHz: back to the last confirmed {1:+0;-0;0} MHz at {2} MHz", was.0, off, lim), Sev::Warn)]
                    }
                    Err(e) => {
                        let mut lines = vec![(lf!("The graphics driver was reset with undervolt {0:+0;-0;0} MHz; the confirmed value could not be set ({1}): the card is back to stock", was.0, &e), Sev::Warn)];
                        lines.extend(Self::not_applied(&mut s, "start", &e));
                        lines
                    }
                }
            }
            TdrAction::Stock => {
                let mut lines = vec![(lf!("The graphics driver was reset with undervolt {0:+0;-0;0} MHz: the card is back to stock and undervolt mode is off", was.0), Sev::Warn)];
                s.skip("reset", "");
                lines.extend(Self::stock_in(&mut s, false));
                lines
            }
        }
    }

    /// 2.1.1-test3: before a write on a card whose planned curve was never confirmed: the question with the plan
    /// (None: no question, the curve is not used or the card was confirmed).
    pub fn plan_question(offset_mhz: i32, limit_mhz: i32) -> Option<String> {
        let d = driver();
        let c = d.curve().ok()?;
        let s = Self::load();
        if s.curve_card == d.card() || limit_mhz <= 0 {
            return None;
        }
        let core = d.core().ok()?;
        let k = Self::limits(&d).ok()?;
        let off = Self::offset_range(&core).snap(offset_mhz as f64);
        let lim = Self::clamp_limit(limit_mhz, &k);
        let g = core.delta_khz;
        let planned = nv_curve::plan(&nv_curve::stock(&c, g), off * 1000, lim * 1000);
        Some(lf!(
            "First curve write on {0}. Planned V/F curve (+{1} MHz, flat at {2} MHz), voltage: stock -> planned:\n\n{3}\nCompare with the curve editor of your overclocking tool (or \"Show the curve\") before you continue. Write it?",
            d.card(),
            off,
            lim,
            nv_curve::plan_summary(&c, g, &planned, lim * 1000)
        ))
    }

    /// The user confirmed the planned curve of this card.
    pub fn confirm_card() {
        let _g = lock(&GATE);
        let mut s = Self::load();
        s.curve_card = driver().card();
        let _ = Self::save(&s);
    }

    /// Whether the curve is used: Ok, or why not (the window says it; the fallback is offset + lock).
    pub fn curve_status() -> Result<usize, String> {
        driver().curve().map(|c| c.points.len())
    }

    /// The read-only dump: voltage, stock clock, clock now, point delta.
    pub fn dump() -> Result<String, String> {
        let d = driver();
        let c = d.curve()?;
        let g = d.core().map(|c| c.delta_khz).unwrap_or(0);
        Ok(format!("{}\n{}", lf!("V/F curve of {0}, {1} points, global core offset {2:+0;-0;0} MHz. At idle the lowest points read pinned at the idle clock.", d.card(), c.points.len() as i32, g / 1000), nv_curve::dump(&c, g, None)))
    }

    /// Confirms the pending value when it is due (now: the time to compare with). Lines for the log.
    pub fn confirm_if_due(gen: u64, now: DateTime) -> Lines {
        let _g = lock(&GATE);
        if GEN.load(Ordering::SeqCst) != gen {
            return Vec::new();
        }
        let mut s = Self::load();
        if !Self::can_confirm(&s, now, Reservation::boot_utc()) {
            return Vec::new();
        }
        // The subscription may have missed one (or could not be made): ask the log once more. A log or a card that
        // cannot be read proves nothing: asked again a minute later.
        let there = match tdr::since(s.applied_utc, Kind::Error) {
            Ok(true) => {
                let l = Self::tdr_in(Kind::Reset);
                REV.fetch_add(1, Ordering::SeqCst);
                return l;
            }
            Ok(false) => Self::on_card(&driver(), &s),
            Err(e) => Err(e),
        };
        match there {
            Ok(true) => {}
            Ok(false) => {
                s.skip("lost", "");
                let mut lines = vec![(lf!("Undervolt {0:+0;-0;0} MHz was not confirmed: it is no longer on the card. The card is at stock.", s.pending_offset_mhz), Sev::Warn)];
                lines.extend(Self::stock_in(&mut s, false));
                REV.fetch_add(1, Ordering::SeqCst);
                return lines;
            }
            Err(_) => {
                Self::schedule_confirm(gen, now - Self::CONFIRM + TimeSpan::from_secs(60.0));
                return Vec::new();
            }
        }
        s.pending = false;
        s.confirmed = true;
        s.offset_mhz = s.pending_offset_mhz;
        s.limit_mhz = s.pending_limit_mhz;
        s.mem_mhz = s.pending_mem_mhz;
        s.in_force_utc = s.applied_utc;
        if let Err(e) = Self::save(&s) {
            return vec![(lf!("Undervolt mode: {0}", e), Sev::Warn)];
        }
        REV.fetch_add(1, Ordering::SeqCst);
        vec![(lf!("Undervolt {0:+0;-0;0} MHz at {1} MHz is confirmed: 2 minutes without a driver reset", s.offset_mhz, s.limit_mhz), Sev::Info)]
    }

    /// The generation of the last write (tests).
    pub fn generation() -> u64 {
        GEN.load(Ordering::SeqCst)
    }

    fn after_write() {
        let s = Self::load();
        let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        if s.pending {
            Self::schedule_confirm(g, s.applied_utc);
            Self::watch();
        }
    }

    fn schedule_confirm(gen: u64, applied: DateTime) {
        if DRIVER_HOOK.is_set() {
            return; // tests call confirm_if_due themselves
        }
        let _ = std::thread::Builder::new().name("gpu-uv-confirm".into()).spawn(move || {
            let due = applied + Self::CONFIRM + TimeSpan::from_secs(1.0);
            let wait = due - DateTime::utc_now();
            if wait > TimeSpan::ZERO {
                std::thread::sleep(wait.to_std());
            }
            for (l, sev) in Self::confirm_if_due(gen, DateTime::utc_now()) {
                AppLog::add_sev(l, sev);
            }
        });
    }

    /// Subscribes to driver resets (once per run).
    fn watch() {
        if DRIVER_HOOK.is_set() {
            return;
        }
        let ok = tdr::watch(Arc::new(|kind| {
            for (l, sev) in Undervolt::on_event(kind) {
                AppLog::add_sev(l, sev);
            }
        }));
        if !ok {
            AppLog::add_sev(L::t("Undervolt mode: the event log cannot be watched for driver resets; the value is still checked before it is confirmed"), Sev::Warn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::time::Kind;
    use crate::system::boot_guard::CRASH_HOOK;
    use crate::topo::reservation::BOOT_UTC_HOOK;
    use std::sync::atomic::{AtomicBool, AtomicI64};

    /// What the fake card did, in order, and what it holds.
    #[derive(Default)]
    struct Card {
        calls: Vec<String>,
        offset_khz: i32,
        lock: Option<(u32, u32)>,
        fail_lock: bool,
        fail_unlock: bool,
        fail_set: bool,
        /// The card's curve: the stock clocks (kHz) of its points; None = no V/F point interface (fallback).
        stock: Option<Vec<i32>>,
        deltas: Vec<i32>,
        /// The read-back differs from the write (once).
        bad_readback: bool,
        /// No NVML (clocks and lock fail) / the P-state core offset is not editable.
        no_nvml: bool,
        not_editable: bool,
        /// 2.1.1-test6: the memory offset in force (kHz), the driver's upper end of its range (0 = +2000 MHz), the
        /// memory clock is not editable, the next memory write fails.
        mem_khz: i32,
        mem_max_khz: i32,
        mem_locked: bool,
        fail_mem: bool,
        /// A memory write makes the driver forget the point deltas.
        mem_drops_curve: bool,
    }

    struct Fake(Mutex<Card>);

    fn core_entry(delta: i32) -> NvClock {
        NvClock { domain: 0, editable: true, base_khz: 2_280_000, delta_khz: delta, min_delta_khz: -1_000_000, max_delta_khz: 1_000_000 }
    }
    fn mem_entry(delta: i32, max: i32) -> NvClock {
        NvClock { domain: 4, editable: true, base_khz: 14_001_000, delta_khz: delta, min_delta_khz: -1_000_000, max_delta_khz: if max > 0 { max } else { 2_000_000 } }
    }
    const CLOCKS: NvmlClocks = NvmlClocks { min_mhz: 210, max_mhz: 3090 };

    impl UvDriver for Fake {
        fn core(&self) -> Result<NvClock, String> {
            let c = lock(&self.0);
            Ok(NvClock { editable: !c.not_editable, ..core_entry(c.offset_khz) })
        }
        fn set_core(&self, khz: i32, cap: Option<i32>) -> Result<i32, String> {
            let mut c = lock(&self.0);
            if c.fail_set {
                c.calls.push(format!("set_core {} failed", khz / 1000));
                c.fail_set = false; // only the first write fails (the roll-back works)
                return Err("refused".into());
            }
            let v = NvOc::clamp_cap(&core_entry(0), khz, cap.unwrap_or(NvOc::CAP_CORE_KHZ));
            c.offset_khz = v;
            c.calls.push(format!("offset {}", v / 1000));
            Ok(v)
        }
        fn clocks(&self) -> Result<NvmlClocks, String> {
            if lock(&self.0).no_nvml {
                return Err("nvml.dll not found".into());
            }
            Ok(CLOCKS)
        }
        fn lock(&self, min: u32, max: u32) -> Result<(), String> {
            let mut c = lock(&self.0);
            if c.fail_lock {
                c.calls.push("lock failed".into());
                return Err("no permission".into());
            }
            c.lock = Some((min, max));
            c.calls.push(format!("lock {}-{}", min, max));
            Ok(())
        }
        fn unlock(&self) -> Result<(), String> {
            let mut c = lock(&self.0);
            if c.fail_unlock {
                c.calls.push("unlock failed".into());
                return Err("no permission".into());
            }
            c.lock = None;
            c.calls.push("unlock".into());
            Ok(())
        }
        fn live(&self) -> Option<NvmlLive> {
            None
        }
        fn curve(&self) -> Result<VfCurve, String> {
            let c = lock(&self.0);
            let Some(st) = &c.stock else { return Err("no VF points".into()) };
            // the effective curve: stock + global offset + point delta
            let points = st.iter().enumerate().map(|(i, &k)| nv_curve::VfPoint { uv: 650_000 + i as i32 * 10_000, khz: k + c.offset_khz + c.deltas[i] }).collect();
            Ok(VfCurve { points, deltas: c.deltas.clone() })
        }
        fn set_curve(&self, d: &[i32]) -> Result<Vec<i32>, String> {
            let mut c = lock(&self.0);
            c.deltas = d.to_vec();
            let top = d.iter().max().copied().unwrap_or(0) / 1000;
            let low = d.iter().skip(1).min().copied().unwrap_or(0) / 1000;
            c.calls.push(format!("curve {}..{}", low, top));
            if c.bad_readback {
                c.bad_readback = false;
                return Ok(d.iter().map(|x| x - 100_000).collect());
            }
            Ok(d.to_vec())
        }
        fn card(&self) -> String {
            "NVIDIA GeForce RTX 5060".into()
        }
        fn mem(&self) -> Result<NvClock, String> {
            let c = lock(&self.0);
            Ok(NvClock { editable: !c.mem_locked, ..mem_entry(c.mem_khz, c.mem_max_khz) })
        }
        fn set_mem(&self, khz: i32) -> Result<i32, String> {
            let mut c = lock(&self.0);
            if c.fail_mem {
                c.calls.push(format!("set_mem {} failed", khz / 1000));
                c.fail_mem = false;
                return Err("refused".into());
            }
            // the real write clamps to the driver's range and NvOc's +1500 MHz cap (NvOc::set)
            let v = NvOc::clamp(&mem_entry(0, c.mem_max_khz), khz);
            c.mem_khz = v;
            if c.mem_drops_curve {
                c.deltas.iter_mut().for_each(|x| *x = 0);
            }
            c.calls.push(format!("mem {}", v / 1000));
            Ok(v)
        }
    }

    fn boot1() -> DateTime {
        DateTime::from_parts(2026, 12, 10, 8, 0, 0, Kind::Utc).unwrap()
    }

    struct Env {
        card: Arc<Fake>,
        boot: Arc<AtomicI64>,
        crash: Arc<AtomicBool>,
        tdr: Arc<AtomicBool>,
        dir: PathBuf,
    }

    impl Env {
        fn new(name: &str) -> Env {
            let dir = std::env::temp_dir().join(format!("dos-uv-{}-{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let d2 = dir.clone();
            PATH_HOOK.set(Some(Arc::new(move || d2.join("gpu-undervolt.json"))));
            let card = Arc::new(Fake(Mutex::new(Card::default())));
            DRIVER_HOOK.set(Some(card.clone()));
            // boot = now - 1 hour, so a write now is in this boot
            let boot = Arc::new(AtomicI64::new(DateTime::utc_now().add_hours(-1.0).ticks));
            let b2 = boot.clone();
            BOOT_UTC_HOOK.set(Some(Arc::new(move || DateTime::utc(b2.load(Ordering::SeqCst)))));
            let crash = Arc::new(AtomicBool::new(false));
            let c2 = crash.clone();
            CRASH_HOOK.set(Some(Arc::new(move |_| c2.load(Ordering::SeqCst))));
            let tdr = Arc::new(AtomicBool::new(false));
            let t2 = tdr.clone();
            tdr::SINCE_HOOK.set(Some(Arc::new(move |_, _| Ok(t2.load(Ordering::SeqCst)))));
            Env { card, boot, crash, tdr, dir }
        }
        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.card.0).calls)
        }
        fn offset(&self) -> i32 {
            lock(&self.card.0).offset_khz / 1000
        }
        fn mem(&self) -> i32 {
            lock(&self.card.0).mem_khz / 1000
        }
        fn locked(&self) -> Option<(u32, u32)> {
            lock(&self.card.0).lock
        }
        /// Windows restarted: the driver is at stock, the boot is new.
        fn reboot(&self) {
            let mut c = lock(&self.card.0);
            c.offset_khz = 0;
            c.mem_khz = 0;
            c.lock = None;
            self.boot.store(DateTime::utc_now().ticks, Ordering::SeqCst);
        }
        /// Confirms as if 2 minutes had passed.
        fn confirm(&self) -> Lines {
            Undervolt::confirm_if_due(Undervolt::generation(), DateTime::utc_now().add_minutes(2.5))
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            PATH_HOOK.set(None);
            DRIVER_HOOK.set(None);
            BOOT_UTC_HOOK.set(None);
            CRASH_HOOK.set(None);
            tdr::SINCE_HOOK.set(None);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn offset_and_limit_are_clamped() {
        // the driver allows +1000: the mode stops at +500, never below 0, on the 5 MHz grid
        let r = Undervolt::offset_range(&core_entry(0));
        assert_eq!((0, 500, 5), (r.min, r.max, r.step));
        assert_eq!(500, r.snap(800.0));
        assert_eq!(0, r.snap(-200.0));
        assert_eq!(345, r.snap(347.0));
        // a driver that allows only +250
        let small = NvClock { max_delta_khz: 250_000, ..core_entry(0) };
        assert_eq!(250, Undervolt::offset_range(&small).max);
        // the limit: half the highest clock .. the highest clock
        assert_eq!((1545, 3090), Undervolt::limit_range(&CLOCKS));
        assert_eq!(3090, Undervolt::clamp_limit(4000, &CLOCKS));
        assert_eq!(1545, Undervolt::clamp_limit(29, &CLOCKS));
        assert_eq!(2900, Undervolt::clamp_limit(2900, &CLOCKS));
        // a listed lowest clock above half wins
        assert_eq!((1800, 2000), Undervolt::limit_range(&NvmlClocks { min_mhz: 1800, max_mhz: 2000 }));
        // the lock's lower end: the listed lowest clock, else 210
        assert_eq!(210, Undervolt::lock_min(&CLOCKS));
        assert_eq!(210, Undervolt::lock_min(&NvmlClocks { min_mhz: 0, max_mhz: 3090 }));
        assert_eq!(300, Undervolt::lock_min(&NvmlClocks { min_mhz: 300, max_mhz: 3090 }));
    }

    #[test]
    fn the_limit_prefill() {
        let mut s = UvState::default();
        assert_eq!(0, Undervolt::prefill(&s, &CLOCKS)); // nothing measured: empty, never the card's highest clock
        s.seen_max_mhz = 2752;
        assert_eq!(2752, Undervolt::prefill(&s, &CLOCKS));
        s.confirmed = true;
        s.limit_mhz = 2900;
        assert_eq!(2900, Undervolt::prefill(&s, &CLOCKS)); // the confirmed one first
        s.limit_mhz = 9000;
        assert_eq!(3090, Undervolt::prefill(&s, &CLOCKS));
    }

    /// 2.1.1-test3: without a measured clock nothing can be applied; a limit above the measured one is an overclock.
    #[test]
    fn no_limit_no_write_and_the_overclock_warning() {
        let _g = static_hooks();
        let e = Env::new("nolimit");
        let l = Undervolt::apply(350, 0);
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        assert!(e.calls().is_empty());
        assert!(!Undervolt::load().on && !Undervolt::load().pending);
        // nothing measured: no warning either way
        let mut s = UvState::default();
        assert!(!Undervolt::is_overclock(3090, &s));
        s.seen_max_mhz = 2752;
        assert!(!Undervolt::is_overclock(2752, &s));
        assert!(!Undervolt::is_overclock(2700, &s));
        assert!(Undervolt::is_overclock(2900, &s));
        // measured 2752 at stock, the limit typed as 3090: written (allowed) with a warning line
        Undervolt::observe(&NvmlLive { clock_mhz: 2752, util_pct: 98, ..Default::default() }, true);
        let l = Undervolt::apply(350, 3090);
        assert_eq!(2, l.len(), "{:?}", l);
        assert_eq!(Sev::Warn, l[1].1);
        assert!(l[1].0.contains("overclock"), "{:?}", l);
        assert_eq!(vec!["lock 210-3090", "offset 350"], e.calls());
        let l = Undervolt::apply(350, 2750);
        assert_eq!(1, l.len(), "{:?}", l);
    }

    #[test]
    fn the_seen_maximum_counts_only_under_load_with_the_mode_off() {
        let _g = static_hooks();
        let _e = Env::new("seen");
        Undervolt::observe(&NvmlLive { clock_mhz: 2800, util_pct: 50, ..Default::default() }, true);
        Undervolt::observe(&NvmlLive { clock_mhz: 2950, util_pct: 99, ..Default::default() }, false); // a profile offset was in force
        assert_eq!(0, Undervolt::load().seen_max_mhz);
        Undervolt::observe(&NvmlLive { clock_mhz: 2752, util_pct: 97, ..Default::default() }, true);
        Undervolt::observe(&NvmlLive { clock_mhz: 2700, util_pct: 99, ..Default::default() }, true);
        assert_eq!(2752, Undervolt::load().seen_max_mhz);
        Undervolt::apply(150, 2900);
        Undervolt::observe(&NvmlLive { clock_mhz: 2895, util_pct: 99, ..Default::default() }, true);
        assert_eq!(2752, Undervolt::load().seen_max_mhz);
    }

    #[test]
    fn apply_locks_first_and_off_puts_the_old_offset_back() {
        let _g = static_hooks();
        let e = Env::new("seq");
        lock(&e.card.0).offset_khz = 100_000; // a profile's +100 was in force before
        let l = Undervolt::apply(350, 2900);
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "offset 350"], e.calls());
        let s = Undervolt::load();
        assert!(s.on && s.pending && !s.confirmed);
        assert_eq!((350, 2900, 100), (s.pending_offset_mhz, s.pending_limit_mhz, s.prev_offset_mhz));
        // a higher offset while on: the old offset before the mode stays remembered
        Undervolt::apply(800, 5000);
        assert_eq!(vec!["lock 210-3090", "offset 500"], e.calls()); // clamped: +500, the card's highest clock
        assert_eq!(100, Undervolt::load().prev_offset_mhz);
        // off: the offset back first, then the lock removed
        let l = Undervolt::off();
        assert_eq!(Sev::Info, l[0].1);
        assert_eq!(vec!["offset 100", "unlock"], e.calls());
        let s = Undervolt::load();
        assert!(!s.on && !s.pending);
        assert_eq!((100, None), (e.offset(), e.locked()));
    }

    #[test]
    fn a_failed_write_changes_nothing() {
        let _g = static_hooks();
        let e = Env::new("fail");
        lock(&e.card.0).fail_lock = true;
        let l = Undervolt::apply(300, 2900);
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["lock failed", "unlock", "offset 0"], e.calls()); // the roll-back writes what was there
        assert!(!Undervolt::load().on && !Undervolt::load().pending);
        // the lock worked but the offset was refused: the lock is removed again and the old offset written back
        lock(&e.card.0).fail_lock = false;
        lock(&e.card.0).fail_set = true;
        let l = Undervolt::apply(300, 2900);
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["lock 210-2900", "set_core 300 failed", "unlock", "offset 0"], e.calls());
        assert!(!Undervolt::load().on && !Undervolt::load().pending);
        assert_eq!(None, e.locked());
    }

    #[test]
    fn confirmed_after_two_minutes_and_reapplied_at_start() {
        let _g = static_hooks();
        let e = Env::new("confirm");
        Undervolt::apply(300, 2900);
        // too early: nothing
        assert!(Undervolt::confirm_if_due(Undervolt::generation(), DateTime::utc_now()).is_empty());
        // an older timer: nothing
        assert!(Undervolt::confirm_if_due(Undervolt::generation() - 1, DateTime::utc_now().add_minutes(3.0)).is_empty());
        let l = e.confirm();
        assert_eq!(1, l.len(), "{:?}", l);
        let s = Undervolt::load();
        assert!(s.on && s.confirmed && !s.pending);
        assert_eq!((300, 2900), (s.offset_mhz, s.limit_mhz));
        e.calls();
        // a normal restart: applied again at start
        e.reboot();
        let l = Undervolt::at_start();
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "offset 300"], e.calls());
        // a crash since: not applied, stock, the values stay offered
        e.reboot();
        e.crash.store(true, Ordering::SeqCst);
        let l = Undervolt::at_start();
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
        let s = Undervolt::load();
        assert!(!s.on && s.confirmed);
        assert_eq!(2900, Undervolt::prefill(&s, &CLOCKS));
        assert!(Undervolt::at_start().is_empty()); // the mode is off: nothing more
    }

    #[test]
    fn an_unconfirmed_value_is_reset_after_a_restart() {
        let _g = static_hooks();
        let e = Env::new("pending");
        Undervolt::apply(250, 2900);
        e.confirm();
        Undervolt::apply(400, 2850); // not confirmed
        e.calls();
        // Toolbox restarted in the same boot: keeps waiting, nothing is written
        assert!(Undervolt::at_start().is_empty());
        assert!(e.calls().is_empty());
        assert!(Undervolt::load().pending);
        // Windows restarted within the 2 minutes
        e.reboot();
        let l = Undervolt::at_start();
        assert_eq!(l[0], ("Undervolt +400 MHz was reset after an unexpected restart".to_string(), Sev::Warn));
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
        let s = Undervolt::load();
        assert!(!s.on && !s.pending);
        // the last confirmed value is the one offered
        assert_eq!((true, 250, 2900), (s.confirmed, s.offset_mhz, s.limit_mhz));
        assert_eq!(2900, Undervolt::prefill(&s, &CLOCKS));
    }

    #[test]
    fn a_driver_reset_goes_back_to_the_confirmed_value_or_stock() {
        let _g = static_hooks();
        let e = Env::new("tdr");
        // nothing on: ignored
        assert!(Undervolt::on_tdr().is_empty());
        // no confirmed value yet: stock
        Undervolt::apply(450, 2900);
        e.calls();
        let l = Undervolt::on_tdr();
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
        assert!(!Undervolt::load().on);
        // a confirmed value, then a higher one resets the driver: back to the confirmed one
        Undervolt::apply(250, 2900);
        e.confirm();
        Undervolt::apply(450, 2900);
        let gen = Undervolt::generation();
        e.calls();
        let l = Undervolt::on_tdr();
        assert!(l[0].0.contains("+250"), "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "offset 250"], e.calls());
        let s = Undervolt::load();
        assert!(s.on && !s.pending && s.confirmed);
        // the timer of the failed value does nothing
        assert!(Undervolt::confirm_if_due(gen, DateTime::utc_now().add_minutes(3.0)).is_empty());
        // the confirmed value itself resets the driver: stock, mode off
        let l = Undervolt::on_tdr();
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
        assert!(!Undervolt::load().on);
        // a reset the subscription missed is found before the confirmation
        Undervolt::apply(450, 2900);
        e.calls();
        e.tdr.store(true, Ordering::SeqCst);
        let l = e.confirm();
        assert!(l[0].0.contains("+250"), "{:?}", l);
        assert!(!Undervolt::load().pending);
        // and one logged while Toolbox was closed stops the re-apply at start
        e.reboot();
        e.calls();
        let l = Undervolt::at_start();
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
    }

    #[test]
    fn put_back_unlocks_and_resets_the_offset() {
        let _g = static_hooks();
        let e = Env::new("putback");
        assert!(Undervolt::put_back().is_empty()); // the mode was never on: the card is not touched
        assert!(e.calls().is_empty());
        lock(&e.card.0).offset_khz = 120_000;
        Undervolt::apply(300, 2900);
        e.calls();
        let l = Undervolt::put_back();
        assert_eq!(Sev::Info, l[0].1);
        assert_eq!(vec!["offset 0", "unlock"], e.calls());
        assert_eq!((0, None), (e.offset(), e.locked()));
        assert!(!Undervolt::load().on);
    }

    #[test]
    fn the_start_decision() {
        let b = boot1();
        let b2 = b.add_hours(2.0);
        let mut s = UvState { on: true, pending: true, pending_offset_mhz: 300, pending_limit_mhz: 2900, applied_boot_utc: b, ..Default::default() };
        assert_eq!(StartAction::KeepWaiting, Undervolt::decide_start(&s, b.add_seconds(1.0), false, false));
        assert_eq!(StartAction::ResetUnconfirmed(300), Undervolt::decide_start(&s, b2, false, false));
        assert_eq!(StartAction::ResetUnconfirmed(300), Undervolt::decide_start(&s, b, true, false));
        s.pending = false;
        assert_eq!(StartAction::Nothing, Undervolt::decide_start(&s, b2, false, false)); // on, but nothing confirmed
        s.confirmed = true;
        s.offset_mhz = 250;
        s.limit_mhz = 2900;
        assert_eq!(StartAction::Reapply(250, 2900), Undervolt::decide_start(&s, b2, false, false));
        assert_eq!(StartAction::SkipCrash(250), Undervolt::decide_start(&s, b2, true, false));
        assert_eq!(StartAction::SkipCrash(250), Undervolt::decide_start(&s, b2, false, true));
        s.on = false;
        assert_eq!(StartAction::Nothing, Undervolt::decide_start(&s, b2, false, false));
    }

    #[test]
    fn the_state_file_is_cut_to_what_the_program_writes() {
        let _g = static_hooks();
        let e = Env::new("file");
        std::fs::create_dir_all(&e.dir).unwrap();
        std::fs::write(e.dir.join("gpu-undervolt.json"), r#"{"On":true,"Confirmed":true,"OffsetMhz":2000,"LimitMhz":2900,"PrevOffsetMhz":-900,"SeenMaxMhz":2752}"#).unwrap();
        let s = Undervolt::load();
        assert_eq!((500, -300, 2752), (s.offset_mhz, s.prev_offset_mhz, s.seen_max_mhz));
        std::fs::write(e.dir.join("gpu-undervolt.json"), "not json").unwrap();
        assert_eq!(UvState::default(), Undervolt::load());
    }

    /// A card with the V/F point interface: stock clocks 600 .. 3570 MHz in 30 MHz steps (100 points).
    fn curve_card(e: &Env) {
        let mut c = lock(&e.card.0);
        c.stock = Some((0..100).map(|i| 600_000 + i * 30_000).collect());
        c.deltas = vec![0; 100];
    }

    /// 2.1.1-test3: with the V/F points the curve itself is flat at the limit, the global offset is 0, the lock stays;
    /// off puts the original deltas and the global offset back.
    #[test]
    fn the_curve_is_flattened_at_the_limit_and_put_back() {
        let _g = static_hooks();
        let e = Env::new("curve");
        curve_card(&e);
        {
            let mut c = lock(&e.card.0);
            c.offset_khz = 100_000; // a profile's +100 before the mode
            c.deltas[5] = 15_000; // and one point the user moved in a curve editor
        }
        let before = lock(&e.card.0).deltas.clone();
        // the first write on this card asks, with the plan; nothing is written without the answer
        let q = Undervolt::plan_question(350, 2900).unwrap();
        assert!(q.contains("RTX 5060") && q.contains("2900"), "{}", q);
        let l = Undervolt::apply(350, 2900);
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        assert!(lock(&e.card.0).deltas == before);
        assert_eq!(100, e.offset());
        Undervolt::confirm_card();
        assert!(Undervolt::plan_question(350, 2900).is_none());
        e.calls();
        let l = Undervolt::apply(350, 2900);
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "offset 0", "curve -670..350"], e.calls());
        // the effective curve: +350 up to the knee, exactly 2900 above it (flat), never above
        let c = lock(&e.card.0);
        let st = c.stock.clone().unwrap();
        for i in 1..100 {
            let eff = st[i] + c.offset_khz + c.deltas[i];
            if st[i] + 350_000 <= 2_900_000 {
                assert_eq!(st[i] + 350_000, eff, "point {}", i); // the profile offset is gone, +350 from stock
            } else {
                assert_eq!(2_900_000, eff, "point {}", i);
            }
        }
        drop(c);
        let s = Undervolt::load();
        assert!(s.curve && s.on);
        assert_eq!(before, s.orig_deltas);
        // a second value while on keeps the original deltas
        Undervolt::apply(300, 2850);
        assert_eq!(before, Undervolt::load().orig_deltas);
        e.calls();
        // off: the deltas, the global offset back, the lock removed
        Undervolt::off();
        assert_eq!(vec!["curve 0..15", "offset 100", "unlock"], e.calls());
        assert_eq!(before, lock(&e.card.0).deltas);
        assert!(!Undervolt::load().curve);
    }

    #[test]
    fn the_curve_goes_back_on_put_back_restart_and_a_bad_read_back() {
        let _g = static_hooks();
        let e = Env::new("curve2");
        curve_card(&e);
        Undervolt::confirm_card();
        // a read-back that differs: everything back as before, nothing in force
        lock(&e.card.0).bad_readback = true;
        let l = Undervolt::apply(350, 2900);
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        assert_eq!(vec![0; 100], lock(&e.card.0).deltas);
        assert_eq!((0, None), (e.offset(), e.locked()));
        assert!(!Undervolt::load().on && !Undervolt::load().pending);
        // put back (Reset to stock, Undo): original deltas, offset 0, unlocked
        Undervolt::apply(350, 2900);
        e.calls();
        Undervolt::put_back();
        assert_eq!(vec!["curve 0..0", "offset 0", "unlock"], e.calls());
        // an unconfirmed curve and a restart: the original deltas are written back at start
        Undervolt::apply(350, 2900);
        e.reboot();
        lock(&e.card.0).deltas = vec![0; 100];
        e.calls();
        let l = Undervolt::at_start();
        assert!(l[0].0.contains("unexpected restart"), "{:?}", l);
        assert_eq!(vec!["curve 0..0", "offset 0", "unlock"], e.calls());
        // a confirmed curve is written again at start
        Undervolt::apply(300, 2900);
        e.confirm();
        e.reboot();
        lock(&e.card.0).deltas = vec![0; 100];
        e.calls();
        let l = Undervolt::at_start();
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "curve -670..300"], e.calls());
        // the dump reads without writing
        let d = Undervolt::dump().unwrap();
        assert!(d.contains("100 points"), "{}", d);
        assert!(e.calls().is_empty());
    }

    /// No V/F point interface: the old way (global offset + lock), and the window is told why.
    #[test]
    fn without_the_curve_the_offset_and_lock_are_used() {
        let _g = static_hooks();
        let e = Env::new("nocurve");
        assert!(Undervolt::curve_status().is_err());
        assert!(Undervolt::plan_question(350, 2900).is_none());
        Undervolt::apply(350, 2900);
        assert_eq!(vec!["lock 210-2900", "offset 350"], e.calls());
        assert!(!Undervolt::load().curve);
    }

    /// 2.1.1-test4: the window's 1-second poll (temperature, NVML readings, the seen maximum) never waits behind a
    /// driver call or a write that runs on another thread: it skips that reading instead.
    #[test]
    fn the_poll_never_waits_behind_a_driver_call() {
        let _g = static_hooks();
        let _e = Env::new("poll");
        {
            let _held = crate::gpu::nv_oc::gate();
            assert_eq!(-1, NvOc::temperature());
            assert!(crate::gpu::nvml::Nvml::live().is_none());
        }
        {
            let _held = lock(&GATE);
            Undervolt::observe(&NvmlLive { clock_mhz: 2752, util_pct: 99, ..Default::default() }, true);
        }
        assert_eq!(0, Undervolt::load().seen_max_mhz); // skipped while a write held the lock
        Undervolt::observe(&NvmlLive { clock_mhz: 2752, util_pct: 99, ..Default::default() }, true);
        assert_eq!(2752, Undervolt::load().seen_max_mhz);
    }

    /// 2.1.1-test4 (a laptop RTX 3050 could not switch the mode on): the reason names each failed check; a writable
    /// curve alone is enough (no NVML, no lock: the flat curve limits the clock), and off/stock then do not unlock.
    #[test]
    fn the_gate_names_the_failed_checks_and_the_curve_alone_is_enough() {
        let _g = static_hooks();
        let e = Env::new("gate");
        assert_eq!(Some("Undervolt mode is for NVIDIA cards only.".to_string()), Undervolt::unavailable("amd"));
        assert_eq!(None, Undervolt::unavailable("nvidia")); // NVML + editable offset
        lock(&e.card.0).not_editable = true;
        let w = Undervolt::unavailable("nvidia").unwrap();
        assert!(w.contains("V/F curve not readable") && w.contains("core clock offset not editable") && !w.contains("NVML"), "{}", w);
        lock(&e.card.0).no_nvml = true;
        let w = Undervolt::unavailable("nvidia").unwrap();
        assert!(w.contains("no NVML clock lock (nvml.dll not found)"), "{}", w);
        // the curve is writable: offered, even without NVML and an editable offset
        curve_card(&e);
        assert_eq!(None, Undervolt::unavailable("nvidia"));
        // the limit range then comes from the curve's highest stock point (3570 MHz)
        assert_eq!(Some(NvmlClocks { min_mhz: 0, max_mhz: 3570 }), Undervolt::clocks());
        Undervolt::confirm_card();
        lock(&e.card.0).fail_lock = true; // the driver refuses the lock
        e.calls();
        let l = Undervolt::apply(300, 2500);
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(vec!["lock failed", "curve -1000..300"], e.calls());
        let s = Undervolt::load();
        assert!(s.on && s.curve && s.no_lock);
        Undervolt::off();
        assert_eq!(vec!["curve 0..0"], e.calls()); // no unlock (nothing was locked), no offset (not editable)
    }
    /// 2.1.1-test6: applying the undervolt keeps the memory offset in force (no memory write), and the slider's
    /// memory offset is written after the lock and the curve.
    #[test]
    fn the_memory_offset_is_kept_when_the_undervolt_is_applied() {
        let _g = static_hooks();
        let e = Env::new("memkeep");
        lock(&e.card.0).mem_khz = 500_000; // a profile's +500 memory before the mode
        Undervolt::apply(350, 2900);
        assert_eq!(vec!["lock 210-2900", "offset 350"], e.calls());
        let s = Undervolt::load();
        assert_eq!((500, 500, Some(500)), (s.pending_mem_mhz, s.prev_mem_mhz, s.in_force_mem()));
        assert_eq!(500, e.mem());
        // new core values with the memory slider: the lock and the offset first, the memory last
        let l = Undervolt::apply_with_mem(300, 2850, Some(800));
        assert_eq!(vec!["lock 210-2850", "offset 300", "mem 800"], e.calls());
        assert_eq!(2, l.len(), "{:?}", l);
        assert!(l[1].0.contains("+800"), "{:?}", l);
        // new core values again without the memory: +800 stays
        Undervolt::apply(250, 2850);
        assert_eq!(vec!["lock 210-2850", "offset 250"], e.calls());
        assert_eq!((800, 800), (e.mem(), Undervolt::load().pending_mem_mhz));
        // off: the memory offset before the mode comes back
        Undervolt::off();
        assert_eq!(vec!["offset 0", "mem 500", "unlock"], e.calls());
        assert_eq!(500, e.mem());
    }

    /// 2.1.1-test6: a memory change alone writes only the memory domain: the curve and the lock are not touched.
    #[test]
    fn the_undervolt_is_kept_when_the_memory_changes() {
        let _g = static_hooks();
        let e = Env::new("memonly");
        curve_card(&e);
        Undervolt::confirm_card();
        Undervolt::apply(350, 2900);
        e.confirm();
        e.calls();
        let deltas = lock(&e.card.0).deltas.clone();
        let l = Undervolt::apply_with_mem(350, 2900, Some(1000));
        assert_eq!(vec!["mem 1000"], e.calls());
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!(deltas, lock(&e.card.0).deltas);
        assert_eq!(Some((210, 2900)), e.locked());
        let s = Undervolt::load();
        assert!(s.on && s.pending && s.curve && s.confirmed);
        assert_eq!((Some((350, 2900)), Some(1000), 0), (s.in_force(), s.in_force_mem(), s.mem_mhz));
        // confirmed: the memory offset is part of the confirmed values
        e.confirm();
        assert_eq!(1000, Undervolt::load().mem_mhz);
        // a refused memory write: the old memory offset back, the curve and the lock untouched
        lock(&e.card.0).fail_mem = true;
        let l = Undervolt::apply_with_mem(350, 2900, Some(1200));
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        assert_eq!(vec!["set_mem 1200 failed"], e.calls()); // the driver still has +1000: nothing to put back
        assert_eq!((1000, deltas), (e.mem(), lock(&e.card.0).deltas.clone()));
        let s = Undervolt::load();
        assert!(!s.pending && s.on && s.mem_mhz == 1000);
    }

    /// 2.1.1-test6: a driver reset or a restart before the confirmation resets the memory offset with the undervolt
    /// (to the confirmed one or to 0).
    #[test]
    fn a_driver_reset_or_no_confirmation_resets_the_memory_too() {
        let _g = static_hooks();
        let e = Env::new("memtdr");
        // nothing confirmed: a driver reset puts the memory to 0 with the rest
        Undervolt::apply_with_mem(300, 2900, Some(800));
        e.calls();
        let l = Undervolt::on_tdr();
        assert_eq!(Sev::Warn, l[0].1);
        assert_eq!(vec!["offset 0", "mem 0", "unlock"], e.calls());
        assert_eq!(0, e.mem());
        // a confirmed +500, then +1200 (memory only) resets the driver: back to the confirmed +500
        Undervolt::apply_with_mem(250, 2900, Some(500));
        e.confirm();
        Undervolt::apply_with_mem(250, 2900, Some(1200));
        assert_eq!(1200, e.mem());
        e.calls();
        let l = Undervolt::on_tdr();
        assert!(l[0].0.contains("+250"), "{:?}", l);
        assert_eq!(vec!["lock 210-2900", "offset 250", "mem 500"], e.calls());
        let s = Undervolt::load();
        assert!(s.on && !s.pending && s.mem_mhz == 500);
        // the confirmed values themselves reset the driver: stock, memory 0
        Undervolt::on_tdr();
        assert_eq!(vec!["offset 0", "mem 0", "unlock"], e.calls());
        // not confirmed within 2 minutes and Windows restarted (a driver that kept the memory offset): 0 at start
        Undervolt::apply_with_mem(250, 2900, Some(900));
        e.reboot();
        lock(&e.card.0).mem_khz = 900_000;
        e.calls();
        let l = Undervolt::at_start();
        assert!(l[0].0.contains("unexpected restart"), "{:?}", l);
        assert_eq!(vec!["offset 0", "mem 0", "unlock"], e.calls());
        // the confirmed values are applied again at start with their memory offset
        Undervolt::apply_with_mem(250, 2900, Some(600));
        e.confirm();
        e.reboot();
        e.calls();
        Undervolt::at_start();
        assert_eq!(vec!["lock 210-2900", "offset 250", "mem 600"], e.calls());
        // Reset to stock / Undo: memory 0 too
        Undervolt::put_back();
        assert_eq!(vec!["offset 0", "mem 0", "unlock"], e.calls());
    }

    /// 2.1.1-test6: the memory offset stays inside the range the driver reports and NvOc's cap.
    #[test]
    fn the_memory_offset_is_clamped_to_the_reported_range() {
        let _g = static_hooks();
        let e = Env::new("memclamp");
        // the driver allows +2000: NvOc's cap +1500; below: never under -300; 25 MHz steps
        let r = Undervolt::mem_range(&mem_entry(0, 0));
        assert_eq!((-300, 1500, 25), (r.min, r.max, r.step));
        // a driver that allows only +1000
        lock(&e.card.0).mem_max_khz = 1_000_000;
        assert_eq!(1000, Undervolt::mem_range(&mem_entry(0, 1_000_000)).max);
        Undervolt::apply_with_mem(300, 2900, Some(5000));
        assert_eq!(vec!["lock 210-2900", "offset 300", "mem 1000"], e.calls());
        Undervolt::apply_with_mem(300, 2900, Some(-900));
        assert_eq!(vec!["mem -300"], e.calls());
        Undervolt::apply_with_mem(300, 2900, Some(1013));
        assert_eq!(vec!["mem 1000"], e.calls()); // snapped onto the 25 MHz grid inside the range
        // a memory clock the driver does not let us change: never written
        lock(&e.card.0).mem_locked = true;
        Undervolt::apply_with_mem(300, 2850, Some(500));
        assert_eq!(vec!["lock 210-2850", "offset 300"], e.calls());
        // a hand-edited state file is cut to the cap
        std::fs::write(e.dir.join("gpu-undervolt.json"), r#"{"On":true,"Confirmed":true,"OffsetMhz":200,"LimitMhz":2900,"MemMhz":9000,"PendingMemMhz":-5000}"#).unwrap();
        let s = Undervolt::load();
        assert_eq!((1500, -300), (s.mem_mhz, s.pending_mem_mhz));
    }

    /// 2.1.1-test6: a driver that forgets the point deltas with a memory write gets them back; a refused memory write
    /// after new core values rolls the curve back too.
    #[test]
    fn the_curve_survives_a_memory_write() {
        let _g = static_hooks();
        let e = Env::new("memcurve");
        curve_card(&e);
        Undervolt::confirm_card();
        Undervolt::apply(350, 2900);
        e.confirm();
        let deltas = lock(&e.card.0).deltas.clone();
        e.calls();
        lock(&e.card.0).mem_drops_curve = true;
        Undervolt::apply_with_mem(350, 2900, Some(500));
        assert_eq!(vec!["mem 500", "curve -670..350"], e.calls());
        assert_eq!(deltas, lock(&e.card.0).deltas);
        e.confirm();
        lock(&e.card.0).fail_mem = true;
        let l = Undervolt::apply_with_mem(300, 2850, Some(750));
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        assert_eq!((500, Some((210, 2900))), (e.mem(), e.locked()));
        assert_eq!(deltas, lock(&e.card.0).deltas);
        assert_eq!((Some((350, 2900)), Some(500), false), { let s = Undervolt::load(); (s.in_force(), s.in_force_mem(), s.pending) });
    }

    /// 2.1.1-test6: an offset of another tool off the 25 MHz grid is kept exactly, and a state file of test5 (no memory
    /// value) never zeroes the memory offset of a start profile.
    #[test]
    fn a_memory_offset_set_elsewhere_is_left_alone() {
        let _g = static_hooks();
        let e = Env::new("memelse");
        lock(&e.card.0).mem_khz = 1_010_000;
        Undervolt::apply_with_mem(300, 2900, Some(1000)); // the slider shows 1010 as 1000
        assert_eq!(vec!["lock 210-2900", "offset 300"], e.calls());
        Undervolt::off();
        assert_eq!(1010, e.mem());
        std::fs::write(e.dir.join("gpu-undervolt.json"), r#"{"On":true,"Confirmed":true,"OffsetMhz":300,"LimitMhz":2900}"#).unwrap();
        e.reboot();
        lock(&e.card.0).mem_khz = 800_000; // the start profile
        e.calls();
        Undervolt::at_start();
        assert_eq!(vec!["lock 210-2900", "offset 300"], e.calls());
        assert_eq!(None, Undervolt::load().in_force_mem());
        // the first Apply takes it over as the offset before the mode
        Undervolt::apply_with_mem(300, 2900, Some(1000));
        assert_eq!(vec!["mem 1000"], e.calls());
        Undervolt::off();
        assert_eq!(800, e.mem());
    }

    fn same_state(e: &Env) -> (i32, Option<(u32, u32)>) {
        (e.offset(), e.locked())
    }

    /// 2.1.1-test7: one failed start (the driver was not ready) does not switch a confirmed undervolt off: it is named,
    /// tried once more and at the next start.
    #[test]
    fn a_failed_start_keeps_the_mode_on_and_the_next_one_applies() {
        let _g = static_hooks();
        let e = Env::new("failstart");
        Undervolt::apply(250, 2900);
        e.confirm();
        e.reboot();
        lock(&e.card.0).no_nvml = true;
        let l = Undervolt::at_start();
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        let s = Undervolt::load();
        assert!(s.on && s.confirmed && s.not_in_force && s.in_force().is_none());
        assert!(s.skipped_text().unwrap().contains("nvml.dll not found"), "{:?}", s.skipped_text());
        assert_eq!(0, e.offset());
        // an event of the driver now says nothing about values that are not there
        assert!(Undervolt::on_tdr().is_empty() && Undervolt::load().on);
        // the retry a minute later
        lock(&e.card.0).no_nvml = false;
        assert!(Undervolt::retry_start(Undervolt::generation() - 1).is_empty());
        assert_eq!(Sev::Info, Undervolt::retry_start(Undervolt::generation())[0].1);
        assert_eq!((250, Some((210, 2900))), same_state(&e));
        assert_eq!(None, Undervolt::load().skipped_text());
        // and without it the next start
        e.reboot();
        lock(&e.card.0).no_nvml = true;
        Undervolt::at_start();
        e.reboot();
        lock(&e.card.0).no_nvml = false;
        assert_eq!(Sev::Info, Undervolt::at_start()[0].1);
        assert_eq!((250, Some((210, 2900))), same_state(&e));
    }

    /// 2.1.1-test7: an event log that cannot be read proves nothing: nothing is applied, the mode stays on.
    #[test]
    fn an_unreadable_event_log_applies_nothing_and_keeps_the_mode() {
        let _g = static_hooks();
        let e = Env::new("nolog");
        Undervolt::apply(250, 2900);
        tdr::SINCE_HOOK.set(Some(Arc::new(|_, _| Err("error 5".into()))));
        assert!(e.confirm().is_empty() && Undervolt::load().pending); // asked again later
        tdr::SINCE_HOOK.set(Some(Arc::new(|_, _| Ok(false))));
        e.confirm();
        e.reboot();
        tdr::SINCE_HOOK.set(Some(Arc::new(|_, _| Err("error 5".into()))));
        e.calls();
        Undervolt::at_start();
        assert!(!e.calls().iter().any(|c| c.starts_with("lock")));
        let s = Undervolt::load();
        assert!(s.on && s.not_in_force && s.skipped_text().unwrap().contains("error 5"), "{:?}", s);
        tdr::SINCE_HOOK.set(Some(Arc::new(|_, _| Ok(false))));
        e.reboot();
        assert_eq!(Sev::Info, Undervolt::at_start()[0].1);
    }

    /// 2.1.1-test7: an error of an application (nvlddmkm 13, 109) keeps a confirmed value and stops one being tried.
    #[test]
    fn an_application_error_never_switches_a_confirmed_value_off() {
        let _g = static_hooks();
        let e = Env::new("apperr");
        Undervolt::apply(250, 2900);
        e.confirm();
        e.calls();
        let l = Undervolt::on_event(tdr::Kind::Error);
        assert_eq!((1, Sev::Warn), (l.len(), l[0].1));
        assert!(e.calls().is_empty() && Undervolt::load().on);
        Undervolt::apply(450, 2900);
        assert!(Undervolt::on_event(tdr::Kind::Error)[0].0.contains("+250"));
        assert_eq!(250, e.offset());
        // a real reset with the confirmed value: stock, with the reason kept for the window
        Undervolt::on_event(tdr::Kind::Reset);
        let s = Undervolt::load();
        assert!(!s.on && s.confirmed && s.skipped_text().unwrap().contains("driver was reset"));
        // the button: the confirmed values again, tried like new ones
        assert_eq!(Sev::Info, Undervolt::reapply()[0].1);
        let s = Undervolt::load();
        assert!(s.on && s.pending && s.skipped_text().is_none());
        assert_eq!((250, Some((210, 2900))), same_state(&e));
    }

    /// 2.1.1-test7: after a crash the reason is kept; switching the mode off by hand clears it.
    #[test]
    fn the_reason_is_kept_for_the_window() {
        let _g = static_hooks();
        let e = Env::new("why");
        Undervolt::apply(250, 2900);
        e.confirm();
        e.reboot();
        e.crash.store(true, Ordering::SeqCst);
        Undervolt::at_start();
        let s = Undervolt::load();
        assert!(s.skipped_text().unwrap().contains("unexpectedly") && s.skipped_utc != DateTime::MIN);
        Undervolt::reapply();
        Undervolt::off();
        assert_eq!(None, Undervolt::load().skipped_text());
    }

    /// 2.1.1-test7 (Fast Startup: the uptime goes on over a shutdown, the driver starts anew): a value that is not on the
    /// card is never confirmed, neither at the start nor when its 2 minutes are over.
    #[test]
    fn a_value_that_is_not_on_the_card_is_never_confirmed() {
        let _g = static_hooks();
        let e = Env::new("faststart");
        let shutdown = |e: &Env| {
            let mut c = lock(&e.card.0);
            c.offset_khz = 0;
            c.lock = None;
        };
        Undervolt::apply(450, 2900);
        shutdown(&e);
        let l = e.confirm();
        assert_eq!(Sev::Warn, l[0].1, "{:?}", l);
        let s = Undervolt::load();
        assert!(!s.confirmed && !s.on && !s.pending && s.skipped_text().is_some(), "{:?}", s);
        // the same boot time at the next start of Toolbox
        Undervolt::apply(450, 2900);
        shutdown(&e);
        assert!(Undervolt::at_start()[0].0.contains("was reset"));
        assert!(!Undervolt::load().pending && !Undervolt::load().confirmed);
    }

    /// 2.1.1-test7: "in force" is what the card says: a restarted driver is seen in the window and by `check_card`, and
    /// a restart by this program writes the values again.
    #[test]
    fn a_card_at_stock_is_seen_and_written_again_after_our_own_restart() {
        let _g = static_hooks();
        let e = Env::new("lost");
        curve_card(&e);
        Undervolt::confirm_card();
        Undervolt::apply_with_mem(350, 2900, Some(500));
        e.confirm();
        let view = || Undervolt::view("nvidia", &Undervolt::load()).on_card;
        assert_eq!(Some(true), view());
        assert!(Undervolt::check_card().is_empty());
        let restart = || {
            let mut c = lock(&e.card.0);
            c.offset_khz = 0;
            c.mem_khz = 0;
            c.lock = None;
            c.deltas = vec![0; 100];
        };
        let set = lock(&e.card.0).deltas.clone();
        restart();
        assert_eq!(Some(false), view());
        assert_eq!(Sev::Warn, Undervolt::check_card()[0].1);
        assert!(Undervolt::load().on);
        // the Interrupts tool restarted the card
        e.calls();
        let l = Undervolt::after_card_restart();
        assert_eq!(Sev::Info, l[0].1, "{:?}", l);
        assert_eq!((500, Some((210, 2900)), set), (e.mem(), e.locked(), lock(&e.card.0).deltas.clone()));
        assert_eq!(Some(true), view());
        assert!(Undervolt::after_card_restart().is_empty()); // everything is there
        // a point another tool moved
        lock(&e.card.0).deltas[50] += 60_000;
        assert_eq!(Some(false), view());
        // the mode off: nothing is meant to be there, nothing is written after a restart
        Undervolt::off();
        assert_eq!(None, view());
        restart();
        e.calls();
        assert!(Undervolt::after_card_restart().is_empty() && e.calls().is_empty());
    }

    /// A state file of test6 has no written deltas: the points below the limit carry the offset itself.
    #[test]
    fn a_state_of_test6_is_compared_by_its_offset() {
        let _g = static_hooks();
        let e = Env::new("olddeltas");
        curve_card(&e);
        Undervolt::confirm_card();
        Undervolt::apply(350, 2900);
        let mut s = Undervolt::load();
        s.deltas.clear();
        assert_eq!(Some(true), Undervolt::view("nvidia", &s).on_card);
        lock(&e.card.0).deltas = vec![0; 100];
        assert_eq!(Some(false), Undervolt::view("nvidia", &s).on_card);
    }

    /// 2.1.1-test7: a lock or a curve the driver refused to take back is remembered: Reset to stock tries again although
    /// the mode is off, and the next Apply does not take the changed curve for the original.
    #[test]
    fn what_the_driver_kept_is_taken_back_later() {
        let _g = static_hooks();
        let e = Env::new("left");
        curve_card(&e);
        lock(&e.card.0).deltas[5] = 15_000;
        let before = lock(&e.card.0).deltas.clone();
        Undervolt::confirm_card();
        Undervolt::apply(350, 2900);
        lock(&e.card.0).fail_unlock = true;
        lock(&e.card.0).bad_readback = true;
        Undervolt::off();
        let s = Undervolt::load();
        assert!(!s.on && s.lock_left && s.curve && Undervolt::left_on_card());
        lock(&e.card.0).fail_unlock = false;
        Undervolt::apply(300, 2900);
        assert_eq!(before, Undervolt::load().orig_deltas);
        // the lock is refused at a later Apply: the old one is removed, or remembered
        lock(&e.card.0).fail_lock = true;
        lock(&e.card.0).fail_unlock = true;
        Undervolt::apply(320, 2800);
        assert!(Undervolt::load().no_lock && Undervolt::load().lock_left);
        lock(&e.card.0).fail_unlock = false;
        Undervolt::off();
        assert_eq!((None, false), (e.locked(), Undervolt::left_on_card()));
        assert_eq!(before, lock(&e.card.0).deltas);
        // put_back with the mode off and a lock left
        lock(&e.card.0).fail_lock = false;
        Undervolt::apply(350, 2900);
        lock(&e.card.0).fail_unlock = true;
        Undervolt::off();
        lock(&e.card.0).fail_unlock = false;
        assert!(!Undervolt::put_back().is_empty());
        assert_eq!((None, false), (e.locked(), Undervolt::left_on_card()));
    }

    /// 2.1.1-test7: a state file that cannot be read holds the original curve: nothing is written over it.
    #[test]
    fn an_unreadable_state_file_is_never_overwritten() {
        let _g = static_hooks();
        let e = Env::new("badfile");
        std::fs::create_dir_all(&e.dir).unwrap();
        std::fs::write(e.dir.join("gpu-undervolt.json"), "{ broken").unwrap();
        let l = Undervolt::apply(300, 2900);
        assert_eq!(Sev::Warn, l[0].1);
        assert!(e.calls().is_empty());
        assert_eq!(Sev::Warn, Undervolt::at_start()[0].1);
        assert_eq!("{ broken", std::fs::read_to_string(e.dir.join("gpu-undervolt.json")).unwrap());
        assert!(Undervolt::left_on_card()); // the factory reset keeps the file
    }
}
