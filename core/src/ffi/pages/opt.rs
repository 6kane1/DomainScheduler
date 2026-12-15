//! The Optimization page (1.17.6-test8): the two optimizers, the games and the profile of the selected game.
//!
//! get "opt" {exe?}       -> the whole page state (see `opt`). "why" = why a game is not handled, or not fully, as a
//!                           sentence ("" = nothing to say); "why_kind" = "" | "anticheat" | "denied" | "refused" | "error"
//! get "opt_programs"     -> {"items": ["name.exe", ...]}: running programs a game can be picked from
//! do  "opt_sys" {on}     -> the system threads optimizer switch (the page asks for consent before the first on)
//! do  "opt_sys_program" {exe, on}: one program of the System threads profile
//! do  "eac_set" {on, confirmed} -> {"ok"} or {"confirm": true}: games under Easy Anti-Cheat (off by default)
//! do  "opt_sys_mode" {always, confirmed} -> {"ok"}: only while a game runs, or always while it is on (needs its own consent)
//! start "games_find" -> {"items": [{name, exe, folder, source, protected, on}]}; do "games_set" {exe, on} -> {"ok","error"}
//! do  "opt_game_add" {exe} / "opt_game_remove" {exe}
//! do  "opt_profile_save" {profile}  -> {"ok", "error"}; "opt_profile_reset" {exe}
//! The game optimizer itself is the Auto switch (`dos_auto_click`).
//! get "cores"            -> the two core tools of the game: {"sets_on","sets_mask","aff_on","aff_mask","irq","reserved"},
//!                           "waits" = the masks act only while Game threads is on and it is off now; "sets_note" and
//!                           "aff_note" = what to know about each tool on this processor ("" = nothing)
//! do  "cores_set" {tool: "sets"|"aff", on, mask} -> {"ok","error"}: stored, applied at the next 2 s pass
//! start "clean_scan"         -> {"items": [{"id", "bytes", "where"}]}: what each Cleanup tool would free now
//! start "clean_run" {id}     -> {"ok", "error", "freed", "skipped", "bytes"}: deletes for one tool (never while a game runs)

use super::{b, did, s, task};
use crate::auto::controller::{AutoController, AutoState, WhyKind};
use crate::auto::games::Games;
use crate::base::app_log::Sev;
use crate::base::ci::{self, CiMap, CiMapExt};
use crate::base::l::L;
use crate::system::game_find::GameFind;
use crate::base::model::{Preset, ThreadRule};
use crate::base::settings::Settings;
use crate::engine::engine::Engine;
use crate::engine::ThreadIni;
use crate::ffi::app;
use crate::system::cleanup::Cleanup;
use crate::lf;
use serde_json::{json, Value};
use std::collections::HashSet;

/// The two core tools of the game and what the grid marks: processors with a pinned device interrupt, reserved ones.
fn cores() -> Value {
    use crate::topo::{builder::TopoBuilder, reservation::Reservation, GameMask};
    let Some(t) = TopoBuilder::live() else { return Value::Null };
    let full = t.full_mask();
    let stored = |k: &str| u64::from_str_radix(Settings::get(k).trim_start_matches("0x"), 16).unwrap_or(0) & full;
    let info = GameMask::build(&t, "all", None, "Thread");
    let irq = info.irq_devices.iter().fold(0u64, |m, (_, v)| m | *v);
    let or_full = |m: u64| if m == 0 { full } else { m };
    json!({
        "sets_on": Settings::get_bool_or("GameSetsOn", false), "sets_mask": super::hex(or_full(stored("GameSetsMask"))),
        "aff_on": Settings::get_bool_or("GameAffOn", false), "aff_mask": super::hex(or_full(stored("GameAffMask"))),
        // from the code of CS2 (DomainOps/docs/ida/cs2-threads-tier0.txt); a thread's own sets win over the process' ones
        "sets_note": if t.hybrid() { L::t("On a processor with P- and E-cores CS2 gives its worker threads their own CPU Sets (read in its code, not measured). The mask moves only the threads without them. Keep every P-core in it.") } else { "" },
        "aff_note": L::t("CS2 chooses the number of its worker threads when it starts (read in its code, not measured). With fewer cores than it counted on, these threads wait for each other."),
        "waits": !app::hub().map(|h| h.auto.on()).unwrap_or(false),
        "irq": super::hex(irq & full), "reserved": super::hex(Reservation::reserved() & full), "full": super::hex(full),
    })
}

/// The Programs tool: the list with the cores of each program and whether it runs now.
fn program_rules() -> Value {
    let rules = crate::ffi::hub::Hub::program_rules();
    let running: Vec<String> = app::hub().map(|h| h.engine.processes_now().iter().map(|(_, p)| p.0.clone()).collect()).unwrap_or_default();
    let held = app::hub().map(|h| h.programs.held()).unwrap_or(0);
    json!({
        "held": held,
        "items": rules.iter().map(|(exe, m)| {
            let n = running.iter().filter(|r| ci::eq(r, exe)).count();
            json!({"exe": exe, "mask": super::hex(*m), "cores": crate::topo::Masks::ranges(*m), "running": n})
        }).collect::<Vec<_>>(),
    })
}

