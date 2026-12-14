//! The backup of "Undo import". It holds the stored values as they are (not a filtered export), before and after the
//! import, so undo touches only what the import changed: a profile of an unticked game, a program rule in the old named
//! form or a long game list comes back exactly, and what was made after the import stays.

use super::{Key, AUTO, CPU, PROGRAM};
use crate::auto::games::Games;
use crate::base::ci;
use crate::base::file::{read_json, write_atomic, Stored};
use crate::base::l::L;
use crate::base::settings::Settings;
use crate::gpu::{GpuProfile, GpuProfiles};
use crate::lf;
use crate::system::snapshots::Snapshots;
use serde_json::{json, Value};

pub const FORMAT: &str = "domainos-toolbox-import-backup";
pub const DAMAGED: &str = "The backup of the import is damaged";

/// Entries by name, in their stored order; the value is what is stored (text, profile).
type Items = Vec<(String, Value)>;

/// One kind of stored entries: the section it belongs to and how its names read in a sentence.
const KINDS: [(&str, &str); 7] = [("program", ""), ("auto", ""), ("cpu", ""), ("games", "Game profile: {0}"), ("cpu", "Program cores: {0}"), ("profiles", "Saved profile: {0}"), ("gpu", "GPU profile: {0}")];
const PROGRAM_KV: usize = 0;
const AUTO_KV: usize = 1;
const CPU_KV: usize = 2;
const GAMES: usize = 3;
const PROGRAMS: usize = 4;
const SNAPSHOTS: usize = 5;
const GPU: usize = 6;

/// Everything an import can change, as it is stored. The game list lives with the game profiles under this name, which
/// no program can have.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw([Items; 7]);
const WATCH: &str = "WatchList";

/// Opening a tool changes it: never a reason to ask.
const QUIET: &str = "ToolsRecent";

fn get<'a>(l: &'a Items, name: &str) -> Option<&'a Value> {
    l.iter().find(|(n, _)| ci::eq(n, name)).map(|(_, v)| v)
}

fn gpu_value(p: &GpuProfile) -> Value {
    json!([p.core_mhz, p.mem_mhz, p.volt_pct, p.power_pct, p.volt_mv, p.vendor])
}

/// The GPU profiles to change and write back. Err: the file is there but is not readable as a profile file, so a save
/// would wipe it (`GpuProfiles::load` reads such a file as "no profiles").
pub fn gpu_store() -> Result<GpuProfiles, String> {
    let store = GpuProfiles::load(None);
    let lost = match read_json(&GpuProfiles::file_path()?, Value::is_object) {
        Stored::Locked(_) | Stored::Damaged => true,
        Stored::Ok(v) => store.profiles.is_empty() && v["Profiles"].as_array().is_some_and(|l| !l.is_empty()),
        Stored::Missing => false,
    };
    if lost { Err("The GPU profiles cannot be read: nothing was changed".into()) } else { Ok(store) }
}

/// The edited game profiles to change and write back. Err: games.json is there but cannot be read now (`Games::export`
/// shows none then).
pub fn stored_games() -> Result<Value, String> {
    match read_json(&crate::base::state_dir::store_dir()?.join("games.json"), |_| true) {
        Stored::Locked(e) => Err(e),
        _ => Ok(Games::export()),
    }
}

impl Raw {
    pub fn now() -> Result<Raw, String> {
        let b = Settings::backend();
        let kv = |keys: &[Key]| -> Items { keys.iter().filter_map(|k| b.try_get("", k.name).map(|v| (k.name.to_string(), json!(v)))).collect() };
        let mut games: Items = b.try_get("", WATCH).map(|v| (WATCH.to_string(), json!(v))).into_iter().collect();
        for p in stored_games()?.as_array().into_iter().flatten() {
            games.push((p["exe"].as_str().unwrap_or_default().to_string(), p.clone()));
        }
        let mut programs: Items = Settings::load_aff_rules().iter().map(|(e, v)| (e.as_str().to_string(), json!(v))).collect();
        programs.sort_by_key(|(e, _)| ci::upper(e));
        let snaps = Snapshots::stored()?.as_array().into_iter().flatten().map(|x| (x["name"].as_str().unwrap_or_default().to_string(), x.clone())).collect();
        let gpu = gpu_store()?.profiles.iter().map(|p| (p.name.clone(), gpu_value(p))).collect();
        Ok(Raw([kv(&PROGRAM), kv(&AUTO), kv(&CPU), games, programs, snaps, gpu]))
    }

