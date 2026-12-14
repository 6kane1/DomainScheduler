//! DevicesPage.cs, GpuPage.cs, DriversPage.cs and PowerPage.cs.

use super::{b, did, hex, i, s, task};
use crate::base::app_log::{AppLog, Sev};
use crate::base::ci;
use crate::base::fmt::{int, Culture};
use crate::base::flags::Flags;
use crate::base::hooks::lock;
use crate::base::l::L;
use crate::base::model::{IrqConfig, PciDevice};
use crate::base::settings::Settings;
use crate::base::time::DateTime;
use crate::etw::rx::Rx;
use crate::ffi::hardware::{self, Facts};
use crate::ffi::{app, hub, win};
use crate::gpu::nvml::NvmlClocks;
use crate::gpu::undervolt::{Lines, Undervolt};
use crate::gpu::{AmdOc, AmdState, GpuOc, GpuOcLogic, GpuProfile, GpuProfiles, GpuRange, NvClock, NvOc};
use crate::lf;
use crate::native::sys_exe::SysExe;
use crate::system::{deps, Devices};
use crate::topo::{GameMask, Masks, TopoBuilder};
use serde_json::{json, Value};
use std::sync::Mutex;

// ---- devices (DevicesPage.cs) ------------------------------------------------------------------------------------

struct DevPage {
    rows: Vec<(PciDevice, IrqConfig)>,
    pins: Vec<(String, u64)>,
}

static DEV: Mutex<DevPage> = Mutex::new(DevPage { rows: Vec::new(), pins: Vec::new() });

/// Writing and putting back restart the device: the graphics card or the mouse's controller would go away under a game.
fn no_game() -> Result<(), &'static str> {
    if deps::game_running() { Err(L::t("Not while a game runs: the change restarts the device. Close the game and select the device again.")) } else { Ok(()) }
}

/// "Put all back". {} = everything is back; {"ok": false, "error"} = refused, or not everything went back (the text says
/// what is left; the backup keeps it and the next start tries again).
pub fn devices_restore_now(from: &str) -> Value {
    if let Err(e) = no_game() {
        return json!({"ok": false, "error": e});
    }
    let err = Devices::revert_all();
    GameMask::invalidate_irq();
    card_restart_note();
    match err {
        None => {
            did(if from == "device" { L::t("Device policies restored from the backup") } else { L::t("Device policies restored from the backup; restart Windows") }, Sev::Info);
            json!({})
        }
        Some(e) => {
            let text = lf!("Not everything was put back: {0}. The backup keeps what is left; it is tried again at the next start of Toolbox.", e);
            did(&text, Sev::Error);
            json!({"ok": false, "error": text})
        }
    }
}

/// An overclock profile lives in the driver: a restart of the card put it back to stock (the undervolt mode writes
/// itself again, see `Undervolt::after_card_restart`).
fn card_restart_note() {
    if Devices::take_card_restarted() && !Undervolt::load().on && !Settings::get("GpuOcAppliedUtc").is_empty() {
        did(L::t("The graphics card was restarted: its overclock values are back to stock until you apply them again"), Sev::Warn);
    }
}

fn devices_restore(from: String) -> u64 {
    task(move || devices_restore_now(&from))
}

fn devices_list() -> u64 {
    task(|| {
        let mut list: Vec<(PciDevice, IrqConfig)> = Devices::list().into_iter().map(|d| {
            let c = Devices::read_irq(&d.pdo);
            (d, c)
        }).collect();
        list.sort_by(|a, b| ci::upper(&a.0.name).cmp(&ci::upper(&b.0.name)));
        let pins: Vec<(String, u64)> = list.iter().filter(|r| r.1.assign.unwrap_or(0) != 0).map(|r| (r.0.name.clone(), r.1.assign.unwrap_or(0))).collect();
        let rows: Vec<Value> = list
            .iter()
            .map(|(d, c)| {
                let a = c.assign.unwrap_or(0);
                json!({"storage": Devices::is_storage(Some(d)), "name": d.name, "msi": c.msi, "pinned": if a != 0 { Masks::ranges(a) } else { String::new() }, "assign": hex(a)})
            })
            .collect();
        let mut g = lock(&DEV);
        g.rows = list;
        g.pins = pins;
        // "warn": the pin of the graphics card is gone (only named; the user writes it again or not)
        json!({"rows": rows, "warn": Devices::pin_warning().unwrap_or_default()})
    })
}

fn fmt_g(t: DateTime) -> String {
    t.to_local().format("g", &Culture::current())
}

fn device_facts(index: usize) -> u64 {
    let (row, pins) = {
        let g = lock(&DEV);
        (g.rows.get(index).cloned(), g.pins.clone())
    };
    let Some((dev, cfg)) = row else { return 0 };
    task(move || {
        let f = Devices::facts(&dev, Some(&pins));
        let topo = TopoBuilder::live();
        let others = f.others.iter().fold(0u64, |a, p| a | p.1);
        let game = deps::game_running();
        let (write, note) = if !Flags::open("devices-write") {
            (1, L::t("Writing device policies is switched off (feature flag devices-write)."))
        } else if game {
            (2, L::t("Not while a game runs: the change restarts the device. Close the game and select the device again."))
        } else if Devices::is_storage(Some(&dev)) {
            (3, L::t("Storage controllers are never changed: a wrong value there can stop Windows from starting"))
        } else if !cfg.msi {
            (4, L::t("Skipped: the device does not use MSI, a pin would not work reliably."))
        } else {
            (0, "")
        };
        let mut lp_options = vec![json!({"key": "", "label": L::t("no pin")})];
        if let Some(t) = &topo {
            let mut sets: Vec<_> = t.sets.iter().filter(|s| s.group == 0).collect();
            sets.sort_by_key(|s| s.lp);
            for s in sets {
                lp_options.push(json!({"key": s.lp.to_string(), "label": lf!("Processor {0}", s.lp as i32)}));
            }
        }
        json!({
            "index": index, "name": dev.name, "driver": f.driver_file, "location": dev.location,
            "boot": if f.boot == DateTime::MIN { String::new() } else { fmt_g(f.boot) },
            "restarted": if f.restarted == DateTime::MIN { L::t("never").to_string() } else { fmt_g(f.restarted) },
            "resources": f.resources.iter().map(|r| lf!("Vector {0} · affinity {1} · group {2} · {3} · {4}", r.vector, hex(r.affinity), r.group as i32, if r.message { "MSI" } else { L::t("line") }, format!("{:?}", r.kind))).collect::<Vec<_>>(),
            "mine": hex(cfg.assign.unwrap_or(0)), "others": hex(others), "topo_ok": topo.is_some(),
            "write": write, "write_note": note, "lp_options": lp_options,
        })
    })
}

/// The share text of one driver's interrupt work per processor: "87% on 14, 13% on 2" (the top three).
pub fn irq_share_text(ms: &[f64; 64]) -> String {
    let total: f64 = ms.iter().sum();
    if total <= 0.0 {
        return String::new();
    }
    let mut v: Vec<(usize, f64)> = ms.iter().enumerate().filter(|(_, m)| **m > 0.0).map(|(i, m)| (i, *m / total * 100.0)).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.iter().take(3).filter(|(_, p)| p.round() >= 1.0).map(|(i, p)| lf!("{0}% on {1}", p.round() as i32, *i as i32)).collect::<Vec<_>>().join(", ")
}

/// The 5 second check of the Interrupts tool: on which processors the device's driver ran its interrupt work.
/// Read only: nothing is written. {"ok", "text", "error"}.
fn irq_check(index: usize) -> u64 {
    let Some((dev, _)) = lock(&DEV).rows.get(index).cloned() else { return 0 };
    let Some(h) = app::hub() else { return 0 };
    task(move || {
        let file = Devices::facts(&dev, None).driver_file;
        let stem = file.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        if stem.is_empty() {
            return json!({"ok": false, "error": L::t("The driver of this device is not known")});
        }
        h.irq_hold.store(true, std::sync::atomic::Ordering::SeqCst);
        let started_here = !h.irq.available();
        if started_here && !h.irq.start() {
            h.irq_hold.store(false, std::sync::atomic::Ordering::SeqCst);
            return json!({"ok": false, "error": lf!("The measurement could not start: {0}", h.irq.error())});
        }
        h.irq.probe_begin();
        std::thread::sleep(std::time::Duration::from_secs(5));
        let got = h.irq.probe_end();
        if started_here {
            h.irq.pause();
        }
        h.irq_hold.store(false, std::sync::atomic::Ordering::SeqCst);
        let text = got.iter().find(|(d, _)| ci::eq(d, &stem)).map(|(_, ms)| irq_share_text(ms)).unwrap_or_default();
        json!({"ok": true, "text": if text.is_empty() { L::t("no interrupts in 5 seconds").to_string() } else { text }, "driver": stem})
    })
}

