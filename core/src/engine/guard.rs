//! Anti-cheat and protection rules (port of `Guard.cs`): a game under a kernel anti-cheat is never opened (not even
//! for reading), anti-cheat threads are never touched.

use crate::base::ci::{self, CiMap, CiMapExt, CiSet, CiSetExt};
use crate::base::l::L;
use crate::lf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Process,
    Thread,
}

/// Games whose kernel anti-cheat forbids touching them: exe -> anti-cheat.
fn ac_games() -> &'static CiMap<&'static str> {
    static V: OnceLock<CiMap<&'static str>> = OnceLock::new();
    V.get_or_init(|| {
        let mut d = CiMap::new();
        for (k, v) in [
            ("VALORANT-Win64-Shipping.exe", "Vanguard"),
            ("League of Legends.exe", "Vanguard"),
            ("FortniteClient-Win64-Shipping.exe", "Easy Anti-Cheat"),
            ("r5apex.exe", "Easy Anti-Cheat"),
            ("r5apex_dx12.exe", "Easy Anti-Cheat"),
            ("RustClient.exe", "Easy Anti-Cheat"),
            ("EscapeFromTarkov.exe", "BattlEye"),
            ("RainbowSix.exe", "BattlEye"),
            ("RainbowSix_BE.exe", "BattlEye"),
            ("TslGame.exe", "BattlEye"),
            ("DayZ_x64.exe", "BattlEye"),
            ("cod.exe", "Ricochet"),
            ("destiny2.exe", "BattlEye"),
            ("Overwatch.exe", "Defense Matrix"),
            ("GTA5.exe", "BattlEye"),
            ("eldenring.exe", "Easy Anti-Cheat"),
            ("FallGuys_client_game.exe", "Easy Anti-Cheat"),
            ("XDefiant.exe", "Ricochet"),
            ("thefinals.exe", "Easy Anti-Cheat"),
            ("deadlock.exe", "Valve"),
        ] {
            d.ci_insert(k, v);
        }
        d
    })
}

/// Anti-cheat clients that protect a game they run with (CS2 on FACEIT / ESEA).
fn ac_clients() -> &'static CiMap<&'static str> {
    static V: OnceLock<CiMap<&'static str>> = OnceLock::new();
    V.get_or_init(|| {
        let mut d = CiMap::new();
        for (k, v) in [
            ("faceit.exe", "FACEIT"),
            ("FACEITService.exe", "FACEIT"),
            ("faceitclient.exe", "FACEIT"),
            ("ESEAClient.exe", "ESEA"),
            ("eseaclient.exe", "ESEA"),
            ("vgc.exe", "Vanguard"),
            ("vgtray.exe", "Vanguard"),
        ] {
            d.ci_insert(k, v);
        }
        d
    })
}

/// Games that a running anti-cheat client protects. CS2 is not one of Vanguard's (its tray program starts with Windows
/// on a PC with VALORANT; owner's decision of 13.12.2026); VALORANT itself and Vanguard's processes stay refused.
fn client_protected() -> &'static CiSet {
    static V: OnceLock<CiSet> = OnceLock::new();
    V.get_or_init(|| ci::set_of(["cs2.exe", "csgo.exe"]))
}

const AC_MODULES: [&str; 19] = [
    "easyanticheat", "eac_", "eosac", "beclient", "battleye", "bedaisy", "vgc", "vgk", "vanguard", "faceit", "gameguard", "xigncode",
    "nprotect", "ricochet", "mhyprot", "acebase", "ace-", "anticheat", "esea",
];

/// System-critical processes: never modified (read-only diagnostics only).
fn critical() -> &'static CiSet {
    static V: OnceLock<CiSet> = OnceLock::new();
    V.get_or_init(|| {
        ci::set_of([
            "System", "Registry", "Idle", "[System Process]", "Secure System", "Memory Compression", "smss.exe", "csrss.exe", "wininit.exe",
            "services.exe", "lsass.exe", "MsMpEng.exe", "MpDefenderCoreService.exe", "NisSrv.exe", "fontdrvhost.exe",
        ])
    })
}

/// 1.16.2: CS2 may be tuned while the FACEIT client runs. FACEIT support confirmed in writing on 2026-11-25 (ticket of
/// 2026-11-21: priority class, thread priorities and preferred processors, affinity, IFEO CpuPriorityClass for
/// cs2.exe) that their anti-cheat team is fine with it. Only FACEIT and only cs2.exe; set from the "CS2 under FACEIT"
/// switch in Settings. ESEA and every other anti-cheat stay untouched; anti-cheat processes and threads of
/// anti-cheat modules inside the game are never touched either way. (`Guard.FaceitCs2Allowed`, volatile in C#.)
static FACEIT_CS2_ALLOWED: AtomicBool = AtomicBool::new(false);

