//! Port of Hub.cs: the long-lived objects and their wiring (Configure), the 1 s ticks of the live trace, the wait
//! probe, the GPU overclock at start, the own-load numbers.
//! C# fields read by several threads become atomics or locks; the objects themselves are shared `Arc`s.

use crate::auto::burst_guard::BurstGuard;
use crate::auto::controller::AutoController;
use crate::base::app_log::{AppLog, Sev};
use crate::base::ci::{CiMap, CiMapExt, CiSet, CiSetExt};
use crate::base::flags::Flags;
use crate::base::hooks::lock;
use crate::base::l::L;
use crate::base::model::{GameMaskInfo, Preset};
use crate::base::settings::Settings;
use crate::base::time::{DateTime, TimeSpan};
use crate::engine::{Engine, Guard, SoftClose, SysLayer, ThreadIni};
use crate::engine::auto_logic::AutoLogic;
use crate::etw::ready_probe::ProbePolicy;
use crate::etw::{EtwFrames, EtwIrq, ReadyProbe};
use crate::gpu::{AmdOc, GpuOc, GpuOcLogic, GpuProfiles, NvOc, Start};
use crate::lf;
use crate::native::self_threads::SelfThreads;
use crate::system::{BootGuard, Store};
use crate::topo::game_mask::{Edits, BUSY_HOOK, NOISY_HOOK};
use crate::topo::{GameMask, Topo, TopoBuilder};
use indexmap::IndexMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Instant;

const PART_NAMES: [&str; 4] = ["cpu load", "Auto", "soft close", "presets/background"];

/// The measured own load (C# fields under `lock (_self)`).
#[derive(Default)]
struct SelfStats {
    self_cpu_100ns: i64,
    self_at: Option<DateTime>,
    ui_ms_sum: f64,
    tick_ms_sum: f64,
    ui_count: i32,
    tick_count: i32,
    ui_skipped: i32,
    chart_ms_sum: f64,
    chart_count: i32,
    part_sum: [f64; 4],
    part_avg: [f64; 4],
    // the published numbers
    self_cpu: f64,
    self_by_thread: IndexMap<String, f64>,
    /// The busiest threads that did not register (label, share of one core): what the "rest" is made of.
    self_others: Vec<(String, f64)>,
    /// What the busy unregistered threads ran (module, share of the busy samples), from `SelfThreads::sample_tick`.
    self_work: Vec<(String, f64)>,
    ui_ms: f64,
    tick_ms: f64,
    ui_per_minute: i32,
    ui_skipped_per_minute: i32,
    chart_per_minute: i32,
    chart_ms: f64,
}

pub struct Hub {
    me: Weak<Hub>,
    pub engine: Arc<Engine>,
    pub auto: Arc<AutoController>,
    pub sys: Arc<SysLayer>,
    /// 1.17.6-test4: the system threads optimizer while a game is handled (setting "SysThreadsStrict", off by default).
    pub strict: Arc<crate::engine::strict_sys::StrictSys>,
    /// Own cores for single programs while a game runs (the Programs tool); the list is empty by default.
    pub programs: Arc<crate::engine::programs::Programs>,
    programs_n: std::sync::atomic::AtomicU32,
    /// The program is closing: what was put back for the exit is not written again by a pass still in the queue.
    closing: AtomicBool,
    strict_on: AtomicBool,
    /// The mode of the system threads optimizer: true = always while it is on, false = only while a game runs.
    strict_always: AtomicBool,
    pub frames: Option<Arc<EtwFrames>>,
    ui_visible: AtomicBool,
    pub soft: Arc<SoftClose>,
    /// 1.16.0 Test 1.10: caps heavy background programs during a game (see BurstGuard).
    pub burst: Arc<BurstGuard>,
    pub irq: Arc<EtwIrq>,
    /// 1.16.1 Test 2: short kernel-trace windows while Auto handles a game: the game threads' waits and hard faults.
    pub waits: Arc<ReadyProbe>,
    probe_on: AtomicBool,
    bg_on: AtomicBool,
    game_mask_value: AtomicU64,
    irq_failed: AtomicBool,
    /// A 5 second interrupt check runs: the live session is not paused meanwhile.
    pub irq_hold: AtomicBool,
    cpu_prev: Mutex<(Option<Vec<i64>>, Option<Vec<i64>>)>,
    stats: Mutex<SelfStats>,
    cpu_load: RwLock<Arc<Vec<f64>>>,
    presets: RwLock<Arc<CiMap<Preset>>>,
    background: RwLock<Arc<CiMap<String>>>,
    self_test: RwLock<Vec<String>>,
    paused: AtomicBool,
    reapply_ticks: AtomicI32,
    watch: RwLock<Arc<CiSet>>,
    /// Live DPC/ISR trace while a game runs (latency watchdog); LiveIrqMask: Auto keeps the game off busy interrupt cores.
    live_irq_on: AtomicBool,
    rules_mode: AtomicBool,
    live_irq_mask: AtomicBool,
    live_ticks: AtomicI32,
}

fn now_utc() -> DateTime {
    DateTime::utc_now()
}

impl Hub {
    /// Setting: the user left Game threads on; it is turned on again at the next start (owner, 13.12.2026). A new PC
    /// starts with it off; "Put everything back" and the factory reset clear it.
    pub const ON_KEY: &'static str = "GameThreadsOn";