/// The Autostart tool: the entries of the Run keys and the entries deleted here (they can be put back).
fn startup() -> Value {
    use crate::system::startup::Startup;
    let why = |k: &str| match k {
        "own" => L::t("Toolbox itself: switched in Parameters"),
        "windows" => L::t("Part of Windows or its security: never changed"),
        "anticheat" => L::t("Anti-cheat: never changed"),
        _ => "",
    };
    let place = |p: &str| match p {
        "HKCU" => L::t("this user"),
        _ => L::t("all users"),
    };
    json!({
        "items": Startup::list().iter().map(|e| json!({"id": e.id, "name": e.name, "exe": e.exe, "place": place(&e.place), "on": e.enabled, "locked": why(&e.locked)})).collect::<Vec<_>>(),
        "removed": Startup::removed().as_array().map(|l| l.iter().map(|x| json!({"id": x["id"], "name": x["name"], "exe": Startup::exe_of(x["command"].as_str().unwrap_or(""))})).collect::<Vec<_>>()).unwrap_or_default(),
    })
}

/// The Profiles tool: the saved profiles of the settings and the profile files that lie in Downloads.
fn snapshots() -> Value {
    use crate::system::snapshots::Snapshots;
    let dir = std::path::PathBuf::from(crate::ffi::win::downloads_dir());
    json!({
        "items": Snapshots::list().as_array().map(|l| l.iter().rev().map(|x| json!({
            "name": x["name"], "when": x["when"].as_str().map(|w| w.chars().take(10).collect::<String>()).unwrap_or_default(),
            "games": x["settings"]["WatchList"].as_str().map(|w| Settings::watch_list(w).len()).unwrap_or(0),
            "programs": x["programs"].as_object().map(|o| o.len()).unwrap_or(0),
        })).collect::<Vec<_>>()).unwrap_or_default(),
        "files": Snapshots::files(&dir),
    })
}

/// The Action journal tool: the last lines of the program's log, the newest first.
fn journal() -> Value {
    use crate::base::app_log::AppLog;
    let list = AppLog::tail(80);
    json!({
        "version": AppLog::version(),
        "items": list.iter().rev().map(|e| json!({
            "time": e.utc.to_local().format("HH:mm:ss", &crate::base::fmt::Culture::invariant()),
            "warn": e.sev != Sev::Info, "error": e.sev == Sev::Error, "text": e.msg,
        })).collect::<Vec<_>>(),
    })
}

/// The Core reserve tool: what would be reserved (exactly the non-game cores of a verified split), the checks one
/// by one, what is in the registry now.
fn reserve() -> Value {
    use crate::topo::{builder::TopoBuilder, core_split::CoreSplit, reservation::Reservation, Masks};
    let Some(t) = TopoBuilder::live() else { return Value::Null };
    let sp = t.split();
    let target = sp.non_game;
    let st = Reservation::read();
    let split_ok = sp.can_split() && sp.is_split_family();
    let game_runs = app::hub().map(|h| h.auto.game_pid() != 0 || h.running_game().0 != 0).unwrap_or(false);
    let refusals = Reservation::refusals(Some(&t), target);
    let checks = vec![
        json!({"ok": split_ok, "text": if split_ok { lf!("The processor splits: game {0}, the rest {1}", Masks::ranges(sp.game), Masks::ranges(sp.non_game)) } else { L::t("This processor has no checked split into game and other cores").to_string() }}),
        json!({"ok": (target & 1) == 0, "text": L::t("Processor 0 is not in the reserve")}),
        json!({"ok": CoreSplit::smt_whole(&t, target), "text": L::t("Only whole cores are reserved")}),
        json!({"ok": true, "text": L::t("The value is read back; if it differs, the write is cancelled")}),
    ];
    json!({
        "checks": checks,
        "target": if split_ok { Masks::ranges(target) } else { String::new() },
        "now_mask": super::hex(st.mask), "now": if st.kind == "error" { st.error.clone() } else if st.mask == 0 { String::new() } else { Masks::ranges(st.mask) },
        "pending": st.pending, "has_backup": st.has_backup,
        "can_apply": refusals.is_empty() && !game_runs && st.mask != target,
        "can_revert": st.has_backup && !game_runs,
        "game_runs": game_runs,
    })
}

/// The names shown for the stored keys.
fn prio_names() -> [(&'static str, &'static str); 8] {
    // The names Windows and its documentation use (owner): they are not translated.
    [
        ("", L::t("Do not change")),
        ("critical", "Time critical"),
        ("highest", "Highest"),
        ("above", "Above normal"),
        ("normal", "Normal"),
        ("below", "Below normal"),
        ("lowest", "Lowest"),
        ("idle", "Idle"),
    ]
}

/// No High: the engine never sets it (2026-12-04: it was offered here and did nothing).
fn class_names() -> [(&'static str, &'static str); 5] {
    [("", L::t("Do not change")), ("above", "Above normal"), ("normal", "Normal"), ("below", "Below normal"), ("idle", "Idle")]
}

/// "High" is not offered (it was up to 2.1.1): the kernel takes an I/O priority above Normal only from a process with
/// SeIncreaseBasePriorityPrivilege switched on (NtSetInformationProcess, read in 26300.10253), so it was refused on every PC.
fn io_names() -> [(&'static str, &'static str); 4] {
    [("", L::t("Do not change")), ("normal", "Normal"), ("low", "Low"), ("verylow", "Very low")]
}

