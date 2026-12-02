//! Own cores for single programs (the "Programs" tool): a hard affinity for the programs of the user's list, only
//! while a game runs. Off by default (the list is empty). When the game closes, or a program leaves the list, its
//! affinity goes back. The gate of the engine applies as everywhere (protected, security and anti-cheat processes
//! are refused), and the game and this program are never taken.

use crate::base::ci;
use crate::base::model::{ApplyOptions, Preset};
use crate::engine::engine::Engine;
use std::sync::{Arc, Mutex, RwLock};

pub struct Programs {
    engine: Arc<Engine>,
    rules: RwLock<Vec<(String, u64)>>,
    held: Mutex<Vec<(u32, String)>>,
}

impl Programs {
    pub fn new(engine: Arc<Engine>) -> Programs {
        Programs { engine, rules: RwLock::new(Vec::new()), held: Mutex::new(Vec::new()) }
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
        let mut back = 0;
        if game == 0 || rules.is_empty() {
            for (pid, _) in held.drain(..) {
                self.engine.revert(pid);
                back += 1;
            }
            return back;
        }
        // a program taken off the list gives its cores back
        let mut keep = Vec::new();
        for (pid, exe) in held.drain(..) {
            if rules.iter().any(|(r, _)| ci::eq(r, &exe)) {
                keep.push((pid, exe));
            } else {
                self.engine.revert(pid);
                back += 1;
            }
        }
        *held = keep;
        let procs = self.engine.processes_now();
        held.retain(|(pid, _)| procs.contains_key(pid));
        for (pid, p) in procs.iter() {
            if *pid == 0 || *pid == 4 || *pid == game || *pid == own {
                continue;
            }
            let Some((_, mask)) = rules.iter().find(|(r, _)| ci::eq(r, &p.0)) else { continue };
            let rep = self.engine.apply_auto(*pid, &Preset::default(), 0, &ApplyOptions { aff_mask: *mask, ..Default::default() });
            if rep.failures.is_empty() && !held.iter().any(|(h, _)| h == pid) {
                held.push((*pid, p.0.clone()));
            }
        }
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
}