/// "Write" of the Interrupts tool: every chosen device in one go. Never while a game runs, never a storage
/// controller, never a device without MSI. {"ok", "written", "skipped", "error"}.
fn irq_write_all(a: &Value) -> u64 {
    let items: Vec<(usize, i32)> = a.get("items").and_then(|v| v.as_array()).map(|l| l.iter().filter_map(|x| Some((x.get("index")?.as_u64()? as usize, x.get("lp")?.as_i64()? as i32))).collect()).unwrap_or_default();
    let rows = lock(&DEV).rows.clone();
    task(move || {
        if let Err(e) = no_game() {
            return json!({"ok": false, "error": e});
        }
        let logical = TopoBuilder::live().map(|t| t.logical_count as i32).unwrap_or(0);
        let _ = Flags::set("devices-write", true);
        let (mut written, mut skipped) = (0, 0);
        let mut errors: Vec<String> = Vec::new();
        for (index, lp) in items {
            let Some((dev, cfg)) = rows.get(index) else { continue };
            if Devices::is_storage(Some(dev)) || !cfg.msi || lp < 0 || lp >= logical.min(64) {
                skipped += 1;
                continue;
            }
            let w = IrqConfig { msi: cfg.msi, msg_limit: cfg.msg_limit, priority: cfg.priority, assign: Some(1u64 << lp) };
            match Devices::write(Some(dev), &w) {
                None => {
                    written += 1;
                    did(lf!("{0}: policy written, read back, device restarted", &dev.name), Sev::Info);
                }
                Some(e) => {
                    did(lf!("{0}: {1}", &dev.name, &e), Sev::Error);
                    errors.push(format!("{}: {}", dev.name, e));
                }
            }
        }
        GameMask::invalidate_irq();
        card_restart_note();
        json!({"ok": errors.is_empty(), "written": written, "skipped": skipped, "error": errors.join("; ")})
    })
}

// ---- gpu (GpuPage.cs) ------------------------------------------------------------------------------------------

struct GpuPage {
    loaded: bool,
    vendor: String,
    amd: Option<AmdState>,
    clocks: Option<Vec<NvClock>>,
    has_volt: bool,
    core: i32,
    mem: i32,
    volt: i32,
    power: i32,
    volt_mv: i32,
    core_range: GpuRange,
    mem_range: GpuRange,
    power_range: GpuRange,
    volt_mv_range: GpuRange,
    store: GpuProfiles,
    selected: String,
    facts: Option<Facts>,
    /// 2.1.1-test2, the undervolt mode: why it is not offered (None: it is), on, the limit in the field, the card's
    /// clock range (NVML).
    uv_why: Option<String>,
    uv_on: bool,
    uv_limit: i32,
    uv_clocks: Option<NvmlClocks>,
    /// 2.1.1-test3: the V/F point interface: Ok(points) or why it is not used.
    uv_curve: Result<usize, String>,
    /// 2.1.1-test4: the offset the undervolt mode has in force (the slider and its "applied" mark show it).
    uv_offset: Option<i32>,
    /// 2.1.1-test7: the values of the mode were read back from the card (None: nothing in force, or not readable).
    uv_on_card: Option<bool>,
}

static GPU: Mutex<Option<GpuPage>> = Mutex::new(None);

fn signed(v: i32) -> String {
    int(v as i64, "+0;-0;0", &Culture::invariant())
}

fn mhz(v: i32) -> String {
    format!("{} {}", signed(v), L::t("MHz"))
}

fn mv(v: i32) -> String {
    format!("{} {}", signed(v), L::t("mV"))
}

/// Milliwatts as watts with one decimal, in the number format of Windows like every other number of the window.
fn watts(mw: u32, c: &Culture) -> String {
    format!("{} {}", crate::base::fmt::num(mw as f64 / 1000.0, "0.0", c), L::t("W"))
}

impl GpuPage {
    fn new() -> GpuPage {
        GpuPage {
            loaded: false,
            vendor: String::new(),
            amd: None,
            clocks: None,
            has_volt: false,
            core: 0,
            mem: 0,
            volt: 0,
            power: 0,
            volt_mv: 0,
            core_range: GpuOcLogic::CORE_FALLBACK,
            mem_range: GpuOcLogic::MEM_FALLBACK,
            power_range: GpuRange::new(0, 0, 1),
            volt_mv_range: GpuRange::new(0, 0, 5),
            store: GpuProfiles::new(),
            selected: String::new(),
            facts: None,
            uv_why: None,
            uv_on: false,
            uv_limit: 0,
            uv_clocks: None,
            uv_curve: Err(String::new()),
            uv_offset: None,
            uv_on_card: None,
        }
    }
    fn amd(&self) -> bool {
        self.vendor == GpuOc::AMD
    }
    fn oc_error(&self) -> String {
        GpuOc::error(&self.vendor)
    }
    fn clock(&self, domain: i32) -> Option<&NvClock> {
        self.clocks.as_ref().and_then(|c| c.iter().find(|x| x.domain == domain))
    }
    /// Saves the profile file; false (with a log line) when it cannot be written.
    fn save_store(&self) -> bool {
        match self.store.save(None) {
            Ok(()) => true,
            Err(e) => {
                did(lf!("GPU profiles were not saved: {0}", e), Sev::Warn);
                false
            }
        }
    }
    /// Fills the sliders with a profile, cut to what this card allows. True when a value had to be cut.
    fn load(&mut self, p: &GpuProfile) -> bool {
        self.core = self.core_range.snap(p.core_mhz as f64);
        self.mem = self.mem_range.snap(p.mem_mhz as f64);
        self.volt = if self.has_volt { GpuOcLogic::VOLT.snap(p.volt_pct as f64) } else { 0 };
        let amd = self.amd();
        self.power = if amd { self.power_range.snap(p.power_pct as f64) } else { 0 };
        self.volt_mv = if amd { self.volt_mv_range.snap(p.volt_mv as f64) } else { 0 };
        let cut = self.core != p.core_mhz || self.mem != p.mem_mhz;
        // Values this maker's card does not have count as cut: NVIDIA has no power limit here, AMD no voltage boost.
        if amd {
            cut || self.power != p.power_pct || self.volt_mv != p.volt_mv || p.volt_pct != 0
        } else {
            cut || (self.has_volt && self.volt != p.volt_pct) || p.power_pct != 0 || p.volt_mv != 0
        }
    }
}

/// Whose overclocking the page offers: NVIDIA when an NVIDIA card with its driver is there, else AMD.
fn vendor_of(f: Option<&Facts>) -> String {
    let Some(f) = f else { return String::new() };
    if f.gpus.iter().any(|g| g.vendor == "nvidia" && !g.basic) {
        return GpuOc::NVIDIA.into();
    }
    if f.gpus.iter().any(|g| g.vendor == "amd" && !g.basic) {
        return GpuOc::AMD.into();
    }
    String::new()
}