fn mem_names() -> [(&'static str, &'static str); 6] {
    [("", L::t("Do not change")), ("normal", "Normal"), ("belownormal", "Below normal"), ("medium", "Medium"), ("low", "Low"), ("verylow", "Very low")]
}

fn eco_names() -> [(&'static str, &'static str); 3] {
    [("off", L::t("Off")), ("default", L::t("As Windows decides")), ("on", L::t("On"))]
}

fn boost_names() -> [(&'static str, &'static str); 3] {
    [("", L::t("As in Windows")), ("on", L::t("Always on")), ("off", L::t("Off"))]
}

fn match_names() -> [(&'static str, &'static str); 2] {
    [("desc", L::t("thread name")), ("module", L::t("module"))]
}

fn which_names() -> [(&'static str, &'static str); 3] {
    [("", L::t("Every matching thread")), ("first", L::t("Only the first")), ("last", L::t("Only the last"))]
}

fn opts(list: &[(&str, &str)]) -> Value {
    Value::Array(list.iter().map(|(k, l)| json!({"key": k, "label": l})).collect())
}

fn label(list: &[(&str, &str)], key: &str) -> String {
    list.iter().find(|(k, _)| ci::eq(k, key)).map(|(_, l)| l.to_string()).unwrap_or_else(|| key.to_string())
}

/// The factory titles are stored in English and shown translated; a title the user typed is shown as typed.
fn shown_title(r: &ThreadRule) -> String {
    const FACTORY: [&str; 5] = ["Main thread", "Render", "Job pool", "Spatial audio", "Video"];
    if r.title.trim().is_empty() {
        return r.pattern.clone();
    }
    match FACTORY.iter().find(|f| **f == r.title) {
        Some(f) => L::t(f).to_string(),
        None => r.title.clone(),
    }
}

fn rules_json(p: &Preset, running: bool) -> Value {
    // How many threads each rule takes now, top-down, the first matching rule wins (as it is applied).
    // "refused": of these, the threads that do not have the priority of the rule.
    let snap = if running { app::hub().and_then(|h| h.engine.last_snap()) } else { None };
    let not_in_force = if running { app::hub().map(|h| h.auto.refused_threads()).unwrap_or_default() } else { HashSet::new() };
    let mut taken: HashSet<u32> = HashSet::new();
    let prio = prio_names();
    let mat = match_names();
    Value::Array(
        p.threads
            .iter()
            .map(|r| {
                let (mut hits, mut refused) = (-1i64, 0);
                if let Some(sn) = &snap {
                    hits = 0;
                    if r.enabled {
                        for row in Engine::filter_tid(Engine::rule_hits(r, &sn.rows), &r.tid) {
                            if taken.insert(row.tid) {
                                hits += 1;
                                refused += not_in_force.contains(&row.tid) as i64;
                            }
                        }
                    }
                }
                json!({"title": r.title, "shown": shown_title(r), "match": r.match_, "match_label": label(&mat, &r.match_), "pattern": r.pattern,
                    "prio": r.prio, "prio_label": label(&prio, &r.prio), "boost": r.boost, "ideal": r.ideal, "tid": r.tid, "enabled": r.enabled, "hits": hits, "refused": refused})
            })
            .collect(),
    )
}

/// The programs of the System threads profile with their own switches, in the order of their names.
fn sys_items(presets: &CiMap<Preset>) -> Vec<Value> {
    let off = crate::ffi::hub::Hub::strict_off();
    let mut v: Vec<&Preset> = presets.values().collect();
    v.sort_by_key(|p| ci::upper(&p.exe));
    v.into_iter().map(|p| json!({"exe": p.exe, "rules": p.threads.len(), "on": !off.iter().any(|o| ci::eq(o, &p.exe))})).collect()
}

