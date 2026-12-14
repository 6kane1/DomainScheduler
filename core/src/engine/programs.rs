//! Own cores for single programs (the "Programs" tool): a hard affinity for the programs of the user's list, only
//! while a game runs. Off by default (the list is empty). When the game closes, or a program leaves the list, its
//! affinity goes back. The gate of the engine applies as everywhere (protected, security and anti-cheat processes
//! are refused, and games under an anti-cheat also with the user's consent: that one is for the game optimizer), and
//! the game and this program are never taken.
//!
//! Windows gives a new process the affinity of its parent, so what a program of the list starts during the game is
//! born on the same few cores. A child of the list gets the parent's original affinity as its own (it goes back to
//! that after the game); any other child gets it back at once.

use crate::base::ci;
use crate::base::model::{ApplyOptions, Preset};
use crate::engine::engine::Engine;
use crate::engine::guard::Guard;
use std::sync::{Arc, Mutex, RwLock};

pub struct Programs {
    engine: Arc<Engine>,
    rules: RwLock<Vec<(String, u64)>>,
    held: Mutex<Vec<Held>>,
    /// Children outside the list that were looked at (their own children inherit the same way).
    freed: Mutex<Vec<Held>>,
}

/// A process that is (or was born) on the cores of the list, and what it had before.
#[derive(Clone)]
struct Held {
    pid: u32,
    exe: String,
    /// every mask it had from here (the list can change during the game)
    masks: Vec<u64>,
    original: u64,
    created: i64,
}

impl Programs {
    pub fn new(engine: Arc<Engine>) -> Programs {
        Programs { engine, rules: RwLock::new(Vec::new()), held: Mutex::new(Vec::new()), freed: Mutex::new(Vec::new()) }
    }

    /// The list: program name and the mask of its processors (a zero mask is dropped).
    pub fn set_rules(&self, rules: Vec<(String, u64)>) {
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = rules.into_iter().filter(|(_, m)| *m != 0).collect();
    }