/// Shown(): the hardware, the profiles and the driver's values, read again.
fn gpu_read_now() -> Value {
    let facts = hardware::detect();
    let vendor = vendor_of(Some(&facts));
    let store = hub::gpu_profiles_load();
    let (mut clocks, mut volt, mut amd) = (None, None, None);
    if Flags::open("gpu-oc") && vendor == GpuOc::NVIDIA {
        clocks = NvOc::read();
        volt = NvOc::get_voltage();
    } else if Flags::open("gpu-oc") && vendor == GpuOc::AMD {
        amd = AmdOc::read();
        clocks = amd.as_ref().map(AmdOc::clocks);
    }
    let mut g = lock(&GPU);
    let p = g.get_or_insert_with(GpuPage::new);
    p.store = store;
    p.vendor = vendor;
    p.amd = amd;
    p.facts = Some(facts);
    p.clocks = clocks;
    p.core_range = GpuOcLogic::core_range(p.clock(0));
    p.mem_range = GpuOcLogic::mem_range(p.clock(4));
    // 2.1.1-test2: the undervolt mode (NVIDIA): on = the core slider runs 0..+500 and Apply writes offset + clock lock.
    p.uv_on = false;
    p.uv_offset = None;
    p.uv_clocks = None;
    p.uv_why = None;
    p.uv_on_card = None;
    let mut uv_want = None; // the mode is on but its values are not on the card: the sliders still offer them
    if p.vendor == GpuOc::NVIDIA && p.clocks.is_some() && Flags::open("gpu-oc") {
        let st = Undervolt::load();
        let view = Undervolt::view(&p.vendor, &st);
        p.uv_why = view.why;
        if p.uv_why.is_none() {
            p.uv_clocks = view.clocks;
            p.uv_curve = view.curve;
            p.uv_on_card = view.on_card;
            p.uv_on = st.on;
            p.uv_offset = st.in_force().filter(|_| p.uv_on_card != Some(false)).map(|(o, _)| o);
            if p.uv_on && p.uv_offset.is_none() {
                uv_want = st.in_force().map(|(o, _)| (o, st.in_force_mem())).or(st.confirmed.then_some((st.offset_mhz, st.mem_set.then_some(st.mem_mhz))));
            }
            if let Some(k) = &p.uv_clocks {
                p.uv_limit = match st.in_force() {
                    Some((_, lim)) => Undervolt::clamp_limit(lim, k),
                    None => Undervolt::prefill(&st, k),
                };
            }
            if p.uv_on {
                if let Some(c) = p.clock(0) {
                    p.core_range = Undervolt::offset_range(c);
                }
            }
        }
    }
    // The sliders start at what the driver reports now (read back, not what was asked for). 2.1.1-test4: in undervolt
    // mode the offset in force is the mode's own (with the curve the global offset is 0: the slider jumped back to 0).
    p.core = p.uv_offset.or(uv_want.map(|w| w.0)).unwrap_or_else(|| p.clock(0).map(|c| c.delta_khz).unwrap_or(0) / 1000);
    p.mem = uv_want.and_then(|w| w.1).unwrap_or_else(|| p.clock(4).map(|c| c.delta_khz).unwrap_or(0) / 1000);
    p.volt = volt.unwrap_or(0);
    p.has_volt = volt.is_some();
    // AMD: the power limit and the voltage as offsets from the driver's stock values.
    p.power_range = GpuOcLogic::power_range(p.amd.as_ref().map(|a| &a.power));
    p.volt_mv_range = GpuOcLogic::volt_mv_range(p.amd.as_ref().map(|a| &a.volt));
    p.power = p.amd.as_ref().filter(|a| a.power.editable).map(|a| a.power.offset()).unwrap_or(0);
    p.volt_mv = p.amd.as_ref().filter(|a| a.volt.editable).map(|a| a.volt.offset().min(0)).unwrap_or(0);
    p.loaded = true;
    // SliderRow snaps the values to the ranges when it is built.
    p.core = p.core_range.snap(p.core as f64);
    p.mem = p.mem_range.snap(p.mem as f64);
    p.volt = GpuOcLogic::VOLT.snap(p.volt as f64);
    p.power = p.power_range.snap(p.power as f64);
    p.volt_mv = p.volt_mv_range.snap(p.volt_mv as f64);
    gpu_view(p)
}

fn tile(caption: &str, value: String, unit: Option<&str>, sub: String, temp: bool) -> Value {
    json!({"caption": caption, "value": value, "unit": unit, "sub": sub, "temp": temp})
}

/// A slider of SliderRow: the value text, the span, the scale ends and the zero mark.
fn slider(key: &str, label: &str, unit: &str, r: GpuRange, value: i32, hint: String) -> Value {
    let f = if r.max > r.min { ((0.0 - r.min as f64) / (r.max - r.min) as f64).clamp(0.0, 1.0) } else { 0.0 };
    let pct = unit == "%" || unit == "±%";
    json!({"slider": {
        "key": key, "label": label, "unit": if pct { "%" } else if unit == "mV" { L::t("mV") } else { L::t("MHz") },
        "min": r.min, "max": r.max, "step": r.step, "value": value, "value_text": value_text(unit, value),
        "span": format!("{}…{}", signed(r.min), signed(r.max)), "hint": hint,
        "lo": signed(r.min), "hi": if unit == "mV" { mv(r.max) } else { format!("{}{}", signed(r.max), if pct { " %" } else { "" }) },
        "zero": r.min < 0 && r.max > 0 && f > 0.08 && f < 0.92, "zero_at": f,
    }})
}

/// The value that is on the card now, for the mark on the slider's track (the slider itself may be moved further).
fn with_applied(mut v: Value, applied: i32) -> Value {
    if let Some(o) = v.get_mut("slider").and_then(|x| x.as_object_mut()) {
        o.insert("applied".into(), json!(applied));
    }
    v
}

fn value_text(unit: &str, v: i32) -> String {
    // "%": 0–100 (NVIDIA voltage boost); "±%": a signed percent offset (AMD power limit); "mV": AMD voltage offset.
    if unit == "%" { v.to_string() } else { signed(v) }
}