fn opt(a: &Value) -> Value {
    let Some(h) = app::hub() else { return Value::Null };
    let auto = &h.auto;
    let games = Games::list();
    let state = auto.state();
    let game_on = auto.on();
    let sys_on = h.strict_enabled();
    let (_, run_exe) = if state == AutoState::Active { (auto.game_pid(), auto.game_exe()) } else { h.running_game() };
    // "Working" only when the game is really taken: one that runs but is refused by the anti-cheat rules is not.
    let why = auto.why();
    let denied = why.as_ref().map(|w| w.0 == WhyKind::Denied).unwrap_or(false);
    let working = state == AutoState::Active && !denied || h.strict.active();
    let mut sel = s(a, "exe");
    if sel.is_empty() || !games.iter().any(|g| ci::eq(g, &sel)) {
        sel = if !run_exe.is_empty() && games.iter().any(|g| ci::eq(g, &run_exe)) { run_exe.clone() } else { games[0].clone() };
    }
    let p = Games::profile(&sel);
    let sel_running = state == AutoState::Active && ci::eq(&auto.game_exe(), &sel);
    let sys_profile = ThreadIni::load_strict();
    let sys_rules: usize = sys_profile.presets.values().map(|x| x.threads.len()).sum();
    json!({
        "game_on": game_on, "sys_on": sys_on, "sys_confirmed": Settings::get_bool(if h.strict_always() { "SysAlwaysConfirmed" } else { "SysThreadsConfirmed" }),
        "eac_on": crate::engine::guard::Guard::eac_allowed(), "vanguard_on": crate::engine::guard::Guard::vanguard_allowed(), "sys_always": h.strict_always(), "sys_active": h.strict.active(), "always_confirmed": Settings::get_bool("SysAlwaysConfirmed"),
        "state": if working { 2 } else if game_on || sys_on { 1 } else { 0 },
        "why": why.as_ref().map(|w| w.1.as_str()).unwrap_or(""), "why_kind": why.as_ref().map(|w| w.0.key()).unwrap_or(""),
        "running": run_exe, "changed": if state == AutoState::Active { auto.threads_view().len() } else { 0 },
        "games": games.iter().map(|g| json!({"exe": g, "own": Games::is_own(g), "factory": Games::factory(g).is_some(), "running": !run_exe.is_empty() && ci::eq(g, &run_exe)})).collect::<Vec<_>>(),
        "selected": sel,
        "profile": {"exe": p.exe, "own": Games::is_own(&p.exe), "factory": Games::factory(&p.exe).is_some(),
            "class": p.class, "io": p.io, "mem": p.mem, "eco": p.eco, "boost": p.boost, "rules": rules_json(&p, sel_running)},
        "options": {"class": opts(&class_names()), "io": opts(&io_names()), "mem": opts(&mem_names()), "eco": opts(&eco_names()), "boost": opts(&boost_names()),
            "prio": opts(&prio_names()), "match": opts(&match_names()), "which": opts(&which_names())},
        "sys": {"programs": sys_profile.presets.len(), "rules": sys_rules, "items": sys_items(&sys_profile.presets)},
    })
}

fn key_in(list: &[(&str, &str)], v: &str) -> bool {
    list.iter().any(|(k, _)| *k == v)
}

/// A profile sent by the page, checked field by field. Err = the first thing that is wrong.
fn profile_of(v: &Value) -> Result<Preset, String> {
    let exe = s(v, "exe");
    if !Games::is_game(&exe) {
        return Err(L::t("This program is not on the game list").to_string());
    }
    profile_fields(v)
}

/// The checks of a game profile the editor sends (the process part and every rule), without the game-list check:
/// also used for the profiles of a settings file (2.1.1-test5, pages::transfer).
pub(super) fn profile_fields(v: &Value) -> Result<Preset, String> {
    let exe = s(v, "exe");
    let mut p = Games::blank(&exe);
    p.class = s(v, "class");
    p.io = s(v, "io");
    p.mem = s(v, "mem");
    p.eco = s(v, "eco");
    p.boost = s(v, "boost");
    if !key_in(&class_names(), &p.class) || !key_in(&io_names(), &p.io) || !key_in(&mem_names(), &p.mem) || !key_in(&eco_names(), &p.eco) || !key_in(&boost_names(), &p.boost) {
        return Err(L::t("A value of the process part is not valid").to_string());
    }
    for r in v.get("rules").and_then(|x| x.as_array()).into_iter().flatten() {
        let rule = ThreadRule {
            title: s(r, "title").trim().chars().take(40).collect(),
            match_: s(r, "match"),
            pattern: s(r, "pattern").trim().to_string(),
            prio: s(r, "prio"),
            boost: s(r, "boost"),
            ideal: s(r, "ideal").trim().to_string(),
            tid: s(r, "tid"),
            enabled: r.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true),
            pin: false,
        };
        if rule.pattern.is_empty() || rule.pattern.chars().count() > 80 {
            return Err(L::t("A rule needs a pattern (up to 80 characters)").to_string());
        }
        let ideal_ok = rule.ideal.is_empty() || rule.ideal.parse::<u32>().map(|n| n < 64).unwrap_or(false);
        if !key_in(&match_names(), &rule.match_) || !key_in(&prio_names(), &rule.prio) || !key_in(&boost_names(), &rule.boost) || !key_in(&which_names(), &rule.tid) || !ideal_ok {
            return Err(lf!("The rule \"{0}\" has a value that is not valid", &rule.pattern));
        }
        if rule.prio.is_empty() && rule.boost.is_empty() && rule.ideal.is_empty() {
            return Err(lf!("The rule \"{0}\" changes nothing: choose a priority", &rule.pattern));
        }
        p.threads.push(rule);
    }
    if p.threads.len() > 64 {
        return Err(L::t("Too many rules (64 at most)").to_string());
    }
    Ok(p)
}

/// A running game gets the changed profile at once: what was applied goes back and the new profile is laid out.
fn relayout() {
    if let Some(ap) = app::app() {
        let h = ap.hub.clone();
        ap.opt.queue(Box::new(move || h.auto.relayout()), false, true);
    }
}

fn programs() -> Value {
    let Some(h) = app::hub() else { return json!({"items": []}) };
    let games = Games::list();
    let mut names: Vec<String> = Vec::new();
    for (pid, p) in h.engine.processes_now().iter() {
        let n = &p.0;
        if *pid == 0 || *pid == 4 || !ci::lower(n).ends_with(".exe") || AutoController::is_system(n) || games.iter().any(|g| ci::eq(g, n)) {
            continue;
        }
        if !names.iter().any(|x| ci::eq(x, n)) {
            names.push(n.clone());
        }
    }
    names.sort_by_key(|a| ci::upper(a));
    json!({"items": names})
}

