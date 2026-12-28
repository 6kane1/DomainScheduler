//! The settings file (2.1.1-test5, owner: "save all Toolbox settings and share them").
//!
//! Export writes everything the user chose in Toolbox into one versioned UTF-8 JSON file
//! (`DomainOS-Toolbox-settings-<date>.dostb` in Downloads) or the same JSON as text for the clipboard. Import reads such
//! a file or text, checks every value with the rules the pages use, shows "was -> will be" per section and writes only
//! the sections the user ticked, after a backup of the stored values (`settings-before-import.dostb` in the protected
//! state folder, see [`backup`]) that "Undo import" puts back. An import that fails is rolled back.
//!
//! What is in the file is an allow-list: [`PROGRAM`], [`AUTO`], [`CPU`] (settings values), the games and their edited
//! profiles, the programs' cores, the saved Profiles, the GPU profiles and (for reference only) the confirmed undervolt.
//! Never in it: the tester key, the update channel and markers, the window place, autostart, the feature flags and
//! machine values of HKLM, the anti-cheat confirmations, every backup and marker file of the state folder, the log.
//!
//! Sections: program, auto and games replace the whole section (a key missing in the file goes back to its default),
//! so a shared file gives exactly the sharer's choice; what the file format cannot carry stays (an edited profile of a
//! game that is not on the list, a program rule in the old named form). Machine-specific sections (processor masks and cores, saved
//! Profiles with masks, GPU profiles, games whose rules name processor numbers) start unticked with the reason. GPU
//! profiles and saved Profiles are added to their lists by name (a GPU profile never replaces one of the same name, which
//! may be the one applied at start); nothing is applied to the card, and the undervolt
//! values of the file are only shown. The anti-cheat switches are not in the file, so imported games stay behind the
//! same locks.

mod backup;

use super::{app, did, opt, s};
use backup::{gpu_store, stored_games, Backup, Later, Raw};
use crate::auto::games::Games;
use crate::base::app_log::Sev;
use crate::base::ci;
use crate::base::hooks::lock;
use crate::base::l::L;
use crate::base::model::Preset;
use crate::base::settings::{parse_int_leading_sign, Settings};
use crate::base::time::DateTime;
use crate::gpu::undervolt::Undervolt;
use crate::gpu::{GpuOc, GpuProfile, GpuProfiles, NvOc};
use crate::lf;
use crate::system::snapshots::Snapshots;
use crate::system::updater::AppVersion;
use crate::system::Store;
use serde_json::{json, Map, Value};
use std::sync::Mutex;

pub const FORMAT: &str = "domainos-toolbox-settings";
pub const VERSION: i64 = 1;
pub const EXT: &str = "dostb";
pub const FILE_PREFIX: &str = "DomainOS-Toolbox-settings-";
/// The backup made before an import, put back by "Undo import".
pub const BACKUP: &str = "settings-before-import.dostb";
pub const MAX_BYTES: usize = 1 << 20;
const MAX_GAMES: usize = 500;
const MAX_LIST: usize = 20_000;
const MAX_PROGRAMS: usize = 200;
const MAX_GPU_PROFILES: usize = 50;

/// How a settings value is checked (the same rules the pages and the core apply when they read it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bool,
    Lang,
    /// The tools view's ids: "1,5,12".
    Ids,
    Int(i64, i64),
    /// A mask rule name: "auto", "vcache", "ccd1", "all+nosmt" ...
    MaskName,
    Irq,
    /// A processor mask in hex (stored without 0x).
    Hex,
    /// The processor signature of the manual mask edits.
    Sig,
}

pub struct Key {
    pub name: &'static str,
    kind: Kind,
    pub label: &'static str,
}

const fn k(name: &'static str, kind: Kind, label: &'static str) -> Key {
    Key { name, kind, label }
}

/// The program itself.
pub const PROGRAM: [Key; 8] = [
    k("Language", Kind::Lang, "Language"),
    k("CheckUpdates", Kind::Bool, "Check for updates"),
    k("LiveIrq", Kind::Bool, "Driver latency watch"),
    k("HomeCharts", Kind::Bool, "Live charts on the start page"),
    k("LiveLight", Kind::Bool, "Moving background"),
    k("Advanced", Kind::Bool, "Advanced layout"),
    k("ToolsFav", Kind::Ids, "Favourite tools"),
    k("ToolsRecent", Kind::Ids, "Recent tools"),
];

/// The switches of Auto.
pub const AUTO: [Key; 6] = [
    k("AutoThreads", Kind::Bool, "Thread rules of the games"),
    k("Top5Ideal", Kind::Bool, "Top-5: ideal processors"),
    k("Top5Prio", Kind::Bool, "Top-5: priorities"),
    k("Top5Fixed", Kind::Bool, "Top-5: fixed layout"),
    k("SysPresets", Kind::Bool, "Built-in presets"),
    k("ReapplyMs", Kind::Int(1000, 1_000_000), "Re-apply interval (ms)"),
];

/// Masks and cores: processor numbers of this PC (machine-specific).
pub const CPU: [Key; 13] = [
    k("MaskName", Kind::MaskName, "Mask rule"),
    k("MaskNoSmt", Kind::Bool, "Mask without SMT siblings"),
    k("MaskNoCore0", Kind::Bool, "Mask without core 0"),
    k("MaskAdd", Kind::Hex, "Mask: processors added by hand"),
    k("MaskDrop", Kind::Hex, "Mask: processors taken out by hand"),
    k("MaskSig", Kind::Sig, "Mask: processor signature"),
    k("IrqMode", Kind::Irq, "IRQ refinement of the mask"),
    k("AutoMask", Kind::MaskName, "Mask of the start page"),
    k("AutoNoMask", Kind::Bool, "Home screen mask off"),
    k("GameSetsOn", Kind::Bool, "Game mask"),
    k("GameSetsMask", Kind::Hex, "Game mask: processors"),
    k("GameAffOn", Kind::Bool, "Process affinity"),
    k("GameAffMask", Kind::Hex, "Process affinity: processors"),
];