fn gpu_view(p: &GpuPage) -> Value {
    let flag = Flags::open("gpu-oc");
    let amd = p.amd();
    let err = p.oc_error();
    let gpus: Vec<Value> = p
        .facts
        .as_ref()
        .map(|f| {
            f.gpus
                .iter()
                .map(|g| {
                    json!({"name": g.name, "driver": if g.basic { L::t("the real driver is missing").to_string() } else { format!("{} · {}", g.version, g.date) },
                        "nv_link": g.vendor == "nvidia", "maker_url": hardware::gpu_link(&g.vendor)})
                })
                .collect()
        })
        .unwrap_or_default();
    let no_gpu = p.facts.as_ref().map(|f| f.gpus.is_empty()).unwrap_or(false);
    // tiles
    let mut tiles = Vec::new();
    if let (Some(_), true) = (&p.clocks, flag) {
        if let Some(c) = p.clock(0) {
            // 2.1.1-test3: the top of the (shifted) curve from the P-state table, not the clock the card runs now (the
            // owner read 3,785 MHz there as the real clock); the real one is in the Live block.
            tiles.push(tile(if amd { L::t("Core max") } else { L::t("Curve top") }, int(((c.base_khz + c.delta_khz) / 1000) as i64, "N0", &Culture::current()), Some(L::t("MHz")), lf!("stock {0} · offset {1}", c.base_khz / 1000, signed(c.delta_khz / 1000)), false));
        }
        if let Some(c) = p.clock(4) {
            tiles.push(tile(L::t("Memory"), int(((c.base_khz + c.delta_khz) / 1000) as i64, "N0", &Culture::current()), Some(L::t("MHz")), lf!("stock {0} · offset {1}", c.base_khz / 1000, signed(c.delta_khz / 1000)), false));
        }
        tiles.push(tile(L::t("Temperature"), "—".into(), None, L::t("read every second").into(), true));
        if amd {
            let pw = p.amd.as_ref().map(|a| a.power.editable).unwrap_or(false);
            let off = p.amd.as_ref().map(|a| a.power.offset()).unwrap_or(0);
            tiles.push(tile(L::t("Power limit"), if pw { signed(off) } else { "—".into() }, if pw { Some("%") } else { None }, if pw { L::t("offset from stock") } else { L::t("not offered") }.into(), false));
        } else {
            tiles.push(tile(L::t("Voltage boost"), if p.has_volt { p.volt.to_string() } else { "—".into() }, if p.has_volt { Some("%") } else { None }, if p.has_volt { L::t("of what the maker allows") } else { L::t("not offered") }.into(), false));
        }
    }
    // the overclocking panel
    let (oc, oc_text) = if !flag {
        (0, L::t("Closed. Open the feature flag \"GPU overclocking\" on the Settings page if you know what you are doing: wrong values make the card unstable, and extra voltage shortens its life.").to_string())
    } else if p.vendor.is_empty() {
        (1, L::t("Available for NVIDIA cards with the NVIDIA driver and for AMD Radeon cards with the AMD driver installed. Intel cards are not supported yet.").to_string())
    } else if p.clocks.is_none() {
        // Nothing is offered and nothing is written: the driver's own answer says why (no ADL, no overdrive, odd table…).
        (2, if !err.is_empty() { err.clone() } else { L::t("The driver did not report its clocks.").to_string() })
    } else {
        (3, String::new())
    };
    let mut items = Vec::new();
    let (mut skipped, mut amd_note, mut now_text) = (String::new(), String::new(), String::new());
    if oc == 3 {
        let c0 = p.clock(0).cloned();
        let c4 = p.clock(4).cloned();
        if !p.store.skipped.is_empty() {
            skipped = lf!("Profile \"{0}\" was NOT applied at start ({1}): Windows crashed after it was set (a blue screen or a sudden power-off). Lower the values, apply them by hand and mark the profile for the start again.", &p.store.skipped, fmt_g(p.store.skipped_utc));
        }
        if let (true, Some(a)) = (amd, &p.amd) {
            amd_note = lf!("AMD Radeon ({0}): the offsets count from the card's stock maximum clocks that the driver reports; on older cards only the top performance state is raised, the lower states and the voltages stay as they are.", a.kind());
        }
        let dc = c0.as_ref().map(|c| c.delta_khz).unwrap_or(0) / 1000;
        let dm = c4.as_ref().map(|c| c.delta_khz).unwrap_or(0) / 1000;
        now_text = if let (true, Some(a)) = (amd, &p.amd) {
            lf!("In force now (read from the driver): core {0} · memory {1} · power limit {2} · voltage offset {3}", mhz(dc), mhz(dm),
                if a.power.editable { format!("{} %", signed(a.power.offset())) } else { "—".into() },
                if a.volt.editable { mv(a.volt.offset()) } else { "—".into() })
        } else {
            lf!("In force now (read from the driver): core {0} · memory {1} · voltage boost {2}", mhz(dc), mhz(dm), if p.has_volt { format!("{} %", p.volt) } else { "—".into() })
        };
        // 2.1.1-test4: in undervolt mode the slider is there also when only the curve can be written
        match c0.as_ref().filter(|c| c.editable || p.uv_on) {
            Some(c) if p.uv_on => items.push(with_applied(slider("core", L::t("Core clock offset"), "MHz", p.core_range, p.core, lf!("undervolt mode: {0}…{1} MHz · the higher the offset, the lower the voltage at the clock limit", p.core_range.min, p.core_range.max)), p.uv_offset.unwrap_or(c.delta_khz / 1000))),
            Some(c) => items.push(with_applied(slider("core", L::t("Core clock offset"), "MHz", p.core_range, p.core, lf!("stock {0} MHz · allowed {1}…{2} MHz · step {3} MHz", c.base_khz / 1000, p.core_range.min, p.core_range.max, p.core_range.step)), (c.delta_khz / 1000) as i32)),
            None => items.push(json!({"note": L::t("The driver does not allow changing the core clock on this card.")})),
        }
        if p.uv_on {
            items.push(json!({"note": L::t("In undervolt mode the core offset, the clock limit and the memory offset are written: the voltage boost stays as it is.")}));
        }
        // 2.1.1-test6: the memory slider stays in undervolt mode (the same range; written and confirmed with the curve)
        match c4.as_ref().filter(|c| c.editable) {
            Some(c) => {
                let hint = lf!("stock {0} MHz · allowed {1}…{2} MHz · step {3} MHz · a higher memory clock may give no FPS gain: measure before and after", c.base_khz / 1000, p.mem_range.min, p.mem_range.max, p.mem_range.step);
                let mut v = with_applied(slider("mem", L::t("Memory clock offset"), "MHz", p.mem_range, p.mem, hint), (c.delta_khz / 1000) as i32);
                if let Some(o) = v.get_mut("slider").and_then(|x| x.as_object_mut()) {
                    // shown under the slider while its value is above warn_above (the window compares as you drag)
                    o.insert("warn_above".into(), json!(Undervolt::MEM_BIG_STEP_MHZ));
                    o.insert("warn".into(), json!(L::t("Raise in steps of 250-500, check FPS each step: GDDR7 can lose performance before it shows artifacts.")));
                }
                items.push(v)
            }
            None => items.push(json!({"note": L::t("The driver does not allow changing the memory clock on this card.")})),
        }
        if let (true, Some(a)) = (amd, &p.amd) {
            if a.power.editable {
                items.push(slider("power", L::t("Power limit"), "±%", p.power_range, p.power, lf!("offset from the stock power limit · allowed {0}…{1} % (reported by the driver)", signed(p.power_range.min), signed(p.power_range.max))));
            } else {
                items.push(json!({"note": L::t("This card or driver does not offer a power limit.")}));
            }
            if a.volt.editable && p.volt_mv_range.min < 0 {
                items.push(slider("volt_mv", L::t("Voltage offset"), "mV", p.volt_mv_range, p.volt_mv, lf!("only lowering (undervolt) · allowed {0}…0 mV · step {1} mV", p.volt_mv_range.min, p.volt_mv_range.step)));
            } else {
                items.push(json!({"note": L::t("This card or driver does not offer a voltage offset.")}));
            }
        } else if p.uv_on {
        } else if p.has_volt {
            items.push(slider("volt", L::t("Voltage boost"), "%", GpuOcLogic::VOLT, p.volt, L::t("0–100% of the extra voltage the card's maker allows").to_string()));
        } else {
            items.push(json!({"note": L::t("This card or driver does not offer a voltage boost.")}));
        }
    }
    // profiles
    let sel = p.store.find(&p.selected).cloned();
    let start = p.store.start_profile().map(|x| x.name.clone());
    let profiles: Vec<Value> = p
        .store
        .profiles
        .iter()
        .map(|x| {
            let is_amd = x.maker() == GpuOc::AMD;
            json!({
                "name": x.name, "core": signed(x.core_mhz), "mem": signed(x.mem_mhz),
                // The last column: the voltage boost of an NVIDIA profile, the power limit offset of an AMD one.
                "last": if is_amd { signed(x.power_pct) } else { x.volt_pct.to_string() },
                "at_start": start.as_deref() == Some(x.name.as_str()),
                "tip": if is_amd {
                    lf!("AMD · core {0} · memory {1} · power limit {2} % · voltage offset {3} mV", mhz(x.core_mhz), mhz(x.mem_mhz), signed(x.power_pct), signed(x.volt_mv))
                } else {
                    lf!("core {0} · memory {1} · voltage boost {2} %", mhz(x.core_mhz), mhz(x.mem_mhz), x.volt_pct)
                },
                "selected": sel.as_ref().map(|s| s.name == x.name).unwrap_or(false),
            })
        })
        .collect();
    let actions = sel.as_ref().map(|x| {
        let at_start = start.as_deref() == Some(x.name.as_str());
        let (note, warn) = if !p.vendor.is_empty() && x.maker() != p.vendor {
            (L::t("This profile was saved for a card of another maker: it is never applied at start on this card. Loading it into the sliders keeps only what this card allows.").to_string(), false)
        } else if let Some(c) = GpuOcLogic::crashed_before(Some(x), Some(&p.store.crashes)) {
            (lf!("Windows crashed on {0} with these values or lower (core {1:+0;-0;0} MHz, memory {2:+0;-0;0} MHz). Lower at least one value before you apply this profile at start.", fmt_g(c.utc), c.core_mhz, c.mem_mhz), true)
        } else {
            (String::new(), false)
        };
        json!({"at_start": at_start, "at_start_label": if at_start { L::t("Do not apply at start") } else { L::t("Apply at start") }, "note": note, "note_warn": warn})
    });
    json!({
        "loaded": p.loaded, "flag_open": flag, "vendor": p.vendor, "amd": amd, "error": err,
        "gpus": gpus, "no_gpu": no_gpu, "oc": oc, "oc_text": oc_text, "tiles": tiles,
        "skipped": skipped, "amd_note": amd_note, "now_text": now_text, "items": items,
        "limits": if amd { L::t("Fan control and memory timings are not offered here.") } else { L::t("Power limit and fan control are not offered here.") },
        "risk": format!("▲  {}", L::t("Extra voltage raises temperature and wear. Neither this program nor its authors answer for damage: use it at your own risk.")),
        "stay": if amd {
            L::t("The values stay in the driver when the program closes. Whether the AMD driver keeps them after a restart of Windows depends on the driver; after a crash it usually returns the card to stock by itself. \"Reset to stock\" always writes the driver's own stock values.")
        } else {
            L::t("The values stay in the driver when the program closes. A restart of Windows or of the driver returns the card to stock until they are applied again.")
        },
        "uv": uv_view(p, oc),
        "profiles": profiles, "last_header": if amd { "P" } else { "U" },
        "selected": sel.as_ref().map(|x| x.name.clone()).unwrap_or_default(),
        "actions": actions,
    })
}