    pub fn new(engine: Arc<Engine>, auto: Arc<AutoController>, sys: Arc<SysLayer>, frames: Option<Arc<EtwFrames>>) -> Arc<Hub> {
        let strict = Arc::new(crate::engine::strict_sys::StrictSys::new(engine.clone()));
        let programs = Arc::new(crate::engine::programs::Programs::new(engine.clone()));
        {
            // Seen in the lab on Windows: with the system optimizer on, switching the game optimizer off warned
            // "not every value could be put back" about values the system optimizer still held and returned 3 s later.
            let (st, pr) = (strict.clone(), programs.clone());
            auto.set_others_hold(Some(Arc::new(move || st.active() || pr.held() > 0)));
        }
        auto.set_on_choice(Some(Arc::new(|on| {
            let _ = Settings::set_bool(Self::ON_KEY, on);
        })));
        Arc::new_cyclic(|me| Hub {
            me: me.clone(),
            engine,
            auto,
            sys,
            strict,
            programs,
            programs_n: std::sync::atomic::AtomicU32::new(0),
            frames,
            ui_visible: AtomicBool::new(false),
            soft: Arc::new(SoftClose::new()),
            burst: Arc::new(BurstGuard::new(None, None)),
            irq: Arc::new(EtwIrq::new()),
            waits: Arc::new(ReadyProbe::new()),
            probe_on: AtomicBool::new(true),
            bg_on: AtomicBool::new(true),
            game_mask_value: AtomicU64::new(0),
            irq_failed: AtomicBool::new(false),
            irq_hold: AtomicBool::new(false),
            cpu_prev: Mutex::new((None, None)),
            stats: Mutex::new(SelfStats::default()),
            cpu_load: RwLock::new(Arc::new(Vec::new())),
            presets: RwLock::new(Arc::new(CiMap::new())),
            background: RwLock::new(Arc::new(CiMap::new())),
            self_test: RwLock::new(Vec::new()),
            paused: AtomicBool::new(false),
            reapply_ticks: AtomicI32::new(10),
            watch: RwLock::new(Arc::new(CiSet::new())),
            live_irq_on: AtomicBool::new(true),
            rules_mode: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            strict_on: AtomicBool::new(false),
            strict_always: AtomicBool::new(false),
            live_irq_mask: AtomicBool::new(true),
            live_ticks: AtomicI32::new(0),
        })
    }

    // ---- the C# public fields --------------------------------------------------------------------------------

    pub fn ui_visible(&self) -> bool {
        self.ui_visible.load(Ordering::SeqCst)
    }
    pub fn set_ui_visible(&self, on: bool) {
        self.ui_visible.store(on, Ordering::SeqCst);
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }
    /// On = "Put everything back" was pressed: the next start changes nothing either.
    pub fn set_paused(&self, on: bool) {
        self.paused.store(on, Ordering::SeqCst);
        if on {
            let _ = Settings::reset(Self::ON_KEY);
        }
    }
    pub fn set_closing(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }
    /// At the start, before the first pass: the switch as the user left it.
    pub fn turn_on_if_left_on(&self) {
        if Settings::get_bool_or(Self::ON_KEY, false) {
            self.auto.turn_on();
        }
    }
    pub fn bg_on(&self) -> bool {
        self.bg_on.load(Ordering::SeqCst)
    }
    pub fn game_mask_value(&self) -> u64 {
        self.game_mask_value.load(Ordering::SeqCst)
    }
    pub fn reapply_ticks(&self) -> i32 {
        self.reapply_ticks.load(Ordering::SeqCst)
    }
    pub fn probe_on(&self) -> bool {
        self.probe_on.load(Ordering::SeqCst)
    }
    /// The first running game of the list (pid, exe); (0, "") when none runs.
    pub fn running_game(&self) -> (u32, String) {
        let games = crate::auto::games::Games::list();
        for (pid, p) in self.engine.processes_now().iter() {
            if *pid != 0 && *pid != 4 && games.iter().any(|g| crate::base::ci::eq(g, &p.0)) {
                return (*pid, p.0.clone());
            }
        }
        (0, String::new())
    }

    /// The optimizer switch is on.
    pub fn strict_enabled(&self) -> bool {
        self.strict_on.load(Ordering::SeqCst)
    }

    /// The programs of the System threads profile the user switched off (setting "SysThreadsOff").
    pub fn strict_off() -> Vec<String> {
        Settings::get("SysThreadsOff").split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
    }

    pub fn strict_always(&self) -> bool {
        self.strict_always.load(Ordering::SeqCst)
    }

    /// 1.17.6-test4, once a second on the worker: the system threads optimizer runs while its switch is on, a game is
    /// handled (in the mode "always" also without a game) and the program is not paused; otherwise everything it changed goes back. While it is active the
    /// ordinary preset layer leaves the profile's programs alone (two layers never write the same threads).
    pub fn strict_tick(&self) {
        // The pass runs on the worker, between the passes of the game optimizer. (A thread of its own was tried and
        // taken back: in the lab on Windows one run in three stopped responding with it.) The profile is spread over
        // passes of a few programs each, so the game's rules are never held for long.
        let was = self.strict.active();
        let want = self.strict_on.load(Ordering::SeqCst) && !self.paused();
        if !want && !was {
            return;
        }
        // The system optimizer has its own switch: it follows a running game of the list also when the game optimizer
        // is off (the game itself is then not touched).
        // The game comes first: while the game optimizer is on and has not taken the running game yet, the system
        // one waits (seen on Windows: its first pass held the worker and the game got its rules 25 s late).
        let always = self.strict_always();
        if want && !was && self.auto.on() && self.auto.state() != crate::auto::controller::AutoState::Active && (!always || self.running_game().0 != 0) {
            return;
        }
        let game = if !want {
            0
        } else if self.auto.game_pid() != 0 {
            self.auto.game_pid()
        } else {
            self.running_game().0
        };
        self.strict.drive_any(want && (always || game != 0), game, std::process::id(), now_utc());
        let is = self.strict.active();
        if was != is {
            self.sys.set_yield_to(if is { self.strict.exes() } else { &[] });
        }
    }