/// Settings values that are never exported nor imported (shown in the README and checked by a test).
#[cfg_attr(not(test), allow(dead_code))]
pub const EXCLUDED: [&str; 40] = [
    "GameThreadsOn", // the switch is turned on by the user, never by a file
    "TesterKey", "TestBuilds", "UpdateFrom", "UpdateNotified", "PlaybookNotified", "WindowLeft", "WindowTop", "Autostart",
    "SafeDeviceLayout112", "LegacyRawMouseChecked", "GpuOcAtStart", "GpuOcCoreKHz", "GpuOcMemKHz", "GpuOcVoltPct",
    "GpuOcAppliedUtc", "EacGames", "EacConfirmed", "VanguardGames", "VanguardConfirmed", "SysAlwaysConfirmed",
    "SysThreadsConfirmed", "SysThreadsStrict", "SysThreadsMode", "SysThreadsOff", "IdealHint", "GameIdeal", "GameBgLower", "AutoBg",
    "RulesMode", "SelfSample", "WaitProbe", "TimerGuard", "BgOn", "GameClassAbove", "BurstGuard", "BurstGuardSoft",
    "ClosableList", "Flags", "Top5On",
];

pub const SECTIONS: [&str; 6] = ["program", "auto", "games", "cpu", "profiles", "gpu"];

// ---- the data of a file ------------------------------------------------------------------------------------------

/// Settings values of one section: the valid ones, and the names whose value in the file was not valid (those are
/// left as they are on import, never reset).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kv {
    pub values: Vec<(String, String)>,
    pub keep: Vec<String>,
}