/// The sentence of the undervolt block: "in force" only when it was read back from the card (2.1.1-test7).
fn uv_state_text(st: &crate::gpu::undervolt::UvState, on_card: Option<bool>, mem: i32) -> String {
    let last = || lf!("Last confirmed: core offset {0:+0;-0;0} MHz, clock limit {1} MHz, memory offset {2:+0;-0;0} MHz.", st.offset_mhz, st.limit_mhz, st.mem_mhz);
    match st.in_force() {
        Some(_) if on_card == Some(false) => L::t("NOT in force: the values are not on the card, the graphics driver was restarted or updated. Press Apply to write them again.").to_string(),
        Some((off, lim)) if on_card.is_none() => lf!("Written by Toolbox, not read back now (the card did not answer): core offset {0:+0;-0;0} MHz, clock limit {1} MHz, memory offset {2:+0;-0;0} MHz.", off, lim, mem),
        Some((off, lim)) if st.pending => lf!("In force: core offset {0:+0;-0;0} MHz, clock limit {1} MHz, memory offset {2:+0;-0;0} MHz. Confirmed after 2 minutes without a driver reset.", off, lim, mem),
        Some((off, lim)) => lf!("In force and confirmed: core offset {0:+0;-0;0} MHz, clock limit {1} MHz, memory offset {2:+0;-0;0} MHz.", off, lim, mem),
        None => match st.skipped_text() {
            Some(why) => {
                let t = lf!("NOT in force since {0}: {1}. The card is at stock.", fmt_g(st.skipped_utc), why);
                if st.confirmed { format!("{} {}", t, last()) } else { t }
            }
            None if st.confirmed => last(),
            None => String::new(),
        },
    }
}

/// The undervolt block of the window (2.1.1-test2).
fn uv_view(p: &GpuPage, oc: i32) -> Value {
    if oc != 3 || p.amd() {
        return json!({"show": oc == 3, "available": false, "why": if oc == 3 { L::t("Undervolt mode is for NVIDIA cards only.") } else { "" }});
    }
    let st = Undervolt::load();
    let (lo, hi) = p.uv_clocks.as_ref().map(Undervolt::limit_range).unwrap_or((0, 0));
    // 2.1.1-test6: the memory offset is part of the values
    let mem = st.in_force_mem().unwrap_or_else(|| p.clock(4).map(|c| c.delta_khz / 1000).unwrap_or(0));
    let state = uv_state_text(&st, p.uv_on_card, mem);
    let skipped = st.skipped_text().filter(|_| st.in_force().is_none());
    let seen = if st.seen_max_mhz > 0 {
        lf!("highest clock seen under load at stock: {0} MHz", st.seen_max_mhz)
    } else {
        L::t("not measured yet: enter the clock the card holds in games at stock (play with the offset at 0 and read the clock in the Live block)").to_string()
    };
    json!({
        "show": true, "available": p.uv_why.is_none(), "why": p.uv_why.clone().unwrap_or_default(),
        "on": p.uv_on, "limit": p.uv_limit, "limit_lo": lo, "limit_hi": hi, "seen_max": st.seen_max_mhz,
        // 2.1.1-test3: shown under the field while the typed limit is above seen_max (the window compares as you type)
        "oc_warn": L::t("Above the clock the card held under load at stock: this is an overclock, not an undervolt."),
        "limit_hint": lf!("allowed {0}…{1} MHz · {2}", lo, hi, seen),
        "explain": L::t("The core offset raises the whole voltage curve; the clock limit stops the card at that clock, so it reaches it at a lower voltage. The higher the offset, the lower the voltage at the limit. Raise the offset in small steps and Apply."),
        "state": state,
        // 2.1.1-test7: "skipped" = why the values are not on the card ("" = nothing to say); "lost" = they should be on it
        // and are not; "can_reapply" = start "gpu_uv_reapply" writes the last confirmed values again
        "skipped": skipped.unwrap_or_default(), "skipped_at": if st.skipped_why.is_empty() { String::new() } else { fmt_g(st.skipped_utc) },
        "lost": p.uv_on_card == Some(false), "can_reapply": st.confirmed && (st.in_force().is_none() || p.uv_on_card == Some(false)),
        "curve_ok": p.uv_curve.is_ok(),
        "curve": match &p.uv_curve {
            Ok(n) => lf!("V/F curve: {0} points read. The curve is edited point by point: +offset up to the limit, flat at the limit above it (like a curve editor); the clock lock stays as well.", *n as i32),
            Err(e) => lf!("The V/F curve cannot be edited here ({0}): the core offset and the clock lock are used instead. The curve above the limit is not flattened; the lock still stops the card at the limit.", e),
        },
        "safety": L::t("A new value (core, limit and memory offset) is confirmed after 2 minutes without a driver reset. A driver reset goes back to the last confirmed value; a restart of Windows before the confirmation puts the card back to stock, the memory offset included."),
    })
}

/// The live readout of the window (polled every second while it is open, NVIDIA only): the highest clock under load
/// with the mode off and the core offset at 0 is remembered for the limit's prefill.
fn gpu_live() -> Value {
    let show = {
        let g = lock(&GPU);
        g.as_ref().map(|p| p.loaded && p.uv_why.is_none() && p.vendor == GpuOc::NVIDIA && p.uv_clocks.is_some()).unwrap_or(false)
    };
    if !show || !Flags::open("gpu-oc") {
        return json!({"ok": false, "rev": Undervolt::rev()});
    }
    let Some(l) = Undervolt::live() else { return json!({"ok": false, "rev": Undervolt::rev()}) };
    // at stock: the core offset the window last read from the driver is 0 (a profile's offset would raise the clock)
    let at_stock = lock(&GPU).as_ref().and_then(|p| p.clock(0).map(|c| c.delta_khz == 0)).unwrap_or(false);
    Undervolt::observe(&l, at_stock);
    let st = Undervolt::load();
    let lost = lock(&GPU).as_ref().is_some_and(|p| p.uv_on_card == Some(false));
    let lock_text = match st.in_force().filter(|_| !lost) {
        Some((_, lim)) => lf!("{0} MHz (Toolbox)", lim),
        None => L::t("none").to_string(),
    };
    json!({
        "ok": true, "rev": Undervolt::rev(),
        "clock": if l.clock_mhz > 0 { format!("{} {}", l.clock_mhz, L::t("MHz")) } else { "—".into() },
        "power": if l.power_mw > 0 { watts(l.power_mw, &Culture::current()) } else { "—".into() },
        "temp": if l.temp_c > 0 { format!("{} °C", l.temp_c) } else { "—".into() },
        "load": format!("{} %", l.util_pct),
        "lock": lock_text,
    })
}

fn log_lines(lines: Lines) {
    for (l, sev) in lines {
        did(l, sev);
    }
}

