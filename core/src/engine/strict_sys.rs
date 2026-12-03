//! 1.17.4-test2, setting "SysThreadsStrict" (off by default, marked "testing"): while
//! Auto handles a game, the strict system-thread profile (`ThreadIni::load_strict`, res/lang/threads_strict.ini) is
//! applied to the running system and helper programs: thread priorities by start module or thread name, many of them
//! idle, and dynamic priority boost off for the processes of its [DISABLEBOOST] list. Every `PERIOD_MS` the pass runs
//! again and takes the processes whose thread set changed (new threads).
//!
//! It is a second [`SysLayer`] with its own presets, so every write goes through `Engine::apply`: the anti-cheat and
//! system-critical gate, protected processes skipped, baselines taken before the first write and saved to the
//! crash-safe session. On top of that the profile itself never holds a forbidden process (`ThreadIni::
//! strict_forbidden`), the game and this program are skipped, and nothing is raised.
//!
//! Everything goes back (`release`) when the game ends, Auto goes off, the switch goes off or the program is paused:
//! `Engine::revert` of every process the layer handled. That also puts back what the background layer lowered in
//! those processes; while Auto stays on, its next background pass lowers them again.

use super::engine::Engine;
use super::sys_layer::SysLayer;
use super::thread_ini::ThreadIni;
use crate::base::app_log::{AppLog, Sev};
use crate::base::ci::{self, CiMap, CiMapExt};
use crate::base::hooks::lock;
use crate::base::model::Preset;
use crate::base::time::DateTime;
use crate::lf;
use indexmap::IndexSet;
use std::sync::{Arc, Mutex};

struct St {
    active: bool,
    last: DateTime,
    /// every process the layer applied something to in this game session
    touched: IndexSet<u32>,
    /// processes handled and passes run in this game session (for the log line at the end)
    handled: i32,
    passes: i32,
}

/// The strict system-thread layer.
pub struct StrictSys {
    e: Arc<Engine>,
    layer: SysLayer,
    exes: Vec<String>,
    /// programs of the profile the user switched off: (wanted, in force)
    off: Mutex<(Vec<String>, Vec<String>)>,
    st: Mutex<St>,
}

impl StrictSys {
    /// The pass runs this often while a game is handled (the profile's own `sleep`).
    pub const PERIOD_MS: i32 = 2000;
    /// Processes taken per pass: the profile is spread over several passes, so the worker is never held for long.
    pub const BATCH: usize = 4;

    pub fn new(engine: Arc<Engine>) -> Self {
        Self::with(engine, &ThreadIni::load_strict().presets)
    }

    /// With a given profile (tests). The presets are taken as built-in ones of a layer that is always enabled.
    pub fn with(engine: Arc<Engine>, presets: &CiMap<Preset>) -> Self {
        let mut own: CiMap<Preset> = CiMap::new();
        for p in presets.values() {
            if ThreadIni::strict_forbidden(&p.exe) {
                continue; // never, whatever the caller hands over
            }
            let mut c = p.clone();
            c.builtin = true;
            c.enabled = true;
            c.class.clear();
            c.io.clear();
            c.mem.clear();
            c.eco.clear();
            own.ci_insert(&p.exe, c);
        }
        let layer = SysLayer::new(engine.clone());
        let none: [&str; 0] = [];
        layer.configure(&own, &none, &CiMap::new(), "auto", true);
        layer.set_batch(true);
        layer.set_batch_limit(Self::BATCH);
        let exes = own.values().map(|p| p.exe.clone()).collect();
        StrictSys { e: engine, layer, exes, off: Mutex::new((Vec::new(), Vec::new())), st: Mutex::new(St { active: false, last: DateTime::MIN, touched: IndexSet::new(), handled: 0, passes: 0 }) }
    }

    /// The processes of the profile (exe names): the ordinary preset layer leaves them alone while this one is active.
    pub fn exes(&self) -> &[String] {
        &self.exes
    }

    /// Programs of the profile that are left alone. A change takes hold at the next pass: everything goes back first,
    /// the pass after it applies the profile without them.
    pub fn set_off(&self, exes: &[String]) {
        let mut v: Vec<String> = exes.iter().map(|x| ci::lower(x)).collect();
        v.sort();
        v.dedup();
        lock(&self.off).0 = v;
    }

    pub fn active(&self) -> bool {
        lock(&self.st).active
    }