    /// The Programs tool's list: a stored value that is a processor mask, cut to the processors that exist. Programs
    /// the Toolbox never writes to (system and security processes) and the games of the list are left out.
    pub fn program_rules() -> Vec<(String, u64)> {
        let Some(t) = TopoBuilder::live() else { return Vec::new() };
        let games = crate::auto::games::Games::list();
        let mut v: Vec<(String, u64)> = Vec::new();
        for (exe, text) in Settings::load_aff_rules().iter() {
            let exe = exe.as_str();
            let Ok(m) = u64::from_str_radix(text.trim().trim_start_matches("0x").trim_start_matches("0X"), 16) else { continue };
            let m = m & t.full_mask();
            if m == 0 || crate::auto::controller::AutoController::is_system(exe) || games.iter().any(|g| crate::base::ci::eq(g, exe)) {
                continue;
            }
            v.push((exe.to_string(), m));
        }
        v.sort();
        v
    }

    /// Once a second on the worker; the list is applied every 2 s while a game of the list runs, like the optimizers.
    pub fn programs_tick(&self) {
        let n = self.programs_n.fetch_add(1, Ordering::SeqCst);
        if n % 2 != 0 {
            return;
        }
        if self.closing.load(Ordering::SeqCst) || self.programs.rules().is_empty() && self.programs.held() == 0 {
            return;
        }
        // Game threads waits for a game: its search has read the processes a moment ago.
        if self.programs.held() == 0 && self.auto.waiting() && self.auto.seen_game() == 0 {
            return;
        }
        // one list of the processes for the whole pass (the engine and its gate ask for it per process)
        self.engine.begin_names_pass();
        let r = catch_unwind(AssertUnwindSafe(|| {
            let game = if self.paused() {
                0
            } else if self.auto.game_pid() != 0 {
                self.auto.game_pid()
            } else {
                self.running_game().0
            };
            self.programs.drive(game, std::process::id());
        }));
        self.engine.end_pass();
        if let Err(p) = r {
            std::panic::resume_unwind(p);
        }
    }

    /// Nothing but the start of a game is waited for, and nobody looks: a tick every 2 s is enough.
    pub fn idle_wait(&self) -> bool {
        !self.ui_visible() && self.auto.waiting() && self.programs.held() == 0
    }

    /// The anti-cheat switches as they are stored. Also needed before the values of a crashed run are put back: without
    /// them the gate refuses the very game they belong to.
    pub fn load_consents() {
        Guard::set_eac_allowed(Settings::get_bool_or("EacGames", false) && Settings::get_bool_or("EacConfirmed", false));
        Guard::set_vanguard_allowed(Settings::get_bool_or("VanguardGames", false) && Settings::get_bool_or("VanguardConfirmed", false));
        Guard::set_faceit_cs2_allowed(true); // FACEIT allowed it in writing; no switch any more
    }