/// The switch: on = the slider's offset and the limit written (lock first); off = the old offset back, lock removed.
fn gpu_uv_switch(on: bool) -> u64 {
    let (core, limit) = {
        let mut g = lock(&GPU);
        let p = g.get_or_insert_with(GpuPage::new);
        (p.core, p.uv_limit)
    };
    task(move || {
        log_lines(if on { Undervolt::apply(core, limit) } else { Undervolt::off() });
        gpu_read_now()
    })
}

fn gpu_get() -> Value {
    let mut g = lock(&GPU);
    gpu_view(g.get_or_insert_with(GpuPage::new))
}

fn gpu_temp() -> Value {
    let g = lock(&GPU);
    let Some(p) = g.as_ref() else { return json!({"value": 0}) };
    if !p.loaded || !Flags::open("gpu-oc") {
        return json!({"value": 0});
    }
    let amd = p.amd();
    drop(g);
    json!({"value": if amd { AmdOc::temperature() } else { NvOc::temperature() }})
}

fn gpu_set(a: &Value) -> Value {
    let mut g = lock(&GPU);
    let p = g.get_or_insert_with(GpuPage::new);
    let v = a.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let key = s(a, "key");
    let (r, unit) = match key.as_str() {
        "core" => (p.core_range, "MHz"),
        "mem" => (p.mem_range, "MHz"),
        "power" => (p.power_range, "±%"),
        "volt_mv" => (p.volt_mv_range, "mV"),
        "volt" => (GpuOcLogic::VOLT, "%"),
        _ => return json!({"error": "unknown slider"}),
    };
    let x = r.snap(v);
    match key.as_str() {
        "core" => p.core = x,
        "mem" => p.mem = x,
        "power" => p.power = x,
        "volt_mv" => p.volt_mv = x,
        _ => p.volt = x,
    }
    json!({"value": x, "value_text": value_text(unit, x)})
}

/// Writes the values, reads them back, logs what is in force and reads the page again.
fn gpu_apply(profile: Option<String>) -> u64 {
    // 2.1.1-test2: in undervolt mode Apply writes the core offset and the clock limit only; a profile is not applied.
    // 2.1.1-test6: and the memory slider's offset (a memory change alone leaves the curve and the lock as they are).
    let uv = lock(&GPU).as_ref().filter(|p| p.uv_on).map(|p| (p.core, p.uv_limit, p.clock(4).filter(|c| c.editable).map(|_| p.mem)));
    if let Some((core, limit, mem)) = uv {
        return task(move || {
            if profile.is_some() {
                did(L::t("Undervolt mode is on: switch it off before applying a profile"), Sev::Warn);
            } else {
                log_lines(Undervolt::apply_with_mem(core, limit, mem));
            }
            gpu_read_now()
        });
    }
    let (core, mem, volt, power, volt_mv, amd, vendor) = {
        let mut g = lock(&GPU);
        let p = g.get_or_insert_with(GpuPage::new);
        if let Some(name) = &profile {
            if let Some(pr) = p.store.find(name).cloned() {
                p.load(&pr);
            }
        }
        let amd = p.amd();
        (p.core, p.mem, p.volt, if amd { p.power } else { 0 }, if amd { p.volt_mv } else { 0 }, amd, p.vendor.clone())
    };
    task(move || {
        let log = hub::gpu_oc_apply(core * 1000, mem * 1000, if amd { 0 } else { volt }, true, power, volt_mv);
        if let Some(n) = &profile {
            did(lf!("GPU profile \"{0}\" applied", n), Sev::Info);
        }
        let err_now = GpuOc::error(&vendor);
        for item in log {
            did(&item, if !err_now.is_empty() && item.contains(&err_now) { Sev::Warn } else { Sev::Info });
        }
        gpu_read_now()
    })
}

fn gpu_reset() -> u64 {
    let (amd, vendor) = lock(&GPU).as_ref().map(|p| (p.amd(), p.vendor.clone())).unwrap_or((false, String::new()));
    task(move || {
        let _ = Settings::set("GpuOcAppliedUtc", "");
        if !amd {
            log_lines(Undervolt::put_back()); // the clock lock of the undervolt mode goes too
        }
        let ok = if amd { AmdOc::reset(true) } else { NvOc::reset(true) };
        let err = GpuOc::error(&vendor);
        did(
            if ok {
                if amd { L::t("GPU overclock: clocks, power limit and voltage are back to the driver's stock values").to_string() } else { L::t("GPU overclock: clocks and voltage are back to stock").to_string() }
            } else {
                lf!("GPU overclock: {0}", err)
            },
            if ok { Sev::Info } else { Sev::Warn },
        );
        {
            let mut g = lock(&GPU);
            let p = g.get_or_insert_with(GpuPage::new);
            if !p.store.at_start.is_empty() {
                p.store.set_at_start(None);
                if p.save_store() {
                    did(L::t("GPU overclock: apply at start off"), Sev::Info);
                }
            }
        }
        gpu_read_now()
    })
}

fn gpu_do(name: &str, a: &Value) -> Option<Value> {
    let mut g = lock(&GPU);
    let p = g.get_or_insert_with(GpuPage::new);
    Some(match name {
        "gpu_set" => {
            drop(g);
            return Some(gpu_set(a));
        }
        "gpu_uv_check" => {
            // 2.1.1-test3: the first curve write on a card shows the planned curve and asks
            match Undervolt::plan_question(p.core, p.uv_limit) {
                Some(q) => json!({"ask": q, "title": L::t("Domain OS Toolbox: undervolt")}),
                None => json!({}),
            }
        }
        "gpu_uv_confirm" => {
            drop(g);
            Undervolt::confirm_card();
            json!({"ok": true})
        }
        "gpu_uv_dump" => {
            drop(g);
            match Undervolt::dump() {
                Ok(text) => {
                    let path = crate::base::app_log::AppLog::file_path().ok().and_then(|p| p.parent().map(|d| d.join("vf-curve.txt")));
                    match path.map(|p| (std::fs::write(&p, text.replace('\n', "\r\n")), p)) {
                        Some((Ok(()), p)) => {
                            did(lf!("V/F curve written to {0} (read only, nothing was changed)", p.display().to_string()), Sev::Info);
                            let notepad = crate::native::sys::system_directory().join("notepad.exe");
                            let _ = win::shell_open(&notepad.to_string_lossy(), Some(&format!("\"{}\"", p.display())));
                        }
                        Some((Err(e), _)) => did(lf!("V/F curve: {0}", e.to_string()), Sev::Warn),
                        None => did(L::t("V/F curve: the log folder cannot be used"), Sev::Warn),
                    }
                }
                Err(e) => did(lf!("V/F curve: {0}", e), Sev::Warn),
            }
            json!({"ok": true})
        }
        "gpu_uv_limit" => {
            let v = a.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
            // 0 / empty stays empty: nothing can be applied without a limit (2.1.1-test3)
            p.uv_limit = match &p.uv_clocks {
                Some(k) if v > 0 => Undervolt::clamp_limit(v, k),
                _ => 0,
            };
            json!({"value": p.uv_limit})
        }
        "gpu_select" => {
            let n = s(a, "name");
            p.selected = if ci::eq(&p.selected, &n) && p.store.find(&n).is_some() { String::new() } else { n };
            json!({"ok": true})
        }
        "gpu_skipped_ok" => {
            p.store.skipped = String::new();
            p.save_store();
            json!({"ok": true})
        }
        "gpu_profile_save" => {
            let Some(n) = GpuProfiles::clean_name(Some(&s(a, "name"))) else {
                did(lf!("A profile name needs 1–{0} characters", GpuProfiles::MAX_NAME as i32), Sev::Warn);
                return Some(json!({"ok": false}));
            };
            let existed = p.store.find(&n).is_some();
            let amd = p.amd();
            let (c, m, v, pw, mv, vendor) = (p.core, p.mem, if amd { 0 } else { p.volt }, if amd { p.power } else { 0 }, if amd { p.volt_mv } else { 0 }, p.vendor.clone());
            p.store.put(&n, c, m, v, pw, mv, Some(&vendor));
            if p.save_store() {
                did(if existed { lf!("GPU profile \"{0}\" overwritten", &n) } else { lf!("GPU profile \"{0}\" saved", &n) }, Sev::Info);
            }
            p.selected = n;
            json!({"ok": true})
        }
        "gpu_profile_load" => {
            let Some(pr) = p.store.find(&p.selected).cloned() else { return Some(json!({"ok": false})) };
            let cut = p.load(&pr);
            did(
                if cut { lf!("GPU profile \"{0}\" loaded; some values were cut to what this card allows", &pr.name) } else { lf!("GPU profile \"{0}\" loaded into the sliders", &pr.name) },
                Sev::Info,
            );
            json!({"ok": true})
        }
        "gpu_profile_at_start" => {
            let Some(pr) = p.store.find(&p.selected).cloned() else { return Some(json!({"ok": false})) };
            let at_start = p.store.start_profile().map(|x| x.name == pr.name).unwrap_or(false);
            // The same values (or higher) already crashed Windows: ask first, "No" is the default (1.16.0).
            let crash = if at_start { None } else { GpuOcLogic::crashed_before(Some(&pr), Some(&p.store.crashes)).cloned() };
            if let Some(c) = crash {
                if b(a, "declined") {
                    did(lf!("GPU profile \"{0}\": not marked for the start (it crashed Windows before)", &pr.name), Sev::Info);
                    return Some(json!({"ok": false}));
                }
                if !b(a, "confirmed") {
                    let q = lf!("Windows crashed on {0} with these values or lower (core {1:+0;-0;0} MHz, memory {2:+0;-0;0} MHz). Applied at every start, they can crash it again.\n\nLower at least one value first. Apply \"{3}\" at start anyway?", fmt_g(c.utc), c.core_mhz, c.mem_mhz, &pr.name);
                    return Some(json!({"ask": q, "title": L::t("Domain OS Toolbox: GPU profile")}));
                }
                AppLog::add_sev(lf!("GPU profile \"{0}\": marked for the start although Windows crashed with these values on {1}", &pr.name, fmt_g(c.utc)), Sev::Warn);
            }
            p.store.set_at_start(if at_start { None } else { Some(pr.name.as_str()) });
            if p.save_store() {
                did(if at_start { L::t("GPU overclock: apply at start off").to_string() } else { lf!("GPU profile \"{0}\": apply at start on", &pr.name) }, Sev::Info);
            }
            json!({"ok": true})
        }
        "gpu_profile_rename" => {
            let old = p.selected.clone();
            let to = s(a, "to");
            if !p.store.rename(&old, &to) {
                did(L::t("That name is empty, too long or already used by another profile"), Sev::Warn);
                return Some(json!({"ok": false}));
            }
            let new = GpuProfiles::clean_name(Some(&to)).unwrap_or(to);
            if p.save_store() {
                did(lf!("GPU profile \"{0}\" renamed to \"{1}\"", &old, &new), Sev::Info);
            }
            p.selected = new;
            json!({"ok": true})
        }
        "gpu_profile_delete" => {
            let n = p.selected.clone();
            p.store.delete(&n);
            if p.save_store() {
                did(lf!("GPU profile \"{0}\" deleted", &n), Sev::Info);
            }
            p.selected = String::new();
            json!({"ok": true})
        }
        _ => return None,
    })
}