pub fn get(name: &str, a: &Value) -> Option<Value> {
    Some(match name {
        "opt" => opt(a),
        "opt_programs" => programs(),
        "cores" => cores(),
        "program_rules" => program_rules(),
        "reserve" => reserve(),
        "startup" => startup(),
        "journal" => journal(),
        "snapshots" => snapshots(),
        _ => return None,
    })
}

pub fn do_(name: &str, a: &Value) -> Option<Value> {
    Some(match name {
        "opt_sys" => {
            // System threads was removed (owner 2026-12-09): it can only be switched off.
            if b(a, "on") {
                return Some(json!({"ok": false, "removed": true}));
            }
            let on = false;
            if on {
                let always = Settings::get("SysThreadsMode") == "always";
                let _ = Settings::set_bool(if always { "SysAlwaysConfirmed" } else { "SysThreadsConfirmed" }, true);
            }
            let _ = Settings::set_bool("SysThreadsStrict", on);
            if let Some(h) = app::hub() {
                if on {
                    h.set_paused(false); // after "Put everything back" the program is paused: this switch ends the pause
                }
                h.configure();
            }
            did(if on { L::t("System threads: on") } else { L::t("System threads: off") }, Sev::Info);
            json!({})
        }
        "opt_sys_program" => {
            let exe = s(a, "exe");
            let on = b(a, "on");
            let profile = ThreadIni::load_strict();
            match profile.presets.ci_get(&exe) {
                None => json!({"ok": false}),
                Some(p) => {
                    let mut off = crate::ffi::hub::Hub::strict_off();
                    off.retain(|o| !ci::eq(o, &p.exe));
                    if !on {
                        off.push(p.exe.clone());
                    }
                    let _ = Settings::set("SysThreadsOff", &off.join("|"));
                    if let Some(h) = app::hub() {
                        h.configure();
                    }
                    did(if on { lf!("System threads: {0} is lowered", &p.exe) } else { lf!("System threads: {0} is left alone", &p.exe) }, Sev::Info);
                    json!({"ok": true})
                }
            }
        }
        // games under Easy Anti-Cheat (guard.rs): asks every time it is switched on
        "eac_set" => {
            let on = b(a, "on");
            if on && !b(a, "confirmed") {
                json!({"ok": false, "confirm": true})
            } else {
                let _ = Settings::set_bool("EacConfirmed", on);
                let _ = Settings::set_bool("EacGames", on);
                if let Some(h) = app::hub() {
                    h.configure();
                }
                did(if on { L::t("Easy Anti-Cheat games: allowed by the user") } else { L::t("Easy Anti-Cheat games: off") }, Sev::Info);
                json!({"ok": true})
            }
        }
        // VALORANT under Riot Vanguard (guard.rs): its own consent, asked every time it is switched on
        "vanguard_set" => {
            let on = b(a, "on");
            if on && !b(a, "confirmed") {
                json!({"ok": false, "confirm": true})
            } else {
                let _ = Settings::set_bool("VanguardConfirmed", on);
                let _ = Settings::set_bool("VanguardGames", on);
                if let Some(h) = app::hub() {
                    h.configure();
                }
                did(if on { L::t("VALORANT: allowed by the user") } else { L::t("VALORANT: off") }, Sev::Info);
                json!({"ok": true})
            }
        }
        "opt_sys_mode" => {
            let always = b(a, "always");
            if always && !b(a, "confirmed") && Settings::get_bool("SysThreadsStrict") && !Settings::get_bool("SysAlwaysConfirmed") {
                json!({"ok": false, "confirm": true})
            } else {
                if always && b(a, "confirmed") {
                    let _ = Settings::set_bool("SysAlwaysConfirmed", true);
                }
                let _ = Settings::set("SysThreadsMode", if always { "always" } else { "game" });
                if let Some(h) = app::hub() {
                    h.configure();
                }
                did(if always { L::t("System threads: always while on") } else { L::t("System threads: only while a game runs") }, Sev::Info);
                json!({"ok": true})
            }
        }
        "games_set" => {
            let exe = s(a, "exe");
            let on = b(a, "on");
            let err = if on { GameFind::refused(&exe) } else { None };
            let last = !on && Games::list().len() <= 1 && Games::is_game(&exe);
            if let Some(why) = err {
                json!({"ok": false, "error": why})
            } else if last {
                json!({"ok": false, "error": L::t("Leave at least one game on the list")})
            } else {
                let r = if on { Games::add(&exe).map(|_| ()) } else { Games::unlist(&exe) };
                if let Some(h) = app::hub() {
                    h.configure();
                }
                relayout();
                match r {
                    Ok(()) => {
                        did(if on { lf!("Game added: {0}", &exe) } else { lf!("Game removed: {0}", &exe) }, Sev::Info);
                        json!({"ok": true})
                    }
                    Err(e) => json!({"ok": false, "error": e}),
                }
            }
        }
        "opt_game_add" if GameFind::refused(s(a, "exe").trim().rsplit(['\\', '/']).next().unwrap_or("")).is_some() => {
            json!({"ok": false, "error": GameFind::refused(s(a, "exe").trim().rsplit(['\\', '/']).next().unwrap_or("")).unwrap_or_default()})
        }
        "opt_game_add" => match Games::add(&s(a, "exe")) {
            Ok(exe) => {
                if let Some(h) = app::hub() {
                    h.configure();
                }
                did(lf!("Game added: {0}", &exe), Sev::Info);
                json!({"ok": true, "exe": exe})
            }
            Err(_) => json!({"ok": false, "error": L::t("Type a program name like game.exe")}),
        },
        "opt_game_remove" => {
            let exe = s(a, "exe");
            let _ = Games::remove(&exe);
            if let Some(h) = app::hub() {
                h.configure();
            }
            relayout();
            did(lf!("Game removed: {0}", &exe), Sev::Info);
            json!({})
        }
        "opt_profile_save" => match a.get("profile").map(profile_of) {
            Some(Ok(p)) => match Games::save(&p) {
                Ok(()) => {
                    relayout();
                    for l in crate::system::ifeo::sync() {
                        did(l, Sev::Info);
                    }
                    did(lf!("Profile of {0} saved: {1} thread rules", &p.exe, p.threads.len()), Sev::Info);
                    json!({"ok": true})
                }
                Err(e) => json!({"ok": false, "error": e}),
            },
            Some(Err(e)) => json!({"ok": false, "error": e}),
            None => json!({"ok": false, "error": "no profile"}),
        },
        "cores_set" => {
            let aff = s(a, "tool") == "aff";
            let (on_key, mask_key) = if aff { ("GameAffOn", "GameAffMask") } else { ("GameSetsOn", "GameSetsMask") };
            let on = b(a, "on");
            let full = crate::topo::builder::TopoBuilder::live().map(|t| t.full_mask()).unwrap_or(0);
            let mask = super::mask(a, "mask") & full;
            if on && mask == 0 {
                json!({"ok": false, "error": L::t("Leave the game at least one processor")})
            } else {
                let _ = Settings::set(mask_key, &format!("{:X}", mask));
                let _ = Settings::set_bool(on_key, on);
                if let Some(h) = app::hub() {
                    h.configure();
                }
                let name = if aff { L::t("Process affinity") } else { L::t("Game mask") };
                did(if on { lf!("{0}: on, processors {1}", name, crate::topo::Masks::ranges(mask)) } else { lf!("{0}: off", name) }, Sev::Info);
                json!({"ok": true})
            }
        }
        "program_rule_set" => {
            let exe = s(a, "exe").trim().to_string();
            let full = crate::topo::builder::TopoBuilder::live().map(|t| t.full_mask()).unwrap_or(0);
            let m = super::mask(a, "mask") & full;
            let name_ok = exe.len() > 4 && exe.to_ascii_lowercase().ends_with(".exe") && !exe.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
            if !name_ok {
                json!({"ok": false, "error": L::t("Type a program name like game.exe")})
            } else if AutoController::is_system(&exe) {
                json!({"ok": false, "error": L::t("Windows and security processes are never touched")})
            } else if Games::list().iter().any(|g| ci::eq(g, &exe)) {
                json!({"ok": false, "error": L::t("This is a game of the list: use Game mask or Process affinity")})
            } else if m == 0 {
                json!({"ok": false, "error": L::t("Choose at least one processor")})
            } else {
                let _ = Settings::save_aff_rule(&exe, &format!("{:X}", m));
                if let Some(h) = app::hub() {
                    h.configure();
                }
                did(lf!("Programs: {0} gets processors {1} while a game runs", &exe, crate::topo::Masks::ranges(m)), Sev::Info);
                json!({"ok": true})
            }
        }
        "program_rule_remove" => {
            let exe = s(a, "exe");
            let _ = Settings::save_aff_rule(&exe, "");
            if let Some(h) = app::hub() {
                h.configure();
            }
            did(lf!("Programs: {0} removed from the list", &exe), Sev::Info);
            json!({"ok": true})
        }
        "startup_set" | "startup_remove" | "startup_restore" => {
            use crate::system::startup::Startup;
            let id = s(a, "id");
            let label = id.split_once('|').map(|x| x.1).unwrap_or("").to_string();
            let r = match name {
                "startup_set" => Startup::set_enabled(&id, b(a, "on")).map(|_| if b(a, "on") { lf!("Autostart: {0} switched on", &label) } else { lf!("Autostart: {0} switched off", &label) }),
                "startup_remove" => Startup::remove(&id, &crate::base::time::DateTime::utc_now().to_o()).map(|_| lf!("Autostart: {0} deleted (kept in the list of deleted entries)", &label)),
                _ => Startup::restore(&id).map(|_| lf!("Autostart: {0} put back", &label)),
            };
            match r {
                Ok(m) => {
                    did(m, Sev::Info);
                    json!({"ok": true})
                }
                Err(e) => json!({"ok": false, "error": L::t(&e)}),
            }
        }
        "snapshot_save" | "snapshot_apply" | "snapshot_delete" | "snapshot_export" | "snapshot_import" => {
            use crate::system::snapshots::Snapshots;
            let n = s(a, "name");
            let dir = std::path::PathBuf::from(crate::ffi::win::downloads_dir());
            let game = app::hub().map(|h| h.auto.game_pid() != 0).unwrap_or(false);
            let r: Result<String, String> = match name {
                "snapshot_save" => Snapshots::save(&n, &crate::base::time::DateTime::utc_now().to_o()).map(|_| lf!("Profiles: \"{0}\" saved", n.trim())),
                "snapshot_apply" if game => Err("Not while a game runs: close the game first".to_string()),
                "snapshot_apply" => Snapshots::get(&n).ok_or_else(|| "The profile is not there any more".to_string()).and_then(|sn| Snapshots::apply(&sn)).map(|_| {
                    if let Some(h) = app::hub() {
                        h.configure();
                    }
                    lf!("Profiles: \"{0}\" applied", &n)
                }),
                "snapshot_delete" => Snapshots::delete(&n).map(|_| lf!("Profiles: \"{0}\" deleted", &n)),
                "snapshot_export" => Snapshots::export(&n, &dir).map(|p| {
                    crate::ffi::update_service::UpdateService::show_file(&p.to_string_lossy());
                    lf!("Profiles: \"{0}\" written to {1}", &n, p.to_string_lossy().to_string())
                }),
                _ => Snapshots::import(&s(a, "file"), &dir).map(|got| lf!("Profiles: \"{0}\" read from a file", got)),
            };
            match r {
                Ok(m) => {
                    did(&m, Sev::Info);
                    json!({"ok": true, "text": m})
                }
                Err(e) => json!({"ok": false, "error": L::t(&e)}),
            }
        }
        "open_log" => {
            // the folder of the log opens in Explorer with the file selected; what waits in memory is written first
            crate::base::app_log::AppLog::flush();
            if let Ok(p) = crate::base::app_log::AppLog::file_path() {
                crate::ffi::update_service::UpdateService::show_file(&p.to_string_lossy());
            }
            json!({})
        }
        "opt_profile_reset" => {
            let exe = s(a, "exe");
            let _ = Games::reset(&exe);
            relayout();
            for l in crate::system::ifeo::sync() {
                did(l, Sev::Info);
            }
            did(lf!("Profile of {0}: back to the factory one", &exe), Sev::Info);
            json!({})
        }
        _ => return None,
    })
}