/// 2026-12-04: games under Easy Anti-Cheat, only those of `ac_games`, only after the user's own consent (off by default).
/// Epic's answer (04.12.2026) is NOT an approval: their anti-cheat takes rights away from the handle, records every
/// program that opens the game and promises nothing about the account. Nothing here goes around that: a refused call is
/// left alone, the game's memory is never read, and the game is opened as rarely as possible (`quiet`).
static EAC_ALLOWED: AtomicBool = AtomicBool::new(false);
/// 2026-12-04 (owner): VALORANT under Riot Vanguard, its own switch and consent, the mask only. Riot has not answered.
static VANGUARD_ALLOWED: AtomicBool = AtomicBool::new(false);
static QUIET: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// `Guard` (static class).
pub struct Guard;

impl Guard {
    pub fn faceit_cs2_allowed() -> bool {
        FACEIT_CS2_ALLOWED.load(Ordering::SeqCst)
    }

    pub fn set_faceit_cs2_allowed(on: bool) {
        FACEIT_CS2_ALLOWED.store(on, Ordering::SeqCst);
    }

    pub fn eac_allowed() -> bool {
        EAC_ALLOWED.load(Ordering::SeqCst)
    }

    pub fn set_eac_allowed(on: bool) {
        EAC_ALLOWED.store(on, Ordering::SeqCst);
    }

    pub fn vanguard_allowed() -> bool {
        VANGUARD_ALLOWED.load(Ordering::SeqCst)
    }

    pub fn set_vanguard_allowed(on: bool) {
        VANGUARD_ALLOWED.store(on, Ordering::SeqCst);
    }

    pub const VALORANT: &'static str = "VALORANT-Win64-Shipping.exe";

    /// A game of the built-in list the user may allow: the ones under Easy Anti-Cheat, and VALORANT.
    pub fn is_guarded_game(exe: &str) -> bool {
        ci::eq(exe, Self::VALORANT) || ac_games().ci_get(exe).map(|a| *a == "Easy Anti-Cheat").unwrap_or(false)
    }

    /// Such a game, and the user allowed it with the switch of its anti-cheat.
    pub fn guarded_ok(exe: &str) -> bool {
        if ci::eq(exe, Self::VALORANT) {
            return Self::vanguard_allowed();
        }
        Self::eac_allowed() && Self::is_guarded_game(exe)
    }

    /// A process whose memory is never read and whose times come from the system's list, without opening it.
    pub fn set_quiet(pid: u32) {
        let mut q = QUIET.lock().unwrap_or_else(|e| e.into_inner());
        if !q.contains(&pid) {
            if q.len() > 64 {
                q.clear();
            }
            q.push(pid);
        }
    }

    /// Keeps only the marks whose process still runs as such a game: Windows gives the number to another program later.
    pub fn retain_quiet(is_guarded: impl Fn(u32) -> bool) {
        QUIET.lock().unwrap_or_else(|e| e.into_inner()).retain(|pid| is_guarded(*pid));
    }

    pub fn quiet(pid: u32) -> bool {
        QUIET.lock().unwrap_or_else(|e| e.into_inner()).contains(&pid)
    }

    /// `gate_with` for the game optimizer alone: a game under Easy Anti-Cheat passes with the user's consent. The
    /// background layers, the programs and System threads keep `gate` and never touch one.
    pub fn gate_game<S: AsRef<str>>(exe: &str, running_exes: Option<&[S]>, faceit_cs2_allowed: bool) -> Option<String> {
        if Self::guarded_ok(exe) {
            return None;
        }
        Self::gate_with(exe, Op::Process, false, running_exes, faceit_cs2_allowed)
    }

    /// The FACEIT client runs (one of its processes is in the list).
    pub fn faceit_running<S: AsRef<str>>(running_exes: Option<&[S]>) -> bool {
        match running_exes {
            None => false,
            Some(r) => r.iter().any(|x| ac_clients().ci_get(x.as_ref()).map(|c| *c == "FACEIT").unwrap_or(false)),
        }
    }

    pub fn is_critical(exe: &str) -> bool {
        critical().ci_contains(exe)
    }

    /// The built-in denylist: system-critical and integrity-sensitive processes.
    pub fn is_denied(exe: &str) -> bool {
        Self::is_critical(exe) || Self::is_anti_cheat_process(exe) || ac_games().ci_contains(exe)
    }

    /// Section 10: a process may be changed only when it is on the watchlist and not on the denylist. Returns the
    /// reason it may not, None when it may. `watch` None = C# null.
    pub fn eligibility<S: AsRef<str>>(exe: &str, watch: Option<&CiSet>, running_exes: Option<&[S]>) -> Option<String> {
        if exe.is_empty() {
            return Some(L::t("No process").to_string());
        }
        if let Some(why) = Self::gate(exe, Op::Process, false, running_exes) {
            return Some(why);
        }
        match watch {
            Some(w) if w.ci_contains(exe) => None,
            _ => Some(lf!("{0} is not on the watchlist", exe)),
        }
    }

    /// Anti-cheat processes and services: never opened, never lowered.
    pub fn is_anti_cheat_process(exe: &str) -> bool {
        ac_clients().ci_contains(exe) || AC_MODULES.iter().any(|m| ci::contains(exe, m))
    }