impl Kv {
    fn get(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GamesData {
    /// The game list (None: the default list).
    pub watch: Option<String>,
    pub keep_watch: bool,
    pub profiles: Vec<Preset>,
    /// Games whose profile in the file was not valid: their current profile stays.
    pub keep: Vec<String>,
}

impl GamesData {
    /// The game is on the list this section gives.
    fn lists(&self, exe: &str, now: &GamesData) -> bool {
        let watch = if self.keep_watch { &now.watch } else { &self.watch };
        Settings::watch_list(watch.as_deref().unwrap_or(Games::DEFAULT_GAME)).iter().any(|x| ci::eq(x, exe))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CpuData {
    pub kv: Kv,
    /// Programs' cores (exe, hex mask).
    pub programs: Vec<(String, String)>,
    pub keep: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuData {
    pub profiles: Vec<GpuProfile>,
    /// The confirmed undervolt (offset MHz, limit MHz, 2.1.1-test6: memory offset MHz): shown only, never written.
    pub undervolt: Option<(i32, i32, i32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub toolbox: String,
    pub created: String,
    pub cpu: String,
    pub gpu: String,
}

/// A settings file after the checks: only known, valid entries. None = the section is not in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Data {
    pub meta: Meta,
    pub program: Option<Kv>,
    pub auto: Option<Kv>,
    pub games: Option<GamesData>,
    pub cpu: Option<CpuData>,
    pub profiles: Option<Vec<Value>>,
    pub gpu: Option<GpuData>,
    /// What was left out, for the preview ("unknown key X", "value of Y not valid").
    pub skipped: Vec<String>,
}

// ---- checks ------------------------------------------------------------------------------------------------------

fn printable(t: &str, max: usize) -> bool {
    !t.is_empty() && t.chars().count() <= max && !t.chars().any(|c| c.is_control())
}

fn hex_norm(t: &str) -> Option<String> {
    let h = t.trim().trim_start_matches("0x").trim_start_matches("0X");
    if h.is_empty() || h.len() > 16 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u64::from_str_radix(h, 16).ok()?;
    Some(format!("{:X}", v))
}

/// A value in the form the program writes, or None when it is not one the program could have written.
fn norm(kind: Kind, v: &Value) -> Option<String> {
    let t = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Bool(b) if kind == Kind::Bool => return Some(b.to_string()),
        Value::Number(n) if matches!(kind, Kind::Int(..)) => n.to_string(),
        _ => return None,
    };
    match kind {
        Kind::Bool => {
            let l = t.to_ascii_lowercase();
            (l == "true" || l == "false").then_some(l)
        }
        Kind::Lang => {
            let l = t.to_ascii_lowercase();
            L::AVAILABLE.contains(&l.as_str()).then_some(l)
        }
        Kind::Ids => (t.len() <= 200 && t.bytes().all(|c| c.is_ascii_digit() || c == b',')).then_some(t),
        Kind::Int(lo, hi) => parse_int_leading_sign(&t).filter(|x| *x >= lo && *x <= hi).map(|x| x.to_string()),
        Kind::MaskName => {
            let l = t.to_ascii_lowercase();
            (!l.is_empty() && l.len() <= 40 && l.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'+')).then_some(l)
        }
        Kind::Irq => ["Off", "Thread", "Core"].iter().find(|x| ci::eq(x, &t)).map(|x| x.to_string()),
        Kind::Hex => hex_norm(&t),
        Kind::Sig => printable(&t, 200).then_some(t),
    }
}

/// A program name as the lists keep it: "name.exe", no folder, no odd characters.
fn exe_ok(exe: &str) -> bool {
    printable(exe, 100) && ci::ends_with(exe, ".exe") && !exe.contains(['\\', '/', ':', '"', '*', '?', '<', '>', '|'])
}

/// The game list in its stored form ("a.exe, b.exe"), or None when an entry is not a plain program name.
fn watch_norm(t: &str) -> Option<String> {
    if t.len() > MAX_LIST {
        return None;
    }
    let list = Settings::watch_list(t);
    if list.is_empty() || list.len() > MAX_GAMES || !list.iter().all(|e| exe_ok(e)) {
        return None;
    }
    Some(list.join(", "))
}

/// A game profile in the editor's JSON (the shape `opt_profile_save` takes).
fn profile_json(p: &Preset) -> Value {
    let rules: Vec<Value> = p
        .threads
        .iter()
        .map(|r| json!({"title": r.title, "match": r.match_, "pattern": r.pattern, "prio": r.prio, "boost": r.boost, "ideal": r.ideal, "tid": r.tid, "enabled": r.enabled}))
        .collect();
    json!({"exe": p.exe, "class": p.class, "io": p.io, "mem": p.mem, "eco": p.eco, "boost": p.boost, "rules": rules})
}

/// A game profile of a file through the editor's checks.
fn profile_from(v: &Value) -> Result<Preset, String> {
    let exe = s(v, "exe");
    if !exe_ok(&exe) {
        return Err("not a program name".into());
    }
    let mut p = opt::profile_fields(v)?;
    p.exe = exe;
    p.builtin = false;
    Ok(p)
}

fn gpu_json(p: &GpuProfile) -> Value {
    json!({"name": p.name, "core_mhz": p.core_mhz, "mem_mhz": p.mem_mhz, "volt_pct": p.volt_pct, "power_pct": p.power_pct, "volt_mv": p.volt_mv, "vendor": p.vendor})
}

/// A GPU profile of a file: a usable name and every value in the range the overclock window writes (never clamped:
/// a value out of range drops the profile).
fn gpu_from(v: &Value) -> Option<GpuProfile> {
    let o = v.as_object()?;
    if o.keys().any(|k| !["name", "core_mhz", "mem_mhz", "volt_pct", "power_pct", "volt_mv", "vendor"].contains(&k.as_str())) {
        return None;
    }
    let name = GpuProfiles::clean_name(v["name"].as_str())?;
    let int = |k: &str, lo: i64, hi: i64| v[k].as_i64().filter(|x| *x >= lo && *x <= hi).map(|x| x as i32);
    let vendor = v["vendor"].as_str().unwrap_or("");
    if !["", GpuOc::AMD, GpuOc::NVIDIA].contains(&vendor) {
        return None;
    }
    Some(GpuProfile {
        name,
        core_mhz: int("core_mhz", -1000, 1000)?,
        mem_mhz: int("mem_mhz", -3000, 3000)?,
        volt_pct: int("volt_pct", 0, 100)?,
        power_pct: int("power_pct", -100, 100)?,
        volt_mv: int("volt_mv", -500, 0)?,
        vendor: vendor.to_string(),
    })
}

// ---- short names of the hardware ---------------------------------------------------------------------------------

/// "AMD Ryzen 7 7800X3D 8-Core Processor" -> "7800X3D", "13th Gen Intel(R) Core(TM) i5-13600KF" -> "13600KF".
pub fn short_cpu(name: &str) -> String {
    let mut best = String::new();
    // the clock after "@" is not the model ("Intel(R) Xeon(R) CPU E3-1275 v6 @ 3.80GHz" -> "E3-1275")
    for tok in name.split('@').next().unwrap_or("").split_whitespace() {
        let b = tok.as_bytes();
        let t = if b.len() > 3 && (b[0] == b'i' || b[0] == b'I') && b[1].is_ascii_digit() && b[2] == b'-' { &tok[3..] } else { tok };
        if t.chars().filter(|c| c.is_ascii_digit()).count() >= 3 && !ci::ends_with(tok, "-Core") && !t.contains('.') {
            best = t.to_string();
        }
    }
    if best.is_empty() { name.trim().chars().take(40).collect() } else { best }
}

/// "NVIDIA GeForce RTX 5060" -> "RTX 5060", "AMD Radeon RX 7800 XT" -> "RX 7800 XT".
pub fn short_gpu(name: &str) -> String {
    let drop = ["nvidia", "geforce", "amd", "radeon", "intel", "intel(r)", "(r)", "(tm)", "graphics"];
    let t: Vec<&str> = name.split_whitespace().filter(|w| !drop.contains(&w.to_ascii_lowercase().as_str())).collect();
    let s = t.join(" ");
    if s.is_empty() { name.trim().chars().take(40).collect() } else { s.chars().take(40).collect() }
}

/// This PC's processor and main graphics card (short names); "" when not known.
pub fn here() -> (String, String) {
    let cpu = short_cpu(&crate::native::sys::cpu_name());
    let gpu = app::app()
        .and_then(|a| a.facts.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f.main_gpu().map(|g| g.name.clone())))
        .map(|g| short_gpu(&g))
        .unwrap_or_default();
    (cpu, gpu)
}

// ---- the current settings ----------------------------------------------------------------------------------------

fn stored_kv(keys: &[Key]) -> Kv {
    let b = Settings::backend();
    let mut kv = Kv::default();
    for key in keys {
        if let Some(v) = b.try_get("", key.name) {
            if let Some(n) = norm(key.kind, &Value::String(v)) {
                kv.values.push((key.name.to_string(), n));
            }
        }
    }
    kv
}

/// Everything the file carries, as it is set now.
pub fn current(meta: Meta) -> Data {
    let watch = Settings::backend().try_get("", "WatchList").and_then(|w| watch_norm(&w));
    let profiles: Vec<Preset> = Games::export()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Store::preset_of)
        .map(|mut p| {
            if p.class == "high" {
                p.class = "normal".into(); // stored before 2.0.2 and read as Normal (Games::profile)
            }
            if p.io == "high" {
                p.io = "normal".into(); // stored up to 2.1.1, the same
            }
            p
        })
        .filter_map(|p| profile_from(&profile_json(&p)).ok())
        .take(MAX_GAMES)
        .collect();
    let mut programs: Vec<(String, String)> = Settings::load_aff_rules()
        .iter()
        .filter_map(|(e, v)| (exe_ok(e.as_str())).then(|| hex_norm(v).map(|h| (e.as_str().to_string(), h))).flatten())
        .collect();
    programs.sort_by_key(|(e, _)| ci::upper(e));
    programs.truncate(MAX_PROGRAMS);
    let snaps: Vec<Value> = Snapshots::list().as_array().cloned().unwrap_or_default().into_iter().filter(|x| Snapshots::check(x).is_ok()).collect();
    let uv = Undervolt::load();
    Data {
        meta,
        program: Some(stored_kv(&PROGRAM)),
        auto: Some(stored_kv(&AUTO)),
        games: Some(GamesData { watch, keep_watch: false, profiles, keep: Vec::new() }),
        cpu: Some(CpuData { kv: stored_kv(&CPU), programs, keep: Vec::new() }),
        profiles: Some(snaps),
        gpu: Some(GpuData {
            profiles: GpuProfiles::load(None).profiles.into_iter().filter_map(|p| gpu_from(&gpu_json(&p))).take(MAX_GPU_PROFILES).collect(),
            undervolt: (uv.confirmed && uv.limit_mhz > 0).then_some((uv.offset_mhz, uv.limit_mhz, uv.mem_mhz)),
        }),
        skipped: Vec::new(),
    }
}

/// The meta of a new file made on this PC now.
pub fn meta_now() -> Meta {
    let (cpu, gpu) = here();
    Meta { toolbox: AppVersion::display(), created: DateTime::utc_now().to_o(), cpu, gpu }
}

// ---- to and from JSON --------------------------------------------------------------------------------------------

fn kv_json(kv: &Kv) -> Value {
    Value::Object(kv.values.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
}

pub fn to_json(d: &Data) -> Value {
    let mut sec = Map::new();
    if let Some(p) = &d.program {
        sec.insert("program".into(), kv_json(p));
    }
    if let Some(a) = &d.auto {
        sec.insert("auto".into(), kv_json(a));
    }
    if let Some(g) = &d.games {
        let mut o = Map::new();
        if let Some(w) = &g.watch {
            o.insert("WatchList".into(), json!(w));
        }
        o.insert("profiles".into(), Value::Array(g.profiles.iter().map(profile_json).collect()));
        sec.insert("games".into(), Value::Object(o));
    }
    if let Some(c) = &d.cpu {
        let programs: Map<String, Value> = c.programs.iter().map(|(e, m)| (e.clone(), json!(m))).collect();
        sec.insert("cpu".into(), json!({"settings": kv_json(&c.kv), "programs": programs}));
    }
    if let Some(p) = &d.profiles {
        sec.insert("profiles".into(), json!({"list": p}));
    }
    if let Some(g) = &d.gpu {
        let mut o = Map::new();
        o.insert("profiles".into(), Value::Array(g.profiles.iter().map(gpu_json).collect()));
        if let Some((off, lim, mem)) = g.undervolt {
            o.insert("undervolt".into(), json!({"offset_mhz": off, "limit_mhz": lim, "mem_mhz": mem}));
        }
        sec.insert("gpu".into(), Value::Object(o));
    }
    json!({
        "format": FORMAT, "version": VERSION, "toolbox": d.meta.toolbox, "created": d.meta.created,
        "cpu": d.meta.cpu, "gpu": d.meta.gpu, "sections": sec,
    })
}

fn kv_from(sec: &str, v: &Value, keys: &[Key], skipped: &mut Vec<String>) -> Kv {
    let mut kv = Kv::default();
    let Some(o) = v.as_object() else {
        skipped.push(lf!("{0}: the section is damaged", sec));
        return kv;
    };
    for (name, val) in o {
        match keys.iter().find(|k| k.name == name) {
            None => skipped.push(lf!("{0}: unknown setting {1}, left out", sec, name)),
            Some(key) => match norm(key.kind, val) {
                Some(n) => kv.values.push((key.name.to_string(), n)),
                None => {
                    skipped.push(lf!("{0}: the value of {1} is not valid, left as it is", sec, name));
                    kv.keep.push(key.name.to_string());
                }
            },
        }
    }
    // the order of the key list (a JSON object comes sorted by name)
    kv.values.sort_by_key(|(n, _)| keys.iter().position(|k| k.name == n).unwrap_or(usize::MAX));
    kv
}

/// Text (a file or pasted) to checked data. Err for anything that is not a settings file of this format and version.
pub fn parse(text: &str) -> Result<Data, String> {
    if text.len() > MAX_BYTES {
        return Err("The file is too large for a settings file".into());
    }
    let mut t = text.trim().trim_start_matches('\u{feff}').trim();
    // pasted from Discord: a code block
    if let Some(x) = t.strip_prefix("```") {
        t = x.trim_start_matches("json").trim_end().trim_end_matches("```").trim();
    }
    let root: Value = serde_json::from_str(t).map_err(|_| "This is not a file of Toolbox settings".to_string())?;
    if root["format"].as_str() != Some(FORMAT) {
        return Err("This is not a file of Toolbox settings".into());
    }
    match root["version"].as_i64() {
        Some(VERSION) => {}
        Some(v) if v > VERSION => return Err("The file was made by a newer Toolbox: update Toolbox first".into()),
        _ => return Err("The file is damaged".into()),
    }
    let Some(secs) = root["sections"].as_object() else { return Err("The file is damaged".into()) };
    let str_of = |k: &str| root[k].as_str().map(|x| x.chars().filter(|c| !c.is_control()).take(80).collect::<String>()).unwrap_or_default();
    let mut d = Data { meta: Meta { toolbox: str_of("toolbox"), created: str_of("created"), cpu: str_of("cpu"), gpu: str_of("gpu") }, ..Default::default() };
    let mut sk = Vec::new();
    for (name, v) in secs {
        match name.as_str() {
            "program" => d.program = Some(kv_from(name, v, &PROGRAM, &mut sk)),
            "auto" => d.auto = Some(kv_from(name, v, &AUTO, &mut sk)),
            "cpu" => {
                let mut c = CpuData { kv: kv_from(name, &v["settings"], &CPU, &mut sk), ..Default::default() };
                for (k, _) in v.as_object().into_iter().flatten().filter(|(k, _)| *k != "settings" && *k != "programs") {
                    sk.push(lf!("{0}: unknown setting {1}, left out", name, k));
                }
                for (exe, m) in v["programs"].as_object().into_iter().flatten() {
                    match (exe_ok(exe), m.as_str().and_then(hex_norm)) {
                        (true, Some(h)) if c.programs.len() < MAX_PROGRAMS => c.programs.push((exe.clone(), h)),
                        (true, _) => {
                            sk.push(lf!("{0}: the value of {1} is not valid, left as it is", name, exe));
                            c.keep.push(exe.clone());
                        }
                        _ => sk.push(lf!("{0}: {1} is not a program name, left out", name, exe)),
                    }
                }
                d.cpu = Some(c);
            }
            "games" => {
                let mut g = GamesData::default();
                for (k, _) in v.as_object().into_iter().flatten().filter(|(k, _)| *k != "WatchList" && *k != "profiles") {
                    sk.push(lf!("{0}: unknown setting {1}, left out", name, k));
                }
                match v.get("WatchList") {
                    None => {}
                    Some(w) => match w.as_str().and_then(watch_norm) {
                        Some(n) => g.watch = Some(n),
                        None => {
                            sk.push(lf!("{0}: the value of {1} is not valid, left as it is", name, "WatchList"));
                            g.keep_watch = true;
                        }
                    },
                }
                let list = Settings::watch_list(g.watch.as_deref().unwrap_or(Games::DEFAULT_GAME));
                for p in v["profiles"].as_array().into_iter().flatten() {
                    let exe = s(p, "exe");
                    match profile_from(p) {
                        Ok(pr) if list.iter().any(|x| ci::eq(x, &pr.exe)) && !g.profiles.iter().any(|q| ci::eq(&q.exe, &pr.exe)) => g.profiles.push(pr),
                        Ok(pr) => sk.push(lf!("{0}: the profile of {1} is not for a game of the list, left out", name, pr.exe)),
                        Err(e) => {
                            sk.push(lf!("{0}: the profile of {1} is not valid ({2}), left as it is", name, &exe, L::t(&e).to_string()));
                            if exe_ok(&exe) {
                                g.keep.push(exe);
                            }
                        }
                    }
                }
                d.games = Some(g);
            }
            "profiles" => {
                let mut list = Vec::new();
                for x in v["list"].as_array().into_iter().flatten() {
                    if Snapshots::check(x).is_ok() && list.len() < Snapshots::MAX {
                        list.push(x.clone());
                    } else {
                        sk.push(lf!("{0}: the profile {1} is not valid, left out", name, x["name"].as_str().unwrap_or("?")));
                    }
                }
                d.profiles = Some(list);
            }
            "gpu" => {
                let mut g = GpuData::default();
                for x in v["profiles"].as_array().into_iter().flatten() {
                    match gpu_from(x) {
                        Some(p) if g.profiles.len() < MAX_GPU_PROFILES && !g.profiles.iter().any(|q| ci::eq(&q.name, &p.name)) => g.profiles.push(p),
                        _ => sk.push(lf!("{0}: the profile {1} is not valid, left out", name, x["name"].as_str().unwrap_or("?"))),
                    }
                }
                if let Some(u) = v.get("undervolt") {
                    let off = u["offset_mhz"].as_i64().filter(|x| *x >= 0 && *x <= (NvOc::CAP_UNDERVOLT_CORE_KHZ / 1000) as i64);
                    let lim = u["limit_mhz"].as_i64().filter(|x| *x > 0 && *x <= 10_000);
                    // 2.1.1-test6: the memory offset (a test5 file has none: 0), inside the range NvOc ever writes
                    let mem = match u.get("mem_mhz") {
                        None => Some(0),
                        Some(m) => m.as_i64().filter(|x| *x >= (NvOc::FLOOR_KHZ / 1000) as i64 && *x <= (NvOc::CAP_MEMORY_KHZ / 1000) as i64),
                    };
                    match (off, lim, mem) {
                        (Some(o), Some(l), Some(m)) => g.undervolt = Some((o as i32, l as i32, m as i32)),
                        _ => sk.push(lf!("{0}: the value of {1} is not valid, left as it is", name, "undervolt")),
                    }
                }
                d.gpu = Some(g);
            }
            _ => sk.push(lf!("Unknown section {0}, left out", name)),
        }
    }
    d.skipped = sk;
    Ok(d)
}

// ---- preview -----------------------------------------------------------------------------------------------------

fn shown(kind: Kind, v: Option<&str>) -> String {
    match (kind, v) {
        (_, None) => L::t("default").to_string(),
        (Kind::Bool, Some(x)) => L::t(if x == "true" { "On" } else { "Off" }).to_string(),
        (Kind::Lang, Some(x)) => L::name_of(x).to_string(),
        (Kind::Hex, Some(x)) => format!("0x{}", x),
        (_, Some(x)) => x.to_string(),
    }
}

fn row(name: impl Into<String>, was: impl Into<String>, will: impl Into<String>) -> Value {
    json!({"name": name.into(), "was": was.into(), "will": will.into()})
}

fn kv_rows(keys: &[Key], now: &Kv, new: &Kv, rows: &mut Vec<Value>) {
    for key in keys {
        if new.keep.iter().any(|k| k == key.name) {
            continue;
        }
        let (a, b) = (now.get(key.name), new.get(key.name));
        // a missing value is the built-in default: "default -> On" is no change when On is the default
        let eff = |v: Option<&str>| v.map(|x| x.to_string()).or_else(|| Settings::default_of(key.name)).map(|x| ci::lower(&x));
        if a != b && eff(a) != eff(b) {
            rows.push(row(L::t(key.label), shown(key.kind, a), shown(key.kind, b)));
        }
    }
}

fn rules_text(p: Option<&Preset>) -> String {
    match p {
        None => L::t("none").to_string(),
        Some(p) => lf!("{0} rules", p.threads.len() as i32),
    }
}

fn gpu_text(p: Option<&GpuProfile>) -> String {
    match p {
        None => L::t("none").to_string(),
        Some(p) => format!("{:+}/{:+} MHz {}% {:+}% {} mV", p.core_mhz, p.mem_mhz, p.volt_pct, p.power_pct, p.volt_mv),
    }
}

fn differs(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && !ci::eq(a, b)
}

/// The preview: per section in the file, its rows "was -> will be", whether it is machine-specific and why, and
/// whether it is ticked at first (machine-specific sections never are).
pub fn preview(d: &Data, now: &Data, here_cpu: &str, here_gpu: &str) -> Value {
    let mut out = Vec::new();
    let unknown = L::t("unknown").to_string();
    let cpu_why = if differs(here_cpu, &d.meta.cpu) {
        lf!("Processor differs: {0} here, {1} in the file. Processor numbers may mean other cores here.", here_cpu, &d.meta.cpu)
    } else {
        lf!("Processor numbers of {0}: check them before importing.", if d.meta.cpu.is_empty() { &unknown } else { &d.meta.cpu })
    };
    let mut push = |key: &str, name: &str, machine: bool, why: String, rows: Vec<Value>, note: String| {
        let n = rows.len();
        out.push(json!({"key": key, "name": name, "machine": machine, "why": why, "rows": rows, "changes": n, "ticked": !machine && n > 0, "note": note}));
    };
    if let (Some(new), Some(cur)) = (&d.program, &now.program) {
        let mut rows = Vec::new();
        kv_rows(&PROGRAM, cur, new, &mut rows);
        push("program", L::t("Program"), false, String::new(), rows, String::new());
    }
    if let (Some(new), Some(cur)) = (&d.auto, &now.auto) {
        let mut rows = Vec::new();
        kv_rows(&AUTO, cur, new, &mut rows);
        push("auto", L::t("Auto switches"), false, String::new(), rows, String::new());
    }
    if let (Some(new), Some(cur)) = (&d.games, &now.games) {
        let mut rows = Vec::new();
        if !new.keep_watch && new.watch != cur.watch {
            let w = |x: &Option<String>| x.clone().unwrap_or_else(|| L::t("default").to_string());
            rows.push(row(L::t("Games"), w(&cur.watch), w(&new.watch)));
        }
        let mut exes: Vec<String> = cur.profiles.iter().chain(new.profiles.iter()).map(|p| p.exe.clone()).collect();
        exes.sort_by_key(|e| ci::upper(e));
        exes.dedup_by(|a, b| ci::eq(a, b));
        for exe in exes.iter().filter(|e| !new.keep.iter().any(|k| ci::eq(k, e))) {
            let a = cur.profiles.iter().find(|p| ci::eq(&p.exe, exe));
            let b = new.profiles.iter().find(|p| ci::eq(&p.exe, exe));
            if b.is_none() && !new.lists(exe, cur) {
                continue; // stays, as an unticked game keeps its edited profile
            }
            if a.map(profile_json) != b.map(profile_json) {
                rows.push(row(lf!("Game profile: {0}", exe), rules_text(a), rules_text(b)));
            }
        }
        let ideal = new.profiles.iter().any(|p| p.threads.iter().any(|r| !r.ideal.is_empty()));
        let why = if ideal { lf!("Rules of these games pick processor numbers. {0}", &cpu_why) } else { String::new() };
        push("games", L::t("Games and their profiles"), ideal, why, rows, L::t("The anti-cheat switches are not in the file: games under an anti-cheat stay locked as before.").to_string());
    }
    if let (Some(new), Some(cur)) = (&d.cpu, &now.cpu) {
        let mut rows = Vec::new();
        kv_rows(&CPU, &cur.kv, &new.kv, &mut rows);
        let mut exes: Vec<String> = cur.programs.iter().chain(new.programs.iter()).map(|p| p.0.clone()).collect();
        exes.sort_by_key(|e| ci::upper(e));
        exes.dedup_by(|a, b| ci::eq(a, b));
        for exe in exes.iter().filter(|e| !new.keep.iter().any(|k| ci::eq(k, e))) {
            let f = |l: &Vec<(String, String)>| l.iter().find(|p| ci::eq(&p.0, exe)).map(|p| format!("0x{}", p.1)).unwrap_or_else(|| L::t("none").to_string());
            let (a, b) = (f(&cur.programs), f(&new.programs));
            if a != b {
                rows.push(row(lf!("Program cores: {0}", exe), a, b));
            }
        }
        push("cpu", L::t("Masks and cores"), true, cpu_why.clone(), rows, String::new());
    }
    if let (Some(new), Some(cur)) = (&d.profiles, &now.profiles) {
        let mut rows = Vec::new();
        for x in new {
            let name = x["name"].as_str().unwrap_or("");
            let old = cur.iter().find(|y| y["name"].as_str() == Some(name));
            let strip = |v: &Value| {
                let mut v = v.clone();
                v["when"] = Value::Null;
                v
            };
            if old.map(strip) != Some(strip(x)) {
                rows.push(row(lf!("Saved profile: {0}", name), if old.is_some() { L::t("saved") } else { L::t("none") }, L::t("from the file")));
            }
        }
        push("profiles", L::t("Saved profiles"), true, lf!("Saved profiles hold processor masks. {0}", &cpu_why), rows, L::t("Added to the Profiles tool by name; nothing is applied.").to_string());
    }
    if let (Some(new), Some(cur)) = (&d.gpu, &now.gpu) {
        let mut rows = Vec::new();
        let mut list = cur.profiles.clone();
        for p in &new.profiles {
            if let Some(name) = gpu_name(&list, p) {
                rows.push(row(lf!("GPU profile: {0}", &name), gpu_text(None), gpu_text(Some(p))));
                list.push(GpuProfile { name, ..p.clone() });
            }
        }
        let why = if differs(here_gpu, &d.meta.gpu) {
            lf!("Different graphics card: {0} here, {1} in the file.", here_gpu, &d.meta.gpu)
        } else {
            lf!("Clock values of {0}: each card reaches other clocks.", if d.meta.gpu.is_empty() { &unknown } else { &d.meta.gpu })
        };
        let mut note = L::t("Added to the GPU profile list only: nothing is applied to the card.").to_string();
        if let Some((o, l, m)) = new.undervolt {
            note += " ";
            note += &lf!("Undervolt in the file: +{0} MHz, limit {1} MHz, memory {2:+0;-0;0} MHz (not imported; set it in the overclock window if it suits this card).", o, l, m);
        }
        push("gpu", L::t("GPU profiles"), true, why, rows, note);
    }
    let total: u64 = out.iter().map(|x| x["changes"].as_u64().unwrap_or(0)).sum();
    json!({
        "ok": true,
        "source": {"toolbox": d.meta.toolbox, "created": d.meta.created.chars().take(10).collect::<String>(), "cpu": d.meta.cpu, "gpu": d.meta.gpu},
        "here": {"cpu": here_cpu, "gpu": here_gpu},
        "skipped": d.skipped,
        "sections": out,
        "changes": total,
    })
}

// ---- apply -------------------------------------------------------------------------------------------------------

/// The name an imported GPU profile gets; None when the list already has it. A name that is taken by other values is
/// never overwritten: that profile may be the one applied at start, and its values are the user's.
fn gpu_name(list: &[GpuProfile], p: &GpuProfile) -> Option<String> {
    for i in 0.. {
        let tag = match i {
            0 => String::new(),
            1 => " (imported)".to_string(),
            _ => format!(" (imported {})", i),
        };
        let mut base = p.name.clone();
        while base.encode_utf16().count() + tag.len() > GpuProfiles::MAX_NAME {
            base.pop();
        }
        let name = format!("{}{}", base.trim_end(), tag);
        match list.iter().find(|q| ci::eq(&q.name, &name)) {
            None => return Some(name),
            Some(q) if *q == (GpuProfile { name: q.name.clone(), ..p.clone() }) => return None,
            Some(_) => {}
        }
    }
    None
}

fn apply_kv(keys: &[Key], kv: &Kv) -> Result<(), String> {
    for key in keys {
        if kv.keep.iter().any(|k| k == key.name) {
            continue;
        }
        match kv.get(key.name) {
            Some(v) => Settings::set(key.name, v)?,
            None => {
                if Settings::try_stored(key.name) {
                    Settings::reset(key.name)?;
                }
            }
        }
    }
    Ok(())
}

/// Writes the chosen sections. Nothing outside the allow-list can be written: `d` holds only checked entries.
pub fn apply(d: &Data, sections: &[String]) -> Result<Vec<String>, String> {
    let on = |k: &str| sections.iter().any(|s| s == k);
    let mut done = Vec::new();
    if let (true, Some(kv)) = (on("program"), &d.program) {
        let lang_before = Settings::backend().try_get("", "Language");
        apply_kv(&PROGRAM, kv)?;
        if Settings::backend().try_get("", "Language") != lang_before {
            L::load(&Settings::language());
        }
        done.push("program".to_string());
    }
    if let (true, Some(kv)) = (on("auto"), &d.auto) {
        apply_kv(&AUTO, kv)?;
        done.push("auto".to_string());
    }
    if let (true, Some(g)) = (on("games"), &d.games) {
        if !g.keep_watch {
            match &g.watch {
                Some(w) => Settings::set("WatchList", w)?,
                None => {
                    if Settings::try_stored("WatchList") {
                        Settings::reset("WatchList")?;
                    }
                }
            }
        }
        let mut list: Vec<Value> = g.profiles.iter().map(Store::preset_value).collect();
        for v in stored_games()?.as_array().into_iter().flatten() {
            let exe = v["exe"].as_str().unwrap_or_default();
            let imported = g.profiles.iter().any(|p| ci::eq(&p.exe, exe));
            if !imported && (g.keep.iter().any(|k| ci::eq(k, exe)) || !Games::is_game(exe)) {
                list.push(v.clone());
            }
        }
        Games::import(&Value::Array(list))?;
        done.push("games".to_string());
    }
    if let (true, Some(c)) = (on("cpu"), &d.cpu) {
        apply_kv(&CPU, &c.kv)?;
        for (exe, v) in Settings::load_aff_rules().iter() {
            if hex_norm(v).is_some() && !c.keep.iter().any(|k| ci::eq(k, exe.as_str())) {
                Settings::save_aff_rule(exe.as_str(), "")?;
            }
        }
        for (exe, m) in &c.programs {
            Settings::save_aff_rule(exe, m)?;
        }
        done.push("cpu".to_string());
    }
    if let (true, Some(list)) = (on("profiles"), &d.profiles) {
        Snapshots::replace_all(&list.iter().fold(Snapshots::stored()?, |l, x| Snapshots::put(&l, x.clone())))?;
        done.push("profiles".to_string());
    }
    if let (true, Some(g)) = (on("gpu"), &d.gpu) {
        let mut store = gpu_store()?;
        for p in &g.profiles {
            if let Some(name) = gpu_name(&store.profiles, p) {
                store.put(&name, p.core_mhz, p.mem_mhz, p.volt_pct, p.power_pct, p.volt_mv, Some(&p.vendor));
            }
        }
        store.save(None)?;
        done.push("gpu".to_string());
    }
    Ok(done)
}

// ---- files -------------------------------------------------------------------------------------------------------

pub fn text_of(d: &Data, pretty: bool) -> String {
    let v = to_json(d);
    if pretty { serde_json::to_string_pretty(&v).unwrap_or_default() } else { v.to_string() }
}

pub fn file_name(created: &str) -> String {
    let day: String = created.chars().take(10).filter(|c| c.is_ascii_digit() || *c == '-').collect();
    format!("{}{}.{}", FILE_PREFIX, if day.is_empty() { "settings".to_string() } else { day }, EXT)
}

fn backup_path() -> Result<std::path::PathBuf, String> {
    Ok(crate::base::state_dir::store_dir()?.join(BACKUP))
}

pub fn backup_exists() -> bool {
    backup_path().map(|p| p.is_file()).unwrap_or(false)
}

/// When the import that Undo import takes back was made ("yyyy-MM-dd"); "" when there is none.
pub fn backup_day() -> String {
    if !backup_exists() {
        return String::new();
    }
    Backup::read().ok().flatten().map(|b| b.created.chars().take(10).collect()).unwrap_or_default()
}

/// The import: a backup first, then the chosen sections. A backup of an earlier import that was not undone keeps its
/// values, so Undo import always leads back to the user's own settings. An error puts everything back at once.
pub fn import(d: &Data, sections: &[String], meta: Meta) -> Result<Vec<String>, String> {
    if sections.is_empty() {
        return Err("Nothing is ticked".into());
    }
    let now = Raw::now()?;
    let earlier = match Backup::read() {
        // it can never be undone any more: kept beside the new one
        Err(e) if e == backup::DAMAGED => {
            std::fs::rename(backup_path()?, backup_path()?.with_extension("dostb.bad")).map_err(|e| e.to_string())?;
            None
        }
        r => r?,
    };
    let mut b = match &earlier {
        None => Backup { created: meta.created, sections: Vec::new(), before: now.clone(), after: None },
        Some(e) => Backup { before: e.undone(&now, Later::PutBack).0, after: None, ..e.clone() },
    };
    b.sections.extend(sections.iter().filter(|s| !b.sections.contains(s)).cloned().collect::<Vec<_>>());
    b.save()?;
    let e = match apply(d, sections) {
        Ok(done) => match Raw::now() {
            Ok(after) => {
                b.after = Some(after);
                let _ = b.save(); // the backup of before the import is there already
                return Ok(done);
            }
            Err(e) => e,
        },
        Err(e) => e,
    };
    let back = Raw::now().and_then(|half| now.write(&half, sections)).and_then(|_| match &earlier {
        Some(e) => e.save(),
        None => std::fs::remove_file(backup_path()?).map_err(|e| e.to_string()),
    });
    L::load(&Settings::language());
    Err(match back {
        Ok(()) => lf!("{0}. Nothing was imported, the settings are as before.", L::t(&e)),
        Err(b) => lf!("{0}. Not everything could be put back ({1}): press Undo import.", L::t(&e), L::t(&b)),
    })
}

/// What Undo import answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undone {
    Done,
    /// Nothing was written: these were changed after the import, the user decides.
    Ask(Vec<String>),
}

/// Undo import: only the imported sections, only what the import changed. The backup goes when everything is back.
pub fn undo(later: Option<Later>) -> Result<Undone, String> {
    let b = Backup::read()?.ok_or_else(|| "There is no import to undo".to_string())?;
    let now = Raw::now()?;
    let (want, changed) = b.undone(&now, later.unwrap_or(Later::Keep));
    if later.is_none() && !changed.is_empty() {
        return Ok(Undone::Ask(changed));
    }
    want.write(&now, &b.sections)?;
    L::load(&Settings::language());
    std::fs::remove_file(backup_path()?).map_err(|e| e.to_string())?;
    Ok(Undone::Done)
}

/// A file the user picked (a full path): at most 1 MiB, a regular file.
pub fn read_file(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    let md = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !md.is_file() {
        return Err("Choose a settings file".into());
    }
    if md.len() > MAX_BYTES as u64 {
        return Err("The file is too large for a settings file".into());
    }
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "This is not a file of Toolbox settings".to_string())
}