    /// True when a pass is due: never run in this session, or `PERIOD_MS` has passed.
    pub fn due(last: DateTime, now: DateTime) -> bool {
        last == DateTime::MIN || (now - last).total_ms() >= Self::PERIOD_MS as f64
    }

    /// Once a second from the worker. `on` = the switch is on, Auto handles a game (`game`, never touched here) and
    /// the program is not paused; `own` = this program's process. Returns the number of processes a pass applied
    /// (0 when none ran), or the negative number of values put back when the layer was released.
    pub fn drive(&self, on: bool, game: u32, own: u32, now: DateTime) -> i32 {
        if game == 0 {
            return -self.release();
        }
        self.drive_any(on, game, own, now)
    }

    /// The same, with or without a game (`game` 0 = none runs): the mode "always while on".
    pub fn drive_any(&self, on: bool, game: u32, own: u32, now: DateTime) -> i32 {
        if !on {
            return -self.release();
        }
        {
            let mut off = lock(&self.off);
            if off.0 != off.1 {
                off.1 = off.0.clone();
                self.layer.set_yield_to(&off.1);
                drop(off);
                if self.active() {
                    return -self.release(); // what a program switched off had comes back now
                }
            }
        }
        let first = {
            let mut st = lock(&self.st);
            let first = !st.active;
            if first {
                st.active = true;
                st.last = DateTime::MIN;
                st.touched.clear();
                st.handled = 0;
                st.passes = 0;
            }
            if !Self::due(st.last, now) {
                return 0;
            }
            st.last = now;
            first
        };
        if first {
            self.layer.forget();
            AppLog::add_sev(
                lf!("System threads: on ({0} programs in the profile, re-applied every {1} s)", self.exes.len() as i32, Self::PERIOD_MS / 1000),
                Sev::Info,
            );
        }
        // This program is never lowered by its own profile; the game belongs to Auto.
        let n = self.layer.pass_skipping(game, own);
        let mut st = lock(&self.st);
        for pid in self.layer.handled() {
            st.touched.insert(pid);
        }
        st.passes += 1;
        st.handled += n;
        n
    }