    /// 1.17.6-test3: the rules mode is on (see `apply_settings`).
    pub fn rules_mode(&self) -> bool {
        self.rules_mode.load(Ordering::SeqCst)
    }
    pub fn live_irq_on(&self) -> bool {
        self.live_irq_on.load(Ordering::SeqCst)
    }
    pub fn live_irq_mask(&self) -> bool {
        self.live_irq_mask.load(Ordering::SeqCst)
    }
    pub fn cpu_load(&self) -> Arc<Vec<f64>> {
        self.cpu_load.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn presets(&self) -> Arc<CiMap<Preset>> {
        self.presets.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn background(&self) -> Arc<CiMap<String>> {
        self.background.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn self_test(&self) -> Vec<String> {
        self.self_test.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn set_self_test(&self, v: Vec<String>) {
        *self.self_test.write().unwrap_or_else(|e| e.into_inner()) = v;
    }
    /// `Watch` (the watchlist as Configure read it).
    pub fn watch(&self) -> Arc<CiSet> {
        self.watch.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn self_cpu(&self) -> f64 {
        lock(&self.stats).self_cpu
    }

    // ---- own load ----------------------------------------------------------------------------------------------

    pub fn note_ui(&self, ms: f64) {
        let mut s = lock(&self.stats);
        s.ui_ms_sum += ms;
        s.ui_count += 1;
    }

    pub fn note_chart(&self, ms: f64) {
        let mut s = lock(&self.stats);
        s.chart_ms_sum += ms;
        s.chart_count += 1;
    }

    pub fn note_ui_skipped(&self) {
        lock(&self.stats).ui_skipped += 1;
    }

    pub fn note_tick(&self, ms: f64) {
        let mut s = lock(&self.stats);
        s.tick_ms_sum += ms;
        s.tick_count += 1;
    }

    pub fn note_part(&self, i: usize, ms: f64) {
        lock(&self.stats).part_sum[i] += ms;
    }

    pub fn measure_self(&self) {
        // The stack sampler pauses our own threads for a few microseconds: diagnostics only, off unless the
        // "SelfSample" setting is true (owner decision for 1.17.0: nothing in the release pauses threads by default).
        if crate::base::settings::Settings::get_bool_or("SelfSample", false) {
            SelfThreads::sample_tick();
        }
        let utc_now = now_utc();
        {
            let s = lock(&self.stats);
            if let Some(at) = s.self_at {
                if (utc_now - at).total_seconds() < 60.0 {
                    return;
                }
            }
        }
        let total = super::win::self_cpu_100ns();
        let mut heavy = None;
        let mut s = lock(&self.stats);
        if let Some(at) = s.self_at {
            let secs = 1.0f64.max((utc_now - at).total_seconds());
            s.self_cpu = TimeSpan::from_ticks(total - s.self_cpu_100ns).total_seconds() / secs;
            s.self_by_thread = SelfThreads::shares(&SelfThreads::now(), secs);
            s.self_others = SelfThreads::others_shares(&SelfThreads::others_now(), secs);
            s.self_work = SelfThreads::work_shares().0;
            heavy = Self::heavy_rest(&s);
            s.ui_ms = if s.ui_count > 0 { s.ui_ms_sum / s.ui_count as f64 } else { 0.0 };
            s.tick_ms = if s.tick_count > 0 { s.tick_ms_sum / s.tick_count as f64 } else { 0.0 };
            s.ui_per_minute = s.ui_count;
            let tc = s.tick_count;
            let sums = s.part_sum;
            s.part_avg = sums.map(|x| if tc <= 0 { 0.0 } else { x / tc as f64 });
            s.ui_skipped_per_minute = s.ui_skipped;
            s.chart_per_minute = s.chart_count;
            s.chart_ms = if s.chart_count > 0 { s.chart_ms_sum / s.chart_count as f64 } else { 0.0 };
        }
        if s.self_at.is_none() {
            SelfThreads::shares(&SelfThreads::now(), 0.0);
            SelfThreads::others_shares(&SelfThreads::others_now(), 0.0);
            SelfThreads::work_shares();
        }
        s.self_cpu_100ns = total;
        s.self_at = Some(utc_now);
        s.ui_ms_sum = 0.0;
        s.tick_ms_sum = 0.0;
        s.part_sum = [0.0; 4];
        s.ui_count = 0;
        s.tick_count = 0;
        s.ui_skipped = 0;
        s.chart_ms_sum = 0.0;
        s.chart_count = 0;
        drop(s);
        if let Some(m) = heavy {
            AppLog::add_sev(m, Sev::Warn);
        }
    }

    /// "; by thread: window 0.40%, worker 0.20%, …, rest 0.10%" (rest = threads that did not register).
    fn threads_part(s: &SelfStats) -> String {
        let t = &s.self_by_thread;
        if t.is_empty() {
            return String::new();
        }
        let rest = 0.0f64.max(s.self_cpu - t.values().sum::<f64>());
        let mut v: Vec<(&String, &f64)> = t.iter().collect();
        v.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
        let parts: Vec<String> = v.iter().map(|(k, x)| lf!("{0} {1:0.00}%", L::t(k), **x * 100.0)).collect();
        format!("; {}: {}, {}{}", L::t("by thread"), parts.join(", "), lf!("{0} {1:0.00}%", L::t("rest"), rest * 100.0), Self::rest_part(s, rest))
    }

    /// " (of it: d3d10warp.dll+0x1a2b 95.00%, probe-close 1.20%; threads that ended 3.00%)": the busiest unregistered
    /// threads by name or start module, and what is left (threads that ended within the minute). "" when the rest is
    /// small or nothing was read.
    fn rest_part(s: &SelfStats, rest: f64) -> String {
        if rest < 0.01 || s.self_others.is_empty() {
            return String::new();
        }
        let named: f64 = s.self_others.iter().map(|x| x.1).sum();
        let parts: Vec<String> = s.self_others.iter().map(|(k, x)| lf!("{0} {1:0.00}%", k.as_str(), x * 100.0)).collect();
        let ended = (rest - named).max(0.0);
        let mut out = parts.join(", ");
        if ended >= 0.01 {
            out += &format!("; {}", lf!("threads that ended or were not read {0:0.00}%", ended * 100.0));
        }
        out += &Self::work_part(s);
        format!(" ({}: {})", L::t("of it"), out)
    }

    /// "; what they run: d3d10warp.dll 80%, ntdll.dll 20%" (the sampled work of the busy unregistered threads; ntdll
    /// alone = waiting in the thread pool or in a system call). "" when nothing was sampled.
    fn work_part(s: &SelfStats) -> String {
        if s.self_work.is_empty() {
            return String::new();
        }
        let parts: Vec<String> = s.self_work.iter().map(|(k, x)| format!("{k} {:.0}%", x * 100.0)).collect();
        format!("; {}: {}", L::t("what they run"), parts.join(", "))
    }

    /// The log gets the names too when the unregistered threads use a quarter of a core or more (at most every 10
    /// minutes), so the cause is in the log even when nobody opened Settings.
    fn heavy_rest(s: &SelfStats) -> Option<String> {
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        let rest = 0.0f64.max(s.self_cpu - s.self_by_thread.values().sum::<f64>());
        if rest < 0.25 || s.self_others.is_empty() {
            return None;
        }
        {
            let mut l = lock(&LAST);
            if l.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(600)) {
                return None;
            }
            *l = Some(std::time::Instant::now());
        }
        let list: Vec<String> = s.self_others.iter().map(|(k, x)| format!("{k} {:.2}%", x * 100.0)).collect();
        Some(lf!("Own load: threads outside the list use {0:0.00}% of one core: {1}", rest * 100.0, list.join(", ")) + &Self::work_part(s))
    }

    pub fn self_line(&self) -> String {
        let s = lock(&self.stats);
        if s.ui_per_minute + s.ui_skipped_per_minute != 0 || s.tick_ms != 0.0 {
            let mut out = lf!(
                "Own load (last minute): {0:0.00}% of one core; background tick {1:0.0} ms; window drawn {2} times, {3:0.0} ms each; skipped while hidden {4}; GPU not used (software drawing)",
                s.self_cpu * 100.0,
                s.tick_ms,
                s.ui_per_minute,
                s.ui_ms,
                s.ui_skipped_per_minute
            );
            if s.chart_per_minute > 0 {
                out += &format!("; {}", lf!("home chart updated {0} times, {1:0.00} ms each", s.chart_per_minute, s.chart_ms));
            }
            if s.tick_ms > 0.0 {
                let parts: Vec<String> = PART_NAMES.iter().enumerate().map(|(i, n)| lf!("{0} {1:0.0} ms", *n, s.part_avg[i])).collect();
                out += &format!("; tick parts: {}", parts.join(", "));
            }
            out += &Self::threads_part(&s);
            return out;
        }
        L::t("Own load: measured after the first minute").to_string()
    }

    pub fn sample_cpu(&self) {
        let (mut idle, mut total) = (Vec::new(), Vec::new());
        if !self.engine.native().cpu_times(&mut idle, &mut total) {
            return;
        }
        let mut prev = lock(&self.cpu_prev);
        if let (Some(pi), Some(pt)) = (&prev.0, &prev.1) {
            if pi.len() == idle.len() && pt.len() == total.len() {
                let mut a = vec![0.0; idle.len()];
                for i in 0..idle.len() {
                    let num = total[i] - pt[i];
                    let num2 = idle[i] - pi[i];
                    a[i] = if num > 0 { (1.0 - num2 as f64 / num as f64).clamp(0.0, 1.0) } else { 0.0 };
                }
                *self.cpu_load.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(a);
            }
        }
        *prev = (Some(idle), Some(total));
    }

    // ---- GPU overclock ---------------------------------------------------------------------------------------------

    /// Writes the voltage boost and both clock offsets and reads each back: the lines say what is in force.
    /// guard: remember when the values were set; if Windows crashes after that (blue screen or sudden power-off),
    /// the profile is not applied at the next start. On an AMD card (no NVIDIA card answers) the clock offsets, the
    /// power limit and the voltage offset go through AmdOc instead; the crash guard is the same.
    pub fn gpu_oc_apply(&self, core_khz: i32, mem_khz: i32, volt_pct: i32, guard: bool, power_pct: i32, volt_mv: i32) -> Vec<String> {
        gpu_oc_apply(core_khz, mem_khz, volt_pct, guard, power_pct, volt_mv)
    }

    pub fn gpu_profiles_load() -> GpuProfiles {
        gpu_profiles_load()
    }

    pub fn gpu_oc_startup(&self) {
        let mut g = gpu_profiles_load();
        // Skipped only when Windows went down unexpectedly after the last apply (blue screen, freeze with a power-off):
        // a normal restart or shutdown keeps the profile.
        let applied = DateTime::parse_iso(&Settings::get("GpuOcAppliedUtc"), false);
        let pending = match applied.map(BootGuard::crash_check) {
            None | Some(Ok(false)) => false,
            Some(Ok(true)) => true,
            Some(Err(_)) if g.at_start.is_empty() => false,
            Some(Err(e)) => {
                // not known is not "no crash": the profile keeps its mark and is applied at the next start
                AppLog::add_sev(lf!("GPU profile \"{0}\" was not applied at this start: the event log could not be asked whether Windows crashed after the last apply ({1})", &g.at_start, e), Sev::Warn);
                return;
            }
        };
        let applied_utc = applied.unwrap_or(DateTime::MIN);
        ask_old_start_mark(&mut g);
        let (what, profile) = GpuOcLogic::decide_start(Flags::open("gpu-oc"), Some(&g), pending);
        match (what, profile) {
            (Start::SkipCrash, Some(p)) => {
                AppLog::add_sev(lf!("GPU profile \"{0}\" was NOT re-applied: Windows crashed after it was set (a blue screen or a sudden power-off). Lower the values, apply them by hand and mark the profile for the start again.", &p.name), Sev::Warn);
                g.at_start = String::new();
                g.skipped = p.name.clone();
                g.skipped_utc = now_utc();
                g.record_crash(Some(&p), applied_utc);
                let _ = Settings::set("GpuOcAppliedUtc", "");
                let _ = g.save(None);
            }
            (Start::Apply, Some(p)) => {
                // Only on the maker's card the profile was saved for: an NVIDIA profile is never applied to an AMD card by itself.
                let vendor = GpuOc::detect();
                if !GpuOcLogic::fits(Some(&p), &vendor) {
                    AppLog::add_sev(
                        if vendor.is_empty() {
                            lf!("GPU profile \"{0}\" was not applied at start: no graphics card whose driver offers overclocking answered", &p.name)
                        } else {
                            lf!("GPU profile \"{0}\" was not applied at start: it was saved for a card of another maker", &p.name)
                        },
                        Sev::Warn,
                    );
                    return;
                }
                AppLog::add(lf!("GPU profile \"{0}\" applied at start", &p.name));
                for item in gpu_oc_apply(p.core_mhz * 1000, p.mem_mhz * 1000, p.volt_pct, true, p.power_pct, p.volt_mv) {
                    AppLog::add(item);
                }
            }
            _ => {}
        }
    }

    // ---- presets and masks -------------------------------------------------------------------------------------

    pub fn load_presets(&self) -> Result<(), String> {
        let loaded = Store::load(None)?;
        for item in &loaded.notes {
            AppLog::add_sev(item, Sev::Warn);
        }
        let mut presets = loaded.presets;
        let builtins: Vec<Preset> = ThreadIni::load_bundled().presets.values().cloned().collect();
        for item2 in Store::mark_builtin(&mut presets, &builtins) {
            let show = if !item2.contains(".exe: built-in preset added") { true } else { Store::presets_path()?.exists() };
            if show {
                AppLog::add(item2);
            }
        }
        *self.presets.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(presets);
        *self.background.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(loaded.bg);
        Ok(())
    }

    pub fn mask_edits() -> Edits {
        let hex = |k: &str| u64::from_str_radix(Settings::get(k).trim(), 16).unwrap_or(0);
        Edits { add: hex("MaskAdd"), drop: hex("MaskDrop"), sig: Settings::get("MaskSig") }
    }

    pub fn mask_spec_text() -> String {
        let mut text = Settings::get("MaskName");
        if Settings::get_bool("MaskNoSmt") {
            text += "+nosmt";
        }
        if Settings::get_bool("MaskNoCore0") {
            text += "+nocore0";
        }
        text
    }

    pub fn mask_info(t: &Topo) -> GameMaskInfo {
        GameMask::build(t, &Self::mask_spec_text(), Some(&Self::mask_edits()), &Settings::get("IrqMode"))
    }

    pub fn configure(&self) {
        // the start class of Valorant and Fortnite follows their profile and the Game threads switch (2.1.2-test6)
        for l in crate::system::ifeo::sync() {
            crate::base::app_log::AppLog::add(l);
        }
        let watch: CiSet = {
            let mut s = CiSet::new();
            for w in Settings::watch() {
                s.ci_add(&w);
            }
            s
        };
        let watch = Arc::new(watch);
        *self.watch.write().unwrap_or_else(|e| e.into_inner()) = watch.clone();
        // 1.17.6-test7 (owner): Auto = rules by thread name + the background layer, always. Two switches are left,
        // both off by default: the driver latency watch and the system threads optimizer.
        let rules = true;
        self.rules_mode.store(rules, Ordering::SeqCst);
        self.auto.set_rules_mode(rules);
        // The two core tools of the tools view: both off by default; a mask is cut to the processors that exist and
        // never mixes reserved and free processors.
        let cores = |on: &str, mask: &str| -> u64 {
            if !Settings::get_bool_or(on, false) {
                return 0;
            }
            let Some(t) = TopoBuilder::live() else { return 0 };
            let m = u64::from_str_radix(Settings::get(mask).trim_start_matches("0x"), 16).unwrap_or(0) & t.full_mask();
            crate::topo::reservation::Reservation::unmix(m, crate::topo::reservation::Reservation::reserved(), false)
        };
        self.auto.set_game_cores(cores("GameSetsOn", "GameSetsMask"), cores("GameAffOn", "GameAffMask"));
        self.programs.set_rules(Self::program_rules());
        // System threads (lowering background threads while a game runs) was removed by the owner on 2026-12-09: it is
        // never on. A switch saved by an older version is turned off here; the next pass gives back what it held.
        if Settings::get_bool_or("SysThreadsStrict", false) {
            let _ = Settings::set_bool("SysThreadsStrict", false);
        }
        self.strict_on.store(false, Ordering::SeqCst);
        // Ideal cores (test71) was removed by the owner on 2026-12-09 after his A/B (worse frames): its switch is cleared
        // (the hints it gave were put back when test71 exited for the update)
        if Settings::try_stored("IdealHint") {
            let _ = Settings::reset("IdealHint");
        }
        // Ideal processor (test8: threads whose ideal the Game mask closed) was removed on 2026-12-14 after the owner's
        // runs: 6 off / 6 on in two launches of CS2, the 1% low the same. Its switch is cleared.
        if Settings::try_stored("GameIdeal") {
            let _ = Settings::reset("GameIdeal");
        }
        self.strict_always.store(Settings::get("SysThreadsMode") == "always", Ordering::SeqCst);
        self.strict.set_off(&Self::strict_off());
        self.engine.set_timer_guard(!rules && Settings::get_bool_or("TimerGuard", true));
        GameMask::set_mode(&Settings::get("IrqMode"));
        // Live DPC/ISR runs only while a game is handled (LiveTick); the old per-processor hook is not used.
        NOISY_HOOK.set(None);
        self.live_irq_on.store(Settings::get_bool_or("LiveIrq", false), Ordering::SeqCst);
        self.probe_on.store(!rules && Settings::get_bool_or("WaitProbe", true), Ordering::SeqCst);
        Self::load_consents();
        self.live_irq_mask.store(false, Ordering::SeqCst); // the watch only reports; the game's cores are never changed
        let dyn_ = self.auto.dynamic();
        // 1.17.4-test1: every Auto component on its own switch; Top-5's ideal processors and priorities are on by
        // default on every processor since 1.17.4-test3 (AutoLogic::ideal_moves_default, prio_boost_default).
        let topo_now = TopoBuilder::live();
        dyn_.set_ideal(Settings::get_bool_or("Top5Ideal", AutoLogic::ideal_moves_default(topo_now.as_deref())));
        dyn_.set_prio(Settings::get_bool_or("Top5Prio", AutoLogic::prio_boost_default(topo_now.as_deref())));
        // 1.17.6-test2: the fixed layout (on by default in this test build: it is the experiment)
        dyn_.set_fixed_layout(Settings::get_bool_or("Top5Fixed", true));
        self.auto.set_threads_on(Settings::get_bool_or("AutoThreads", true));
        self.auto.set_game_class(!rules && Settings::get_bool_or("GameClassAbove", true));
        // Background programs are never lowered (owner 2026-12-09, test73: "it only harms"; the GameBgLower layer of
        // test69-72 is removed). A switch saved by test69-72 is cleared; Auto gives back anything still held.
        self.auto.set_auto_bg(false);
        if Settings::try_stored("GameBgLower") {
            let _ = Settings::reset("GameBgLower");
        }
        // The wait probe feeds Top-5's ranking and moves; with Top-5 passive (or off) a window every 10 s is enough.
        let passive = !self.auto.threads_on() || (!dyn_.ideal() && !dyn_.prio());
        self.waits.set_period_ms(if passive { ProbePolicy::PASSIVE_PERIOD_MS as u64 } else { ProbePolicy::PERIOD_MS as u64 });
        let mut mask_name = "auto".to_string();
        self.game_mask_value.store(0, Ordering::SeqCst);
        if let Some(topo) = TopoBuilder::live() {
            let info = Self::mask_info(&topo);
            mask_name = GameMask::manual_rule(&info);
            self.game_mask_value.store(info.final_, Ordering::SeqCst);
        }
        let watch_list: Vec<String> = watch.iter().map(|w| w.0.clone()).collect();
        let presets = self.presets();
        self.sys.configure(&presets, &watch_list, &Settings::load_aff_rules(), &mask_name, Settings::get_bool("SysPresets"));
        self.bg_on.store(!rules && Settings::get_bool("BgOn"), Ordering::SeqCst);
        self.auto.set_timer_res(false);
        let me = self.me.clone();
        self.auto.set_heat(Some(Arc::new(move |exe: &str| {
            let Some(h) = me.upgrade() else { return ("none".to_string(), "none".to_string()) };
            let p = h.presets();
            match p.ci_get(exe) {
                Some(v) if !v.builtin && v.enabled => (v.hot_first.clone(), v.hot_others.clone()),
                _ => ("none".to_string(), "none".to_string()),
            }
        })));
        self.soft.set_on(false);
        let mut list = CiSet::new();
        for x in Settings::watch_list(&Settings::get("ClosableList")) {
            list.ci_add(&x);
        }
        self.soft.set_list(list);
        self.auto.set_soft(Some(self.soft.clone()));
        self.burst.set_on(!rules && Settings::get_bool_or("BurstGuard", true));
        self.burst.set_soft(Settings::get_bool_or("BurstGuardSoft", true));
        if self.burst.state_path().is_none() {
            if let Ok(d) = Store::dir() {
                self.burst.set_state_path(Some(d.join("burstguard.json")));
                self.burst.recover_after_crash();
            }
        }
        self.auto.set_burst(Some(self.burst.clone()));
        let ms = Settings::get("ReapplyMs").trim().parse::<i32>().unwrap_or(10000);
        self.reapply_ticks.store((ms / 1000).clamp(1, 1000), Ordering::SeqCst);
    }

    fn set_busy_hook(&self) {
        let irq = self.irq.clone();
        BUSY_HOOK.set(Some(Arc::new(move |t: &Topo| irq.busy_cores_if_ready(Some(t)))));
    }

    // ---- live trace, wait probe --------------------------------------------------------------------------------

    /// Once a second on the worker: starts the live trace when a game is handled, stops it when none is.
    pub fn live_tick(&self) {
        self.probe_tick();
        let game = self.auto.game_pid() != 0 || self.auto.background_standalone();
        if !self.live_irq_on() || !game {
            if self.irq_hold.load(Ordering::SeqCst) {
                return;
            }
            BUSY_HOOK.set(None);
            if self.irq.available() {
                self.report_long();
                self.irq.pause();
            }
            self.irq_failed.store(false, Ordering::SeqCst);
            self.live_ticks.store(0, Ordering::SeqCst);
            return;
        }
        if !self.irq.available() && !self.irq_failed.load(Ordering::SeqCst) {
            self.irq_failed.store(!self.irq.start(), Ordering::SeqCst);
        }
        if !self.irq.available() {
            BUSY_HOOK.set(None);
            return;
        }
        if self.live_irq_mask() {
            self.set_busy_hook();
        } else {
            BUSY_HOOK.set(None);
        }
        let n = self.live_ticks.fetch_add(1, Ordering::SeqCst) + 1;
        if n % 60 == 0 {
            self.report_long();
        }
    }

    /// Once a second: the wait probe runs while Auto handles a game and feeds Dynamic Top-5 (waits, interrupt shares)
    /// and the burst guard (hard faults). Off or unavailable: Top-5 ranks by load only and the guard uses free memory.
    fn probe_tick(&self) {
        let pid = self.auto.game_pid();
        let dyn_ = self.auto.dynamic();
        let irq_shares = || -> Option<Arc<crate::auto::top5::IrqSharesFn>> {
            if self.irq.available() {
                let irq = self.irq.clone();
                Some(Arc::new(move || Some(irq.shares().to_vec())))
            } else {
                None
            }
        };
        if !self.probe_on() || pid == 0 {
            if self.waits.running() {
                self.waits.stop();
            }
            dyn_.set_wait_of(None);
            self.burst.set_game_hard_faults(None);
            dyn_.set_irq_shares(irq_shares());
            return;
        }
        if !self.waits.running() || self.waits.game_pid() != pid {
            self.waits.start(pid);
            if !self.waits.running() {
                self.probe_on.store(false, Ordering::SeqCst);
                AppLog::add_sev(lf!("Wait probe is not available: {0}", self.waits.error()), Sev::Warn);
                return;
            }
            AppLog::add(L::t("Wait probe: on (Top-5 ranks the game's threads by their waits too)"));
        }
        self.waits.tick();
        let w = self.waits.clone();
        dyn_.set_wait_of(Some(Arc::new(move |tid: u32| w.wait_p99_ms(tid))));
        dyn_.set_irq_shares(irq_shares());
        let w = self.waits.clone();
        self.burst.set_game_hard_faults(Some(Arc::new(move || w.hard_faults_per_sec())));
    }

    /// The latency watchdog: long DPCs/interrupts of the last minute, per driver, into the log.
    fn report_long(&self) {
        for (driver, lng, very_long, max_ms) in self.irq.take_long().into_iter().take(5) {
            if very_long > 0 {
                AppLog::add_sev(lf!("Driver latency: {0} — {1} time(s) 1 ms or longer, longest {2:0.00} ms (last minute)", driver, very_long, max_ms), Sev::Warn);
            } else if lng >= 5 {
                AppLog::add(lf!("Driver latency: {0} — {1} time(s) 0.5–1 ms, longest {2:0.00} ms (last minute)", driver, lng, max_ms));
            }
        }
    }

    pub fn set_watched(&self, exe: &str, on: bool) {
        let mut list = Settings::watch();
        list.retain(|x| !crate::base::ci::eq(x, exe));
        if on {
            list.push(exe.to_string());
        }
        let _ = Settings::set_watch(&list);
        self.configure();
        AppLog::add(if on { lf!("{0} added to the watchlist", exe) } else { lf!("{0} removed from the watchlist", exe) });
    }

    pub fn eligibility(&self, exe: &str) -> Option<String> {
        let names: Vec<String> = self.engine.processes_now().values().map(|v| v.0.clone()).collect();
        Guard::eligibility(exe, Some(&self.watch()), Some(&names))
    }

    /// For a stopwatch-like measure (C# Stopwatch.GetTimestamp pairs).
    pub fn time_ms<R>(f: impl FnOnce() -> R) -> (R, f64) {
        let t = Instant::now();
        let r = f();
        (r, t.elapsed().as_secs_f64() * 1000.0)
    }
}

// ---- GPU overclock (static parts of Hub.cs) ------------------------------------------------------------------------

pub fn gpu_oc_apply(core_khz: i32, mem_khz: i32, volt_pct: i32, guard: bool, power_pct: i32, volt_mv: i32) -> Vec<String> {
    let mut list = Vec::new();
    if guard {
        let _ = Settings::set("GpuOcAppliedUtc", &now_utc().to_o());
    }
    if GpuOc::detect() == GpuOc::AMD {
        return amd_apply(core_khz / 1000, mem_khz / 1000, volt_pct, power_pct, volt_mv);
    }
    let num = NvOc::set_voltage(volt_pct);
    list.push(match num {
        Some(v) => lf!("Voltage boost: {0}%", v),
        None => lf!("Voltage boost: {0}", NvOc::error()),
    });
    let num2 = NvOc::set(0, core_khz);
    list.push(match num2 {
        Some(v) => lf!("Core clock offset: {0:+0;-0;0} MHz", v / 1000),
        None => lf!("Core clock: {0}", NvOc::error()),
    });
    let num3 = NvOc::set(4, mem_khz);
    list.push(match num3 {
        Some(v) => lf!("Memory clock offset: {0:+0;-0;0} MHz", v / 1000),
        None => lf!("Memory clock: {0}", NvOc::error()),
    });
    list
}

/// The AMD write: one apply through the driver, then one line per value with what is in force (read back).
fn amd_apply(core_mhz: i32, mem_mhz: i32, volt_pct: i32, power_pct: i32, volt_mv: i32) -> Vec<String> {
    let mut list = Vec::new();
    let Some(s) = AmdOc::apply(core_mhz, mem_mhz, power_pct, volt_mv) else {
        list.push(lf!("GPU overclock: {0}", AmdOc::error()));
        return list;
    };
    if s.core.editable {
        list.push(lf!("Core clock offset: {0:+0;-0;0} MHz", s.core.offset()));
    }
    if s.mem.editable {
        list.push(lf!("Memory clock offset: {0:+0;-0;0} MHz", s.mem.offset()));
    }
    if s.power.editable {
        list.push(lf!("Power limit: {0:+0;-0;0} %", s.power.offset()));
    }
    if s.volt.editable {
        list.push(lf!("Voltage offset: {0:+0;-0;0} mV", s.volt.offset()));
    }
    if volt_pct > 0 {
        list.push(L::t("This graphics card or driver does not offer a voltage boost").to_string());
    }
    let err = AmdOc::error();
    if !err.is_empty() {
        list.push(lf!("GPU overclock: {0}", err));
    }
    list
}

/// The saved profiles; the "apply at start" values of 1.12 and older become a profile the first time.
pub fn gpu_profiles_load() -> GpuProfiles {
    let exists = match GpuProfiles::file_path() {
        Ok(p) => p.exists(),
        Err(_) => true, // the state folder cannot be used: nothing is migrated (or saved)
    };
    let mut g = GpuProfiles::load(None);
    if GpuOcLogic::migrate(
        Some(&mut g),
        exists,
        Settings::get_bool("GpuOcAtStart"),
        Settings::get_int("GpuOcCoreKHz", 0),
        Settings::get_int("GpuOcMemKHz", 0),
        Settings::get_int("GpuOcVoltPct", 0),
        L::t("Saved values"),
    ) && g.save(None).is_ok()
    {
        let _ = Settings::set_bool("GpuOcAtStart", false);
    }
    g
}

/// The "apply at start" mark of a version before 1.15.0 Test 1.3 (GpuProfiles.Confirm): asked once, in this
/// administrator window (other programs of the user cannot click it), with the profile's values shown. Yes keeps the
/// mark (the start below then applies the profile, with the usual crash guard); No, or closing the question, drops
/// it. The profile stays in the list either way. Asked only while GPU overclocking is turned on.
fn ask_old_start_mark(g: &mut GpuProfiles) {
    let Some(p) = g.confirm_profile().cloned() else { return };
    if !Flags::open("gpu-oc") {
        return;
    }
    let text = lf!("Toolbox has moved its data into the protected folder.\n\nIn the previous version the GPU profile \"{0}\" (core {1:+0;-0;0} MHz, memory {2:+0;-0;0} MHz, voltage boost {3} %) was applied at every start. Keep applying it at start?\n\nYes: apply it now and at every start. No: do not apply it at start (the profile stays in the list).", &p.name, p.core_mhz, p.mem_mhz, p.volt_pct);
    let yes = super::win::ask_yes_no(&text, L::t("Domain OS Toolbox: GPU profile"), false);
    g.set_at_start(if yes { Some(p.name.as_str()) } else { None });
    match g.save(None) {
        Ok(()) => AppLog::add(if yes {
            lf!("GPU profile \"{0}\": apply at start kept (confirmed after the update)", &p.name)
        } else {
            lf!("GPU profile \"{0}\": apply at start off (answered after the update)", &p.name)
        }),
        Err(e) => AppLog::add_sev(lf!("GPU overclock: {0}", e), Sev::Warn),
    }
}