pub fn start(name: &str, a: &Value) -> Option<u64> {
    Some(match name {
        "games_find" => task(|| json!({"items": GameFind::run().iter().map(|f| json!({"name": f.name, "exe": f.exe, "folder": f.folder, "source": f.source, "eac": crate::engine::guard::Guard::is_guarded_game(&f.exe), "protected": if crate::engine::guard::Guard::guarded_ok(&f.exe) { String::new() } else { f.protected.clone() }, "on": Games::is_game(&f.exe)})).collect::<Vec<_>>()})),
        "clean_scan" => task(|| json!({"items": Cleanup::IDS.iter().map(|id| json!({"id": id, "bytes": Cleanup::scan(id), "where": Cleanup::shown(id)})).collect::<Vec<_>>()})),
        "clean_run" => {
            let id = s(a, "id");
            // Never under a running game: its shader and program caches are in use, and disk work costs frames.
            let game = app::hub().map(|h| h.running_game().1).unwrap_or_default();
            task(move || {
                if !Cleanup::IDS.contains(&id.as_str()) {
                    return json!({"ok": false, "error": "unknown"});
                }
                if !game.is_empty() {
                    return json!({"ok": false, "error": lf!("Close {0} first: nothing is cleaned while a game runs", &game)});
                }
                let c = Cleanup::clean(&id);
                did(lf!("Cleanup \"{0}\": {1} MB freed, {2} files in use were left", &id, c.freed / (1024 * 1024), c.skipped), Sev::Info);
                json!({"ok": true, "freed": c.freed, "skipped": c.skipped, "bytes": Cleanup::scan(&id)})
            })
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::settings::MemorySettingsBackend;
    use std::sync::Arc;

    fn profile(rules: Value) -> Value {
        json!({"exe": "cs2.exe", "class": "normal", "io": "normal", "mem": "normal", "eco": "off", "boost": "", "rules": rules})
    }

    /// What the page sends is checked field by field before anything is stored: only known keys, a pattern for every
    /// rule, a rule that changes something, no more than 64 rules, and only for a game of the list.
    #[test]
    fn a_profile_from_the_page_is_checked_field_by_field() {
        let _g = static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let ok = profile(json!([{"title": "Main", "match": "desc", "pattern": " *MainThrd* ", "prio": "highest", "boost": "", "ideal": "", "tid": "", "enabled": true},
            {"title": "", "match": "module", "pattern": "x.dll", "prio": "", "boost": "off", "ideal": "3", "tid": "last", "enabled": false}]));
        let p = profile_of(&ok).unwrap();
        assert_eq!((p.threads.len(), p.threads[0].pattern.as_str(), p.threads[0].title.as_str()), (2, "*MainThrd*", "Main"));
        assert!(!p.threads[1].enabled && p.threads[1].ideal == "3" && p.threads[1].tid == "last" && !p.builtin);
        // a program that is not a game of the list
        let mut other = ok.clone();
        other["exe"] = json!("explorer.exe");
        assert!(profile_of(&other).is_err());
        // values outside the lists: a realtime class, an unknown priority, a core out of range, an unknown "which"
        for (field, bad) in [("class", "realtime"), ("class", "high"), ("io", "high"), ("io", "critical"), ("mem", "huge"), ("eco", "maybe"), ("boost", "yes")] {
            let mut v = ok.clone();
            v[field] = json!(bad);
            assert!(profile_of(&v).is_err(), "{field}={bad}");
        }
        for (field, bad) in [("prio", "realtime"), ("match", "regex"), ("ideal", "64"), ("ideal", "-1"), ("ideal", "x"), ("tid", "7"), ("boost", "maybe"), ("pattern", "  ")] {
            let mut v = ok.clone();
            v["rules"][0][field] = json!(bad);
            assert!(profile_of(&v).is_err(), "rule {field}={bad}");
        }
        // a rule that changes nothing, a pattern that is too long, too many rules
        assert!(profile_of(&profile(json!([{"match": "desc", "pattern": "*a*", "prio": "", "boost": "", "ideal": "", "tid": ""}]))).is_err());
        assert!(profile_of(&profile(json!([{"match": "desc", "pattern": "a".repeat(81), "prio": "above", "boost": "", "ideal": "", "tid": ""}]))).is_err());
        let many: Vec<Value> = (0..65).map(|i| json!({"match": "desc", "pattern": format!("*t{i}*"), "prio": "above", "boost": "", "ideal": "", "tid": ""})).collect();
        assert!(profile_of(&profile(Value::Array(many))).is_err());
        // no rules at all is a valid profile (only the process part)
        assert!(profile_of(&profile(json!([]))).unwrap().threads.is_empty());
    }

    /// The names of priorities and classes are the ones Windows uses, in every language.
    #[test]
    fn priorities_and_classes_carry_the_names_windows_uses() {
        let names: Vec<&str> = prio_names().iter().skip(1).map(|p| p.1).collect();
        assert_eq!(names, ["Time critical", "Highest", "Above normal", "Normal", "Below normal", "Lowest", "Idle"]);
        assert_eq!(class_names().map(|c| c.1)[1..], ["Above normal", "Normal", "Below normal", "Idle"]);
        // "do not change" is the first choice of the three priorities and passes the check of a saved profile
        assert!(class_names()[0].0.is_empty() && io_names()[0].0.is_empty() && mem_names()[0].0.is_empty());
        assert!(profile_fields(&json!({"exe": "game.exe", "class": "", "io": "", "mem": "", "eco": "off", "boost": "", "rules": []})).is_ok());
        // every key the page can send exists in the engine's own tables
        for (k, _) in prio_names().iter().skip(1) {
            assert!(Engine::tprio(k).is_some(), "{k}");
        }
        assert!(io_names().iter().skip(1).all(|(k, _)| Engine::iop(k).is_some()) && mem_names().iter().skip(1).all(|(k, _)| Engine::mem(k).is_some()));
        assert!(!class_names().iter().any(|(k, _)| *k == "realtime"));
    }

    /// Found games are ticked by name; an anti-cheat game is refused, the last game stays, an edited profile survives.
    /// The mode "always" needs its own consent while the optimizer is on.
    #[test]
    fn games_are_ticked_and_the_always_mode_asks_first() {
        let _g = static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let set = |exe: &str, on: bool| do_("games_set", &json!({"exe": exe, "on": on})).unwrap();
        assert_eq!(json!(true), set("witcher3.exe", true)["ok"]);
        assert!(Games::is_game("Witcher3.exe"));
        assert_eq!(json!(false), set("VALORANT-Win64-Shipping.exe", true)["ok"]);
        assert_eq!(json!(false), do_("opt_game_add", &json!({"exe": "C:\\x\\r5apex.exe"})).unwrap()["ok"]);
        assert_eq!(json!(true), set("cs2.exe", false)["ok"]);
        assert_eq!(json!(false), set("witcher3.exe", false)["ok"], "the last game stays");
        let mode = |always: bool, ok: bool| do_("opt_sys_mode", &json!({"always": always, "confirmed": ok})).unwrap();
        Settings::set_bool("SysThreadsStrict", true).unwrap();
        assert_eq!(json!(true), mode(true, false)["confirm"]);
        assert_ne!("always", Settings::get("SysThreadsMode"));
        assert_eq!(json!(true), mode(true, true)["ok"]);
        assert_eq!("always", Settings::get("SysThreadsMode"));
        // one program of the profile: only a name the profile has
        let prog = |exe: &str, on: bool| do_("opt_sys_program", &json!({"exe": exe, "on": on})).unwrap();
        assert_eq!(json!(false), prog("csrss.exe", false)["ok"]);
        assert_eq!(json!(true), prog("DWM.exe", false)["ok"]);
        prog("dwm.exe", false);
        assert_eq!("dwm.exe", Settings::get("SysThreadsOff").to_lowercase());
        let items = sys_items(&ThreadIni::load_strict().presets);
        assert!(items.len() >= 25 && items.iter().filter(|i| i["on"] == json!(false)).count() == 1);
        prog("dwm.exe", true);
        assert_eq!("", Settings::get("SysThreadsOff"));
        mode(false, false);
        assert_eq!("game", Settings::get("SysThreadsMode"));
    }
}