    pub fn is_anti_cheat(module: &str) -> bool {
        !module.is_empty() && AC_MODULES.iter().any(|m| ci::contains(module, m))
    }

    /// Why the program must not touch a process; None = it may. `running_exes` are the images running now (an
    /// anti-cheat client protects the games it runs with). Uses the shared FACEIT switch.
    pub fn gate<S: AsRef<str>>(exe: &str, op: Op, is_protected: bool, running_exes: Option<&[S]>) -> Option<String> {
        Self::gate_with(exe, op, is_protected, running_exes, Self::faceit_cs2_allowed())
    }

    /// The same with the FACEIT switch given explicitly (tests do not touch the shared flag).
    pub fn gate_with<S: AsRef<str>>(exe: &str, _op: Op, is_protected: bool, running_exes: Option<&[S]>, faceit_cs2_allowed: bool) -> Option<String> {
        if exe.is_empty() {
            return None;
        }
        if is_protected {
            return Some(lf!("{0} is a protected process", exe));
        }
        if Self::is_critical(exe) {
            return Some(lf!("{0} is a system-critical process", exe));
        }
        if let Some(ac) = ac_games().ci_get(exe) {
            return Some(lf!("{0} runs under {1}", exe, *ac));
        }
        if Self::is_anti_cheat_process(exe) {
            return Some(lf!("{0} is an anti-cheat", exe));
        }
        if client_protected().ci_contains(exe) {
            if let Some(running) = running_exes {
                for r in running {
                    if let Some(client) = ac_clients().ci_get(r.as_ref()) {
                        if ci::eq(exe, "cs2.exe") && (*client == "Vanguard" || *client == "FACEIT" && faceit_cs2_allowed) {
                            continue;
                        }
                        return Some(lf!("{0} runs under {1}", exe, *client));
                    }
                }
            }
        }
        None
    }
}

/// `None::<&[&str]>` for the C# `runningExes = null` default.
pub const NO_RUNNING: Option<&[&str]> = None;

#[cfg(test)]
mod tests {
    use super::*;

    /// SpecTests.EligibilityNeedsTheWatchlistAndRespectsTheDenylist
    #[test]
    fn eligibility_needs_the_watchlist_and_respects_the_denylist() {
        let watch = ci::set_of(["cs2.exe", "lsass.exe", "VALORANT-Win64-Shipping.exe"]);
        assert!(Guard::eligibility("cs2.exe", Some(&watch), NO_RUNNING).is_none());
        assert!(Guard::eligibility("other.exe", Some(&watch), NO_RUNNING).is_some());
        assert!(Guard::eligibility("lsass.exe", Some(&watch), NO_RUNNING).is_some());
        assert!(Guard::eligibility("VALORANT-Win64-Shipping.exe", Some(&watch), NO_RUNNING).is_some());
        assert!(Guard::eligibility("cs2.exe", Some(&watch), Some(&["faceit.exe"][..])).is_some());
        assert!(Guard::is_denied("csrss.exe"));
        assert!(!Guard::is_denied("dwm.exe"));
    }

    /// SecurityTests.Cs2UnderFaceitIsTunedOnlyWithTheSwitchAndNoOtherAntiCheatIsOpened
    #[test]
    fn cs2_under_faceit_is_tuned_only_with_the_switch_and_no_other_anti_cheat_is_opened() {
        let p = Op::Process;
        assert!(Guard::gate_with("cs2.exe", p, false, Some(&["faceit.exe"][..]), false).is_some());
        assert!(Guard::gate_with("cs2.exe", p, false, Some(&["faceit.exe", "FACEITService.exe"][..]), true).is_none());
        assert!(Guard::gate_with("cs2.exe", p, false, Some(&["faceit.exe", "eseaclient.exe"][..]), true).is_some());
        // owner 13.12.2026: VALORANT's tray program and service do not stop CS2 (nor does FACEIT's switch depend on them)
        for faceit in [false, true] {
            assert!(Guard::gate_with("cs2.exe", p, false, Some(&["vgtray.exe", "vgc.exe"][..]), faceit).is_none());
            assert_eq!(faceit, Guard::gate_with("cs2.exe", p, false, Some(&["vgtray.exe", "faceit.exe"][..]), faceit).is_none());
            assert!(Guard::gate_with("cs2.exe", p, false, Some(&["vgtray.exe", "eseaclient.exe"][..]), faceit).is_some());
        }
        assert!(Guard::gate_with("csgo.exe", p, false, Some(&["vgtray.exe"][..]), true).is_some());
        assert!(Guard::gate_with("vgtray.exe", p, false, NO_RUNNING, true).is_some());
        assert!(Guard::gate_with("csgo.exe", p, false, Some(&["faceit.exe"][..]), true).is_some());
        assert!(Guard::gate_with("faceit.exe", p, false, NO_RUNNING, true).is_some());
        assert!(Guard::gate_with("VALORANT-Win64-Shipping.exe", p, false, NO_RUNNING, true).is_some());
    }
}