// ---- drivers (DriversPage.cs) ------------------------------------------------------------------------------------

fn guide_path() -> std::path::PathBuf {
    std::path::Path::new(&win::program_files_dir()).join("Domain OS").join("Guide").join("New-DriverGuide.ps1")
}

fn step(name: &str, state: String, bad: bool, why: &str, how: &[&str], links: &[(&str, &str)]) -> Value {
    json!({
        "name": name,
        "state": if state.is_empty() { L::t("not found").to_string() } else { state },
        "bad": bad, "why": why,
        "how": how.iter().enumerate().map(|(n, t)| format!("{}.  {}", n + 1, t)).collect::<Vec<_>>(),
        "links": links.iter().filter(|l| !l.1.is_empty()).map(|l| json!({"text": l.0, "url": l.1})).collect::<Vec<_>>(),
    })
}

fn drivers() -> u64 {
    task(|| {
        let f = hardware::detect();
        let mut steps = Vec::new();
        let item2 = L::t("Open the official page");
        let item3 = hardware::board_link(&f.board_vendor);
        steps.push(step(L::t("Network driver"), f.net.join(", "), f.net.is_empty(), L::t("Without it nothing else can be downloaded. The driver from the maker of the board supports every function of the adapter."), &[], &[(item2, item3)]));
        steps.push(step(L::t("Chipset driver"), f.cpu.clone(), false, L::t("Install it first and restart. It gives Windows the right power and core information for this processor; on Ryzen X3D with two chip blocks it contains the component that keeps games on the big-cache cores."), &[], &[(item2, hardware::chipset_link(&f.cpu_vendor))]));
        for gpu in &f.gpus {
            let state2 = if gpu.basic { format!("{} — {}", gpu.name, L::t("the real driver is missing")) } else { format!("{} · {} · {}", gpu.name, gpu.version, gpu.date) };
            if gpu.vendor == "nvidia" {
                steps.push(step(
                    L::t("Graphics driver"),
                    state2,
                    gpu.basic,
                    L::t("NVCleanstall installs the NVIDIA driver without the extras: you lose game recording and automatic driver updates from NVIDIA, nothing else."),
                    &[
                        L::t("Download NVCleanstall from its official page (TechPowerUp) and start it."),
                        L::t("Choose \"Install best driver for my hardware\"."),
                        L::t("Keep only Display Driver. Add HD Audio via HDMI only if sound goes through the monitor, PhysX only if a game asks for it."),
                        L::t("Leave NVIDIA app / GeForce Experience and telemetry unticked."),
                        L::t("On the tweaks page tick only \"Perform a clean installation\" and \"Disable installer telemetry and advertising\"."),
                        L::t("Install and restart."),
                    ],
                    &[(L::t("NVCleanstall (official page)"), hardware::NV_CLEANSTALL), (L::t("NVIDIA drivers"), hardware::gpu_link("nvidia"))],
                ));
            } else {
                let how: Vec<&str> = if gpu.vendor == "amd" {
                    vec![
                        L::t("In the AMD installer choose \"Driver Only\" (or \"Minimal Install\" if you want the settings panel)."),
                        L::t("Tick \"Factory Reset\" for a clean installation if it is offered, then restart."),
                    ]
                } else {
                    Vec::new()
                };
                steps.push(step(L::t("Graphics driver"), state2, gpu.basic, L::t("Without the maker's driver games run on a basic adapter with no acceleration."), &how, &[(item2, hardware::gpu_link(&gpu.vendor))]));
            }
        }
        steps.push(step(L::t("Audio driver"), f.audio.join(", "), f.audio.is_empty(), L::t("The generic driver works; the maker's one adds the outputs, microphone processing and the control panel of your board. Choose your exact model on the support page."), &[], &[(item2, item3)]));
        let probs = if f.problems.is_empty() { L::t("none").to_string() } else { f.problems.iter().take(6).cloned().collect::<Vec<_>>().join(", ") };
        steps.push(step(L::t("Devices without a driver"), probs, !f.problems.is_empty(), L::t("A device with a yellow mark in Device Manager does not work and may keep the system from sleeping or saving power correctly."), &[], &[]));
        if f.refresh > 0 {
            steps.push(step(L::t("Refresh rate of the monitor"), format!("{} Hz", f.refresh), f.refresh <= 60, L::t("Windows often starts at 60 Hz on a faster monitor. Settings → System → Display → Advanced display: choose the highest rate your monitor supports."), &[], &[]));
        }
        if f.ram_rated > 0 && f.ram_now > 0 && f.ram_now < f.ram_rated - 50 {
            steps.push(step(L::t("Memory profile (XMP / EXPO)"), lf!("now {0} MHz, rated {1} MHz", f.ram_now, f.ram_rated), true, L::t("The memory runs slower than it was sold as, which lowers the minimum FPS. Turn on the XMP or EXPO profile in the BIOS."), &[], &[]));
        }
        json!({"facts": true, "steps": steps})
    })
}