    pub fn rules(&self) -> Vec<(String, u64)> {
        self.rules.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Programs that hold an affinity of the list now.
    pub fn held(&self) -> usize {
        self.held.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// One pass (every 2 s from the worker). `game` = the running game, 0 = none: everything goes back.
    /// Returns how many programs were given back in this pass.
    pub fn drive(&self, game: u32, own: u32) -> usize {
        let rules = self.rules();
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let mut freed = self.freed.lock().unwrap_or_else(|e| e.into_inner());
        let mut back = 0;
        if game == 0 || rules.is_empty() {
            for h in held.drain(..) {
                self.engine.revert(h.pid);
                back += 1;
            }
            freed.clear();
            return back;
        }
        // a program taken off the list gives its cores back
        let mut keep = Vec::new();
        for h in held.drain(..) {
            if rules.iter().any(|(r, _)| ci::eq(r, &h.exe)) {
                keep.push(h);
            } else {
                self.engine.revert(h.pid);
                back += 1;
            }
        }
        *held = keep;
        // the affinity and nothing else: the priority class and the rest stay as the program has them
        let cores_only = Preset { class: String::new(), io: String::new(), mem: String::new(), eco: String::new(), ..Default::default() };
        let procs = self.engine.processes_now();
        for (pid, p) in procs.iter() {
            if *pid == 0 || *pid == 4 || *pid == game || *pid == own || Guard::is_denied(&p.0) {
                continue;
            }
            let parent = held.iter().chain(freed.iter()).find(|h| h.pid == p.1 && p.1 != 0 && h.pid != *pid).cloned();
            let Some((_, mask)) = rules.iter().find(|(r, _)| ci::eq(r, &p.0)) else {
                if let Some(from) = parent.filter(|_| !freed.iter().any(|f| f.pid == *pid)) {
                    self.engine.release_inherited_affinity(*pid, &p.0, &from.masks, from.original, from.created);
                    freed.push(Held { pid: *pid, exe: p.0.clone(), ..from });
                }
                continue;
            };
            let rep = self.engine.apply_auto(*pid, &cores_only, 0, &ApplyOptions { aff_mask: *mask, ..Default::default() });
            if !rep.failures.is_empty() {
                continue;
            }
            if let Some(h) = held.iter_mut().find(|h| h.pid == *pid) {
                if !h.masks.contains(mask) {
                    h.masks.push(*mask);
                }
                continue;
            }
            let Some((mut original, created)) = self.engine.original_affinity(*pid) else { continue };
            // the parent, or (it may be gone already) another process of the same program
            let from = parent.iter().chain(held.iter().filter(|h| ci::eq(&h.exe, &p.0))).find(|h| h.masks.contains(&original) && h.original != original);
            if let Some(from) = from {
                original = from.original;
                self.engine.adopt_affinity(*pid, original);
            }
            held.push(Held { pid: *pid, exe: p.0.clone(), masks: vec![*mask], original, created });
        }
        held.retain(|h| procs.contains_key(&h.pid));
        freed.retain(|h| procs.contains_key(&h.pid));
        back
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::engine::guard::{Guard, Op, NO_RUNNING};
    use crate::engine::sys_layer::tests::{hooks_on, system};

    /// The fake system: cs2 500, discord 600, csrss 700. Discord gets its own cores only while the game runs; the
    /// game, a program outside the list and a refused system process are never written; everything goes back when
    /// the game closes or the program leaves the list.
    #[test]
    fn a_program_of_the_list_gets_its_cores_only_while_the_game_runs() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = system();
        let e = Arc::new(Engine::new(f.clone()));
        e.set_gate_hook(Some(Arc::new(|_pid, exe: &str| Guard::gate(exe, Op::Process, false, NO_RUNNING))));
        let aff = |pid: u32| f.lock().procs[&pid].aff;
        let (d0, g0, c0) = (aff(600), aff(500), aff(700));
        let p = Programs::new(e.clone());
        p.drive(500, 1);
        assert_eq!((d0, 0), (aff(600), p.held()), "an empty list: nothing is written");
        p.set_rules(vec![("Discord.exe".into(), 0b11), ("cs2.exe".into(), 0b1), ("csrss.exe".into(), 0b1)]);
        p.drive(0, 1);
        assert_eq!(d0, aff(600), "no game: nothing is written");
        p.drive(500, 1);
        assert_eq!(0b11, aff(600), "the program of the list is on its cores");
        assert_eq!(g0, aff(500), "the game is never taken by this list");
        assert_eq!(c0, aff(700), "a system process is refused");
        assert_eq!(1, p.held());
        p.set_rules(vec![("other.exe".into(), 0b1)]);
        assert_eq!(1, p.drive(500, 1));
        assert_eq!(d0, aff(600), "taken off the list: the cores go back");
        p.set_rules(vec![("discord.exe".into(), 0b11)]);
        p.drive(500, 1);
        assert_eq!(0b11, aff(600));
        assert_eq!(1, p.drive(0, 1));
        assert_eq!((d0, 0), (aff(600), p.held()), "the game closed: everything goes back");
    }

    /// A child is born with the affinity of its parent (13.12.2026, audit B3). One of the list goes back to the parent's
    /// original cores after the game, one that is not on the list gets them back at once, and so do their children.
    #[test]
    fn programs_started_by_a_pinned_one_do_not_keep_its_cores() {
        use crate::native::fake::P;
        let _g = static_hooks();
        let _b = hooks_on();
        let f = system();
        let e = Arc::new(Engine::new(f.clone()));
        let saved = Arc::new(Mutex::new(Vec::new()));
        let (e2, s2) = (Arc::downgrade(&e), saved.clone());
        e.set_before_mutate(Some(Arc::new(move || s2.lock().unwrap().push(e2.upgrade().unwrap().export()))));
        let born = |pid: u32, name: &str, parent: u32, aff: u64| {
            f.lock().procs.insert(pid, P { name: name.into(), created: pid as i64, parent, aff, ..Default::default() });
        };
        let aff = |pid: u32| f.lock().procs[&pid].aff;
        const ALL: u64 = 0xFFFF;
        born(600, "steam.exe", 2, ALL);
        born(610, "chrome.exe", 2, ALL);
        let p = Programs::new(e.clone());
        p.set_rules(vec![("steam.exe".into(), 0xF000), ("chrome.exe".into(), 0x0F00)]);
        p.drive(500, 1);
        assert_eq!((0xF000, 0x0F00), (aff(600), aff(610)));
        born(620, "chrome.exe", 610, 0x0F00); // a new tab
        born(630, "chrome.exe", 999, 0x0F00); // a tab whose parent is gone
        born(640, "chrome.exe", 600, 0xF000); // the browser started from Steam
        born(650, "second.exe", 600, 0xF000); // a second game started from Steam
        born(651, "helper.exe", 650, 0xF000); // its own child
        born(660, "own.exe", 600, 0x3); // a child that chose its cores itself
        born(670, "RustClient.exe", 600, 0xF000); // under an anti-cheat: never opened from here
        p.drive(500, 1);
        assert_eq!([0x0F00; 3], [aff(620), aff(630), aff(640)]);
        assert_eq!([ALL, ALL, 0x3, 0xF000], [aff(650), aff(651), aff(660), aff(670)]);
        assert!(!f.lock().opened_pids.contains(&670));
        {
            let s = saved.lock().unwrap().last().cloned().unwrap();
            assert!(s.procs.iter().all(|x| x.aff == ALL && x.aff_set && !x.prio_set), "the saved session has the real values: {:?}", s.procs);
        }
        // looked at once only
        let opens = f.lock().opened_pids.iter().filter(|x| **x == 650).count();
        p.drive(500, 1);
        assert_eq!(opens, f.lock().opened_pids.iter().filter(|x| **x == 650).count());
        // the game closed
        p.drive(0, 1);
        for pid in [600, 610, 620, 630, 640] {
            assert_eq!(ALL, aff(pid), "{pid}");
        }
        assert!(!e.pending());
    }

    /// The tool gives cores and nothing else: the class a program sets for itself stays, also after the game.
    #[test]
    fn a_program_of_the_list_keeps_its_own_priority_class() {
        let _g = static_hooks();
        let _b = hooks_on();
        let f = system();
        let e = Arc::new(Engine::new(f.clone()));
        let now = || {
            let s = f.lock();
            (s.procs[&600].cls, s.procs[&600].aff)
        };
        f.lock().procs.get_mut(&600).unwrap().cls = 64;
        let p = Programs::new(e.clone());
        p.set_rules(vec![("discord.exe".into(), 0b11)]);
        p.drive(500, 1);
        assert_eq!((64, 0b11), now());
        f.lock().procs.get_mut(&600).unwrap().cls = 16384;
        p.drive(500, 1);
        p.drive(0, 1);
        assert_eq!((16384, u64::MAX), now());
    }
}