    /// Writes `self` over `now`, only where they differ and only the given sections.
    pub fn write(&self, now: &Raw, sections: &[String]) -> Result<(), String> {
        for (kind, (section, _)) in KINDS.iter().enumerate() {
            let (want, have) = (&self.0[kind], &now.0[kind]);
            if want == have || !sections.iter().any(|s| s == section) {
                continue;
            }
            let changed = |n: &String| get(want, n) != get(have, n);
            let text = |n: &str| get(want, n).and_then(|v| v.as_str()).map(|x| x.to_string());
            match kind {
                PROGRAM_KV | AUTO_KV | CPU_KV => {
                    for (n, _) in have.iter().chain(want).filter(|(n, _)| changed(n)) {
                        match text(n) {
                            Some(v) => Settings::set(n, &v)?,
                            None => Settings::reset(n)?,
                        }
                    }
                }
                GAMES => {
                    if get(want, WATCH) != get(have, WATCH) {
                        match text(WATCH) {
                            Some(v) => Settings::set(WATCH, &v)?,
                            None => Settings::reset(WATCH)?,
                        }
                    }
                    Games::import(&Value::Array(want.iter().filter(|(n, _)| n != WATCH).map(|(_, p)| p.clone()).collect()))?;
                }
                PROGRAMS => {
                    for (n, _) in have.iter().chain(want).filter(|(n, _)| changed(n)) {
                        Settings::save_aff_rule(n, &text(n).unwrap_or_default())?;
                    }
                }
                SNAPSHOTS => Snapshots::replace_all(&Value::Array(want.iter().map(|(_, x)| x.clone()).collect()))?,
                _ => {
                    let mut store = gpu_store()?;
                    for (n, _) in have.iter().filter(|(n, _)| get(want, n).is_none()) {
                        store.delete(n);
                    }
                    for (n, v) in want.iter().filter(|(n, _)| changed(n)) {
                        let i = |k: usize| v[k].as_i64().unwrap_or(0) as i32;
                        store.put(n, i(0), i(1), i(2), i(3), i(4), v[5].as_str());
                    }
                    store.save(None)?;
                }
            }
        }
        Ok(())
    }

    fn json(&self) -> Value {
        Value::Array(self.0.iter().map(|l| Value::Array(l.iter().map(|(n, v)| json!([n, v])).collect())).collect())
    }

    fn parse(v: &Value) -> Option<Raw> {
        let a = v.as_array().filter(|a| a.len() == KINDS.len())?;
        let mut r = Raw::default();
        for (to, from) in r.0.iter_mut().zip(a) {
            for e in from.as_array()? {
                to.push((e[0].as_str()?.to_string(), e[1].clone()));
            }
        }
        Some(r)
    }
}

/// What undo does with a value the user changed after the import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Later {
    PutBack,
    Keep,
}

/// One list: `before` and `after` the import, and `now`. What the import did not change stays as it is now; what it
/// changed goes back to `before`. Names changed again since then are also returned.
fn merge_items(before: &Items, after: &Items, now: &Items, later: Later) -> (Items, Vec<String>) {
    let mut names: Vec<&String> = Vec::new();
    for (n, _) in before.iter().chain(now) {
        if !names.iter().any(|x| ci::eq(x, n)) {
            names.push(n);
        }
    }
    let mut out = Items::new();
    let mut changed = Vec::new();
    for name in names {
        let (b, a, c) = (get(before, name), get(after, name), get(now, name));
        let v = if a == b {
            c
        } else if c == a || c == b {
            b
        } else {
            changed.push(name.clone());
            if later == Later::Keep { c } else { b }
        };
        if let Some(v) = v {
            out.push((name.clone(), v.clone()));
        }
    }
    (out, changed)
}