// ---- the page calls ----------------------------------------------------------------------------------------------

/// The data of the last preview (what "Import" writes).
static PENDING: Mutex<Option<Data>> = Mutex::new(None);

fn game_running() -> bool {
    app::hub().map(|h| h.auto.game_pid() != 0).unwrap_or(false)
}

fn configure() {
    if let Some(h) = app::hub() {
        h.configure();
    }
    if let Some(ap) = app::app() {
        let h = ap.hub.clone();
        ap.opt.queue(Box::new(move || h.auto.relayout()), false, true);
    }
}

fn err(e: &str) -> Value {
    json!({"ok": false, "error": L::t(e)})
}

fn export_file() -> Value {
    let meta = meta_now();
    let name = file_name(&meta.created);
    let text = text_of(&current(meta), true);
    match crate::ffi::update_service::UpdateService::put_in_downloads(&name, text.as_bytes()) {
        Some(p) => {
            crate::ffi::update_service::UpdateService::show_file(&p);
            did(lf!("Settings exported to {0}", &p), Sev::Info);
            json!({"ok": true, "file": p})
        }
        None => err("The Downloads folder cannot be written (missing or a link)"),
    }
}

fn import_preview(a: &Value) -> Value {
    let text = if a.get("file").is_some_and(|f| f.as_str().is_some_and(|x| !x.is_empty())) {
        match read_file(&s(a, "file")) {
            Ok(t) => t,
            Err(e) => return err(&e),
        }
    } else {
        s(a, "text")
    };
    match parse(&text) {
        Ok(d) => {
            let (cpu, gpu) = here();
            let v = preview(&d, &current(Meta::default()), &cpu, &gpu);
            *lock(&PENDING) = Some(d);
            v
        }
        Err(e) => {
            *lock(&PENDING) = None;
            err(&e)
        }
    }
}