    /// Puts back everything the layer changed; returns the number of values written back. Safe to call at any time.
    pub fn release(&self) -> i32 {
        let (touched, handled, passes) = {
            let mut st = lock(&self.st);
            if !st.active {
                return 0;
            }
            st.active = false;
            st.last = DateTime::MIN;
            (std::mem::take(&mut st.touched), st.handled, st.passes)
        };
        let changed = self.e.changed_pids();
        let mut n = 0;
        for pid in touched {
            if changed.contains(&pid) {
                n += self.e.revert(pid);
            }
        }
        self.layer.forget();
        AppLog::add_sev(lf!("System threads: off, {0} values put back ({1} passes, {2} programs handled)", n, passes, handled), Sev::Info);
        n
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::model::ModRange;
    use crate::base::time::Kind;
    use crate::engine::guard::{Guard, Op, NO_RUNNING};
    use crate::engine::sys_layer::tests::{hooks_off, hooks_on, system};
    use crate::native::fake::{FakeNative, P, T};

    pub(crate) fn t0() -> DateTime {
        DateTime::from_parts(2026, 12, 1, 12, 0, 0, Kind::Utc).unwrap()
    }

    /// The fake system of the preset-layer tests (cs2 500, discord 600 with a voice thread, csrss 700) plus Explorer
    /// (800), the window manager (810), a protected svchost (820), winlogon (830), audiodg (840), an anti-cheat
    /// service (850) and this program (1).
    pub(crate) fn world() -> Arc<FakeNative> {
        let f = system();
        {
            let mut s = f.lock();
            let m = |base: u64, name: &str| ModRange { base, size: 0x1000, name: name.to_string() };
            s.threads.insert(603, T { pid: 600, born: 3, start: 0x9020, desc: "CrBrowserMain".into(), ..Default::default() });
            s.procs.insert(800, P { name: "explorer.exe".into(), created: 8, mods: vec![m(0x1000, "ntdll.dll"), m(0x3000, "InputHost.dll"), m(0x5000, "explorer.exe")], ..Default::default() });
            s.threads.insert(801, T { pid: 800, born: 1, start: 0x1010, ..Default::default() }); // ntdll.dll: -1, boost off
            s.threads.insert(802, T { pid: 800, born: 2, start: 0x3010, prio: 1, ..Default::default() }); // InputHost.dll: idle
            s.threads.insert(803, T { pid: 800, born: 3, start: 0x5010, prio: 2, ..Default::default() }); // explorer.exe itself: no rule
            s.procs.insert(810, P { name: "dwm.exe".into(), created: 9, mods: vec![m(0x1000, "uDWM.dll"), m(0x3000, "dwmcore.dll")], ..Default::default() });
            s.threads.insert(811, T { pid: 810, born: 1, start: 0x1010, prio: 2, ..Default::default() }); // uDWM.dll: idle
            s.threads.insert(812, T { pid: 810, born: 2, start: 0x3010, prio: 1, ..Default::default() }); // dwmcore.dll: -1
            s.procs.insert(820, P { name: "svchost.exe".into(), created: 10, protected: true, mods: vec![m(0x1000, "svchost.exe")], ..Default::default() });
            s.threads.insert(821, T { pid: 820, born: 1, start: 0x1010, ..Default::default() });
            s.procs.insert(830, P { name: "winlogon.exe".into(), created: 11, mods: vec![m(0x1000, "winlogon.exe")], ..Default::default() });
            s.threads.insert(831, T { pid: 830, born: 1, start: 0x1010, ..Default::default() });
            s.procs.insert(840, P { name: "audiodg.exe".into(), created: 12, mods: vec![m(0x1000, "audiodg.exe")], ..Default::default() });
            s.threads.insert(841, T { pid: 840, born: 1, start: 0x1010, ..Default::default() });
            s.procs.insert(850, P { name: "FACEITService.exe".into(), created: 13, ..Default::default() });
            s.threads.insert(851, T { pid: 850, born: 1, ..Default::default() });
            s.procs.insert(1, P { name: "explorer.exe".into(), created: 14, mods: vec![m(0x1000, "ntdll.dll")], ..Default::default() }); // stands for this program
            s.threads.insert(2, T { pid: 1, born: 1, start: 0x1010, ..Default::default() });
        }
        f
    }

    pub(crate) fn engine(f: &Arc<FakeNative>) -> Arc<Engine> {
        let e = Arc::new(Engine::new(f.clone()));
        e.set_gate_hook(Some(Arc::new(|_pid, exe: &str| Guard::gate(exe, Op::Process, false, NO_RUNNING))));
        e
    }

    /// (priority, thread boost off) of every thread and (process boost off) of every process.
    pub(crate) fn picture(f: &FakeNative) -> (Vec<(u32, i32, bool)>, Vec<(u32, bool, u32)>) {
        let s = f.lock();
        (s.threads.iter().map(|(k, t)| (*k, t.prio, t.boost_disabled)).collect(), s.procs.iter().map(|(k, p)| (*k, p.boost_disabled, p.cls)).collect())
    }

    #[test]
    fn strict_profile_lowers_only_what_it_may_and_everything_goes_back() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = world();
        let e = engine(&f);
        let before = picture(&f);
        let strict = StrictSys::new(e.clone());
        assert!(strict.exes().iter().any(|x| x.eq_ignore_ascii_case("explorer.exe")));
        assert!(!strict.exes().iter().any(|x| ThreadIni::strict_forbidden(x)));

        // off, or no game: nothing at all
        assert_eq!(0, strict.drive(false, 500, 1, t0()));
        assert_eq!(0, strict.drive(true, 0, 1, t0()));
        assert_eq!(0, f.lock().writes);
        assert!(!strict.active());

        // a game is handled: the profile is applied
        assert!(strict.drive(true, 500, 1, t0()) >= 3);
        assert!(strict.active());
        {
            let s = f.lock();
            assert_eq!((-1, true), (s.threads[&801].prio, s.threads[&801].boost_disabled)); // explorer ntdll.dll, -1, disableboost
            assert_eq!(-15, s.threads[&802].prio); // InputHost.dll: idle
            assert_eq!(2, s.threads[&803].prio); // no rule: untouched
            assert!(s.procs[&800].boost_disabled); // [DISABLEBOOST] explorer
            assert_eq!(-15, s.threads[&811].prio); // dwm uDWM.dll
            assert_eq!(-1, s.threads[&812].prio);
            assert_eq!(-1, s.threads[&601].prio); // discord_voice.node
            assert_eq!(-1, s.threads[&603].prio); // *CrBrowserMain*
            assert!(s.procs[&600].boost_disabled);
            // the game, this program, protected, forbidden and anti-cheat processes: nothing
            for t in s.threads.values().filter(|t| [500, 1, 820, 830, 840, 850, 700].contains(&t.pid)) {
                assert_eq!((0, false), (t.prio, t.boost_disabled), "pid {}", t.pid);
            }
            for pid in [500u32, 1, 820, 830, 840, 850, 700] {
                assert!(!s.procs[&pid].boost_disabled, "pid {}", pid);
            }
            for pid in [830u32, 840, 850, 700] {
                assert!(!s.opened_pids.contains(&pid), "pid {} was opened", pid);
            }
            assert!(s.procs.values().all(|p| p.cls == 32)); // no priority class is changed
        }
        // the baselines are in the session a crash restore would read (boost and priorities)
        let sess = e.export();
        assert!(sess.procs.iter().any(|p| p.pid == 800 && p.boost_set && !p.boost_disabled));
        assert!(sess.threads.iter().any(|t| t.tid == 802 && t.prio_set && t.prio == 1));

        // within the period nothing runs; an unchanged system costs no write after it
        let (writes, opens) = {
            let s = f.lock();
            (s.writes, s.process_opens)
        };
        assert_eq!(0, strict.drive(true, 500, 1, t0().add_seconds(1.0)));
        assert_eq!(opens, f.lock().process_opens);
        assert_eq!(0, strict.drive(true, 500, 1, t0().add_seconds(2.0)));
        assert_eq!(writes, f.lock().writes);
        // a new thread is caught by the next pass (2 s later), not before
        f.lock().threads.insert(804, T { pid: 800, born: 4, start: 0x3020, ..Default::default() });
        assert_eq!(0, strict.drive(true, 500, 1, t0().add_seconds(3.0)));
        assert_eq!(0, f.lock().threads[&804].prio);
        assert_eq!(1, strict.drive(true, 500, 1, t0().add_seconds(4.0)));
        assert_eq!(-15, f.lock().threads[&804].prio);

        // the game ends (or the switch goes off): everything is as it was
        assert!(strict.drive(true, 0, 1, t0().add_seconds(5.0)) < 0);
        assert!(!strict.active());
        f.lock().threads.shift_remove(&804);
        assert_eq!(before, picture(&f));
        assert!(!e.pending());
        assert_eq!(0, strict.release()); // again: nothing left to do

        // on again, then Auto's own revert of everything: also back, and the release afterwards writes nothing
        strict.drive(true, 500, 1, t0().add_seconds(8.0));
        assert_eq!(-15, f.lock().threads[&811].prio);
        e.revert_all();
        assert_eq!(before, picture(&f));
        let writes = f.lock().writes;
        strict.drive(false, 0, 1, t0().add_seconds(31.0));
        assert_eq!(writes, f.lock().writes);
        hooks_off();
    }