fn drivers_guide_open() -> Value {
    let guide = guide_path();
    // Windows PowerShell by its full path, no profile, only Windows' own modules (SysExe).
    let mut psi = SysExe::start(&SysExe::power_shell_path(), false);
    for a in ["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"] {
        psi.arg(a);
    }
    psi.arg(&guide.to_string_lossy());
    if let Err(e) = psi.command().spawn() {
        did(lf!("Guide: {0}", e.to_string()), Sev::Warn);
    }
    json!({})
}

// ---- power (PowerPage.cs) ----------------------------------------------------------------------------------------

fn explain(guid: &str) -> &'static str {
    match ci::lower(guid).as_str() {
        "381b4222-f694-41f0-9685-ff5bb260df2e" => L::t("Balanced. The plan AMD and Intel tune their current processors for: idle cores sleep, which leaves more power and temperature headroom for the cores that work. Recommended unless you measured otherwise."),
        "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c" => L::t("High performance. Cores stay awake and at high frequency all the time: more power and heat when idle. It can shave a little wake-up latency on older processors; on current ones the gain is usually within noise."),
        "a1841308-3541-4fab-bc81-f71556f20b4a" => L::t("Power saver. Lowers the processor's frequency: not for games."),
        "e9a42b02-d5df-448d-aa00-03f14749eb61" => L::t("Ultimate Performance. High performance with a few more idle savings removed; made for workstations. No advantage over High performance in games."),
        _ => L::t("A plan added by the maker of the PC, by a driver or by a tool. Check its name before using it."),
    }
}

/// The plans in `powercfg /list` output.
pub fn parse_plans(output: &str) -> Vec<(String, String, bool)> {
    let rx = Rx::new(r"([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})\s+\((.+?)\)\s*(\*)?", false);
    rx.find_all(output).into_iter().map(|m| (m.group(1).unwrap_or_default(), m.group(2).unwrap_or_default(), m.group(3).is_some())).collect()
}

fn power_list() -> u64 {
    task(|| {
        let (_, out) = hardware::run("powercfg.exe", "/list", 15000);
        let plans = parse_plans(&out);
        if plans.is_empty() {
            return json!({"error": lf!("The power plans could not be read: {0}", out), "plans": []});
        }
        json!({"error": Value::Null, "plans": plans.iter().map(|(g, n, a)| json!({"guid": g, "name": n, "active": a, "explain": explain(g)})).collect::<Vec<_>>()})
    })
}

fn power_set(a: &Value) -> u64 {
    let (guid, name) = (s(a, "guid"), s(a, "name"));
    task(move || {
        let (code, out) = hardware::run("powercfg.exe", &format!("/setactive {}", guid), 15000);
        if code == 0 {
            did(lf!("Power plan: {0}", &name), Sev::Info);
        } else {
            did(lf!("Power plan: {0}", out), Sev::Error);
        }
        json!({})
    })
}

// ---- dispatch ------------------------------------------------------------------------------------------------------

pub fn get(name: &str, _a: &Value) -> Option<Value> {
    Some(match name {
        "gpu" => gpu_get(),
        "gpu_temp" => gpu_temp(),
        "gpu_live" => gpu_live(),
        "drivers_guide" => json!({"exists": guide_path().exists()}),
        _ => return None,
    })
}

pub fn do_(name: &str, a: &Value) -> Option<Value> {
    Some(match name {
        "devices_allow" => {
            let _ = Flags::set("devices-write", true);
            json!({})
        }
        "drivers_guide_open" => drivers_guide_open(),
        n if n.starts_with("gpu_") => return gpu_do(n, a),
        _ => return None,
    })
}

pub fn start(name: &str, a: &Value) -> Option<u64> {
    Some(match name {
        "devices_restore" => devices_restore(s(a, "from")),
        "devices_list" => devices_list(),
        "device_facts" => device_facts(i(a, "index") as usize),
        "irq_check" => irq_check(i(a, "index") as usize),
        "irq_write_all" => irq_write_all(a),
        "gpu_read" => task(gpu_read_now),
        "gpu_apply" => gpu_apply(a.get("profile").and_then(|v| v.as_str()).map(str::to_string)),
        "gpu_reset" => gpu_reset(),
        "gpu_uv_switch" => gpu_uv_switch(b(a, "on")),
        "gpu_uv_reapply" => task(|| {
            log_lines(Undervolt::reapply());
            gpu_read_now()
        }),
        "drivers" => drivers(),
        "power_list" => power_list(),
        "power_set" => power_set(a),
        _ => return None,
    })
}

#[cfg(test)]
mod irq_text_tests {
    use super::irq_share_text;

    /// The result line of the 5 second check: shares per processor, the biggest first, at most three, none under 1%.
    #[test]
    fn the_check_result_names_the_processors_by_their_share() {
        let mut ms = [0.0f64; 64];
        assert_eq!("", irq_share_text(&ms));
        ms[14] = 8.7;
        ms[2] = 1.3;
        ms[5] = 0.001;
        let t = irq_share_text(&ms);
        assert!(t.starts_with("87%") && t.contains("14") && t.contains("13%") && !t.contains(" 5"), "{}", t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::settings::MemorySettingsBackend;
    use crate::base::state_dir::STORE_DIR_HOOK;
    use crate::gpu::undervolt::UvState;
    use std::sync::Arc;

    /// 2.1.1-test7: "Put all back" is refused while a game runs, and a failed undo never says that everything is back.
    #[test]
    fn put_all_back_is_refused_in_a_game_and_names_a_failure() {
        let _g = static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let dir = std::env::temp_dir().join(format!("ds-hw-{}", crate::system::util::guid_n()));
        std::fs::create_dir_all(&dir).unwrap();
        let d2 = dir.clone();
        STORE_DIR_HOOK.set(Some(Arc::new(move || d2.clone())));
        std::fs::write(dir.join(Devices::BACKUP_NAME), "{ broken").unwrap();
        deps::GAME_RUNNING.set(Some(Arc::new(|| true)));
        let r = devices_restore_now("layout");
        assert!(r["ok"] == json!(false) && r["error"].as_str().unwrap().contains("game"), "{}", r);
        assert!(!dir.join(crate::system::BootGuard::FILE_NAME).exists()); // nothing was tried
        deps::GAME_RUNNING.set(Some(Arc::new(|| false)));
        let r = devices_restore_now("layout");
        assert!(r["ok"] == json!(false) && r["error"].as_str().unwrap().contains(Devices::BACKUP_NAME), "{}", r);
        std::fs::remove_file(dir.join(Devices::BACKUP_NAME)).unwrap();
        assert_eq!(json!({}), devices_restore_now("layout")); // the window's "everything is put back"
        deps::GAME_RUNNING.set(None);
        STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2.1.1-test7: the undervolt block says "in force" only when the card says so, and why when it does not.
    #[test]
    fn the_undervolt_state_follows_the_card() {
        let mut s = UvState { on: true, confirmed: true, offset_mhz: 250, limit_mhz: 2900, ..Default::default() };
        assert!(uv_state_text(&s, Some(true), 0).starts_with("In force and confirmed"));
        assert!(uv_state_text(&s, Some(false), 0).starts_with("NOT in force"));
        assert!(uv_state_text(&s, None, 0).contains("not read back"));
        s.not_in_force = true;
        s.skipped_why = "start".into();
        s.skipped_info = "driver code -1".into();
        let t = uv_state_text(&s, None, 0);
        assert!(t.starts_with("NOT in force since") && t.contains("driver code -1") && t.contains("Last confirmed"), "{}", t);
        s = UvState { confirmed: true, offset_mhz: 250, limit_mhz: 2900, ..Default::default() };
        assert!(uv_state_text(&s, None, 0).starts_with("Last confirmed"));
        assert_eq!("", uv_state_text(&UvState::default(), None, 0));
    }

    /// The live power in the number format of Windows, the units translated (they were fixed English text).
    #[test]
    fn units_and_decimals_are_those_of_the_window() {
        let mut ru = Culture::invariant();
        ru.decimal = ",".into();
        assert!(watts(93_840, &ru).starts_with("93,8 "));
        assert_eq!("93.8 W", watts(93_840, &Culture::invariant()));
        for k in ["MHz", "W", "mV"] {
            assert!(crate::base::l::resource("ru").unwrap().map.contains_key(k), "{}", k);
        }
    }
}