fn import_apply(a: &Value) -> Value {
    if game_running() {
        return err("Not while a game runs: close the game first");
    }
    let Some(d) = lock(&PENDING).take() else { return err("Read the file again") };
    let sections: Vec<String> = a["sections"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).filter(|x| SECTIONS.contains(x)).map(|x| x.to_string()).collect();
    match import(&d, &sections, meta_now()) {
        Ok(done) => {
            configure();
            did(lf!("Settings imported: {0}", done.join(", ")), Sev::Info);
            json!({"ok": true, "sections": done})
        }
        Err(e) => {
            configure();
            did(lf!("Settings import failed: {0}", L::t(&e).to_string()), Sev::Warn);
            err(&e)
        }
    }
}

/// {"later": "" | "back" | "keep"}: "" asks when values the import changed were changed again since then.
fn import_undo(a: &Value) -> Value {
    if game_running() {
        return err("Not while a game runs: close the game first");
    }
    let later = match s(a, "later").as_str() {
        "back" => Some(Later::PutBack),
        "keep" => Some(Later::Keep),
        _ => None,
    };
    match undo(later) {
        Ok(Undone::Ask(changed)) => json!({"ok": false, "ask": true, "changed": changed}),
        Ok(Undone::Done) => {
            configure();
            did(L::t("Settings import undone: the settings from before the import are back"), Sev::Info);
            json!({"ok": true})
        }
        Err(e) => err(&e),
    }
}

pub fn get(name: &str, _a: &Value) -> Option<Value> {
    Some(match name {
        "settings_text" => json!({"text": text_of(&current(meta_now()), false)}),
        _ => return None,
    })
}

pub fn do_(name: &str, a: &Value) -> Option<Value> {
    Some(match name {
        "settings_export" => export_file(),
        "settings_import_preview" => import_preview(a),
        "settings_import_apply" => import_apply(a),
        "settings_import_undo" => import_undo(a),
        "settings_import_cancel" => {
            *lock(&PENDING) = None;
            json!({})
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