    /// A program of the profile is switched off and on while the optimizer works: what it had goes back, the rest of
    /// the profile stays, nothing else is touched.
    #[test]
    fn one_program_can_be_switched_off_and_on_again() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = world();
        let e = engine(&f);
        let before = picture(&f);
        let strict = StrictSys::new(e.clone());
        let run = |from: i32| (0..8).for_each(|k| { strict.drive(true, 500, 1, t0().add_seconds(2.0 * (from + k) as f64)); });
        let prio = |t: u32| f.lock().threads[&t].prio;
        run(0);
        assert_eq!((-15, -1, -15), (prio(811), prio(812), prio(802)));
        strict.set_off(&["DWM.exe".to_string()]);
        run(10);
        assert_eq!((2, 1, -15), (prio(811), prio(812), prio(802)), "dwm.exe is as it was, explorer.exe still lowered");
        strict.set_off(&[]);
        run(20);
        assert_eq!((-15, -1, -15), (prio(811), prio(812), prio(802)));
        strict.drive(false, 500, 1, t0().add_seconds(90.0));
        assert_eq!(before, picture(&f));
        // switched off before the first pass: never touched at all
        strict.set_off(&["dwm.exe".to_string()]);
        run(60);
        assert_eq!((2, 1, -15), (prio(811), prio(812), prio(802)));
        strict.drive(false, 500, 1, t0().add_seconds(200.0));
        assert_eq!(before, picture(&f));
        hooks_off();
    }

    /// The mode "always while on": the profile works without a game, a game that starts and ends in between is never
    /// touched, and everything goes back when the switch goes off.
    #[test]
    fn always_mode_works_without_a_game_and_puts_everything_back() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = world();
        let e = engine(&f);
        let before = picture(&f);
        let strict = StrictSys::new(e.clone());
        let at = |s: f64| t0().add_seconds(s);
        assert_eq!(0, strict.drive_any(false, 0, 1, at(0.0)));
        assert!(strict.drive_any(true, 0, 1, at(0.0)) > 0, "no game: the profile is applied");
        for k in 1..6 {
            strict.drive_any(true, 0, 1, at(2.0 * k as f64));
        }
        assert_eq!(-15, f.lock().threads[&811].prio);
        for k in 6..12 {
            strict.drive_any(true, 500, 1, at(2.0 * k as f64)); // a game of the list starts
        }
        assert!(strict.active());
        {
            let s = f.lock();
            assert!(s.threads.values().filter(|t| t.pid == 500).all(|t| t.prio == 0), "the game is not touched");
            assert_eq!(0, s.threads[&851].prio, "nor an anti-cheat");
            assert!(!s.opened_pids.contains(&850));
        }
        strict.drive_any(true, 0, 1, at(30.0)); // the game ended: still on
        assert!(strict.active());
        assert_eq!(-15, f.lock().threads[&811].prio);
        assert!(strict.drive_any(false, 0, 1, at(40.0)) < 0);
        assert_eq!(before, picture(&f));
        assert!(!e.pending());
        hooks_off();
    }

    #[test]
    fn a_crash_while_the_strict_profile_is_applied_is_restored_from_the_session() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = world();
        let e = engine(&f);
        let before = picture(&f);
        let saved: Arc<Mutex<Vec<crate::engine::session::SessionData>>> = Arc::new(Mutex::new(Vec::new()));
        // the session as the controller writes it: before every first change
        let (e2, s2) = (Arc::downgrade(&e), saved.clone());
        e.set_before_mutate(Some(Arc::new(move || {
            if let Some(e) = e2.upgrade() {
                lock(&s2).push(e.export());
            }
        })));
        let strict = StrictSys::new(e.clone());
        strict.drive(true, 500, 1, t0());
        assert_ne!(before, picture(&f));
        // one session write per process and one per process with threads, not one per thread
        let writes = lock(&saved).len();
        assert!((1..=12).contains(&writes), "{} session writes", writes);
        let last = lock(&saved).last().cloned().unwrap();
        assert!(!last.clean_shutdown);
        // the program dies here; the next start reads the session with a fresh engine
        let e_new = engine(&f);
        assert!(e_new.restore_session(Some(&last)) > 0);
        assert_eq!(before, picture(&f));
        hooks_off();
    }

    #[test]
    fn the_period_is_two_seconds_and_a_forbidden_preset_handed_over_is_dropped() {
        assert_eq!(2000, StrictSys::PERIOD_MS);
        assert!(StrictSys::due(DateTime::MIN, t0()));
        assert!(!StrictSys::due(t0(), t0().add_seconds(1.9)));
        assert!(StrictSys::due(t0(), t0().add_seconds(2.0)));
        let _g = static_hooks();
        let _b = hooks_on();
        let f = world();
        let e = engine(&f);
        let text = "[winlogon]\nmodule=winlogon.exe,-15\n[audiodg]\nmodule=audiodg.exe,-15\n[explorer]\nmodule=InputHost.dll,-15\n";
        // even a profile parsed the ordinary way (no filter) is filtered again by the layer
        let strict = StrictSys::with(e.clone(), &ThreadIni::parse(text).presets);
        assert_eq!(vec!["explorer.exe".to_string()], strict.exes().to_vec());
        strict.drive(true, 500, 1, t0());
        let s = f.lock();
        assert_eq!(-15, s.threads[&802].prio);
        assert_eq!((0, 0), (s.threads[&831].prio, s.threads[&841].prio));
        assert!(!s.opened_pids.contains(&830) && !s.opened_pids.contains(&840));
        drop(s);
        strict.release();
        assert_eq!(1, f.lock().threads[&802].prio);
        hooks_off();
    }
}