/// The settings with the import taken back, and what the user changed after it (as sentences).
pub fn merge(before: &Raw, after: &Raw, now: &Raw, sections: &[String], later: Later) -> (Raw, Vec<String>) {
    let mut out = now.clone();
    let mut changed = Vec::new();
    for (kind, (section, shown)) in KINDS.iter().enumerate() {
        if !sections.iter().any(|s| s == section) {
            continue;
        }
        let (l, c) = merge_items(&before.0[kind], &after.0[kind], &now.0[kind], later);
        out.0[kind] = l;
        for n in c.iter().filter(|n| *n != QUIET) {
            changed.push(if n == WATCH {
                L::t("Games").to_string()
            } else if shown.is_empty() {
                PROGRAM.iter().chain(&AUTO).chain(&CPU).find(|k| k.name == n).map(|k| L::t(k.label).to_string()).unwrap_or_else(|| n.clone())
            } else {
                lf!(shown, n)
            });
        }
    }
    (out, changed)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    /// When the first import that is still undone by this backup was made.
    pub created: String,
    pub sections: Vec<String>,
    pub before: Raw,
    /// None: the program ended in the middle of the import.
    pub after: Option<Raw>,
}

impl Backup {
    /// Ok(None): there is no import to undo. Err: the file is there but not readable now, or damaged.
    pub fn read() -> Result<Option<Backup>, String> {
        let v = match read_json(&super::backup_path()?, |v| v.is_object()) {
            Stored::Missing => return Ok(None),
            Stored::Locked(e) => return Err(e),
            Stored::Damaged => return Err(DAMAGED.into()),
            Stored::Ok(v) => v,
        };
        if v["format"].as_str() == Some(super::FORMAT) {
            return Self::of_test5(&v).map(Some);
        }
        let strings = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|x| x.to_string()).collect() };
        let b = (|| {
            if v["format"].as_str() != Some(FORMAT) || v["version"].as_i64() != Some(1) {
                return None;
            }
            let after = if v["after"].is_null() { None } else { Some(Raw::parse(&v["after"])?) };
            Some(Backup { created: v["created"].as_str()?.to_string(), sections: strings(&v["sections"]), before: Raw::parse(&v["before"])?, after })
        })();
        b.map(Some).ok_or_else(|| DAMAGED.to_string())
    }

    /// The backup 2.1.1-test5 and test6 wrote is a filtered export: what is in it goes back, what it lacks stays.
    fn of_test5(v: &Value) -> Result<Backup, String> {
        let d = super::parse(&v.to_string())?;
        let now = Raw::now()?;
        let mut before = now.clone();
        let mut put = |kind: usize, name: &str, v: Value| match before.0[kind].iter_mut().find(|(n, _)| ci::eq(n, name)) {
            Some(e) => e.1 = v,
            None => before.0[kind].push((name.to_string(), v)),
        };
        for (kind, kv) in [(PROGRAM_KV, d.program.as_ref()), (AUTO_KV, d.auto.as_ref()), (CPU_KV, d.cpu.as_ref().map(|c| &c.kv))] {
            kv.into_iter().flat_map(|kv| &kv.values).for_each(|(k, v)| put(kind, k, json!(v)));
        }
        if let Some(g) = &d.games {
            g.watch.iter().for_each(|w| put(GAMES, WATCH, json!(w)));
            g.profiles.iter().for_each(|p| put(GAMES, &p.exe, crate::system::Store::preset_value(p)));
        }
        d.cpu.iter().flat_map(|c| &c.programs).for_each(|(e, m)| put(PROGRAMS, e, json!(m)));
        d.profiles.iter().flatten().for_each(|x| put(SNAPSHOTS, x["name"].as_str().unwrap_or_default(), x.clone()));
        d.gpu.iter().flat_map(|g| &g.profiles).for_each(|p| put(GPU, &p.name, gpu_value(p)));
        Ok(Backup { created: d.meta.created, sections: super::SECTIONS.map(String::from).to_vec(), before, after: Some(now) })
    }

    pub fn save(&self) -> Result<(), String> {
        let v = json!({"format": FORMAT, "version": 1, "created": self.created, "sections": self.sections, "before": self.before.json(), "after": self.after.as_ref().map(|a| a.json())});
        write_atomic(&super::backup_path()?, v.to_string().as_bytes())
    }

    /// The settings with the import taken back (see [`merge`]).
    pub fn undone(&self, now: &Raw, later: Later) -> (Raw, Vec<String>) {
        merge(&self.before, self.after.as_ref().unwrap_or(now), now, &self.sections, later)
    }
}
