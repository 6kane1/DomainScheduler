//! The settings file (2.1.1-test5): round trip, what is never exported, strict checks, machine-specific sections,
//! undo. A memory settings backend and a scratch state folder: nothing of the PC is read or changed.

use super::*;
use crate::base::ci::CiMapExt;
use crate::base::hooks::static_hooks;
use crate::base::model::ThreadRule;
use crate::base::settings::{ISettingsBackend, MemorySettingsBackend};
use std::sync::Arc;

/// The state folder of a test: a scratch folder (never the real one), removed at the end.
struct TempStore(std::path::PathBuf);

impl TempStore {
    fn new(tag: &str) -> TempStore {
        let d = std::env::temp_dir().join(format!("dos-transfer-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d2 = d.clone();
        crate::base::state_dir::STORE_DIR_HOOK.set(Some(Arc::new(move || d2.clone())));
        TempStore(d)
    }
}

impl Drop for TempStore {
    fn drop(&mut self) {
        crate::base::state_dir::STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn meta(cpu: &str, gpu: &str) -> Meta {
    Meta { toolbox: "2.1.1-test5".into(), created: "2026-12-10T12:00:00Z".into(), cpu: cpu.into(), gpu: gpu.into() }
}

fn rule(pattern: &str, prio: &str, ideal: &str) -> ThreadRule {
    ThreadRule { match_: "desc".into(), pattern: pattern.into(), prio: prio.into(), ideal: ideal.into(), title: "t".into(), enabled: true, ..Default::default() }
}

/// A PC where the user set something in every section, plus secrets, backups and markers that must never travel.
fn fill(set_a: bool) {
    let set = |k: &str, v: &str| Settings::set(k, v).unwrap();
    set("Language", "en");
    set("LiveIrq", if set_a { "true" } else { "false" });
    set("ToolsFav", if set_a { "1,5,12" } else { "3" });
    set("ToolsRecent", "7,1");
    set("AutoThreads", if set_a { "false" } else { "true" });
    set("Top5Prio", "false");
    set("ReapplyMs", if set_a { "5000" } else { "20000" });
    set("MaskName", if set_a { "vcache" } else { "all" });
    set("MaskAdd", "3");
    set("MaskSig", "AMD Ryzen 7 7800X3D|16");
    set("IrqMode", "Thread");
    set("GameSetsOn", "true");
    set("GameSetsMask", if set_a { "FC" } else { "F0" });
    set("WatchList", if set_a { "cs2.exe, game.exe" } else { "cs2.exe, other.exe" });
    Settings::save_aff_rule("discord.exe", if set_a { "3" } else { "C" }).unwrap();
    if set_a {
        Settings::save_aff_rule("obs64.exe", "F").unwrap();
    }
    // secrets, machine values, markers
    set("TesterKey", "DOST-SECRET-KEY-123");
    set("WindowLeft", "1234");
    set("EacGames", "true");
    set("EacConfirmed", "true");
    set("UpdateNotified", "2.1.1-test4");
    set("GpuOcAtStart", "true");
    Settings::backend().set("Flags", "gpu-oc", "true").unwrap();
    let mut p = Games::blank(if set_a { "game.exe" } else { "other.exe" });
    p.class = "above".into();
    p.threads = vec![rule("*Render*", "above", ""), rule("*Audio*", "below", "")];
    Games::save(&p).unwrap();
    Snapshots::save(if set_a { "Evening" } else { "Morning" }, "2026-12-01").unwrap();
    let mut g = GpuProfiles::load(None);
    g.put(if set_a { "Daily" } else { "Quiet" }, 150, 500, 0, 5, 0, Some("nvidia"));
    g.set_at_start(Some(if set_a { "Daily" } else { "Quiet" }));
    g.save(None).unwrap();
}

fn put_state_files(dir: &std::path::Path) {
    std::fs::write(dir.join("gpu-undervolt.json"), r#"{"On":true,"Confirmed":true,"OffsetMhz":150,"LimitMhz":2900,"Pending":true,"PendingOffsetMhz":377,"PendingLimitMhz":3377,"SeenMaxMhz":2752,"MemMhz":500,"PendingMemMhz":900}"#).unwrap();
    std::fs::write(dir.join("nvidia-backup.json"), r#"{"marker":"NVBACKUP-SECRET"}"#).unwrap();
    std::fs::write(dir.join("devices-backup.json"), r#"{"marker":"DEVBACKUP-SECRET"}"#).unwrap();
    std::fs::write(dir.join("session.json"), r#"{"marker":"SESSION-SECRET"}"#).unwrap();
    std::fs::write(dir.join("log.txt"), "LOG-SECRET").unwrap();
}

fn without_meta(d: &Data) -> Value {
    let mut v = to_json(d);
    for k in ["toolbox", "created", "cpu", "gpu"] {
        v[k] = Value::Null;
    }
    v
}

fn all() -> Vec<String> {
    SECTIONS.iter().map(|s| s.to_string()).collect()
}

/// Export on one PC, import every section on a clean one: the same settings come out; the undervolt is only shown.
#[test]
fn export_then_import_gives_the_same_settings() {
    let _g = static_hooks();
    let text;
    let before;
    {
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let st = TempStore::new("rt-a");
        fill(true);
        put_state_files(&st.0);
        before = current(meta("7800X3D", "RTX 5060"));
        assert_eq!(Some((150, 2900, 500)), before.gpu.as_ref().unwrap().undervolt);
        text = text_of(&before, true);
    }
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let st = TempStore::new("rt-b");
    let d = parse(&text).unwrap();
    assert!(d.skipped.is_empty(), "{:?}", d.skipped);
    assert_eq!(d, Data { skipped: Vec::new(), ..before.clone() });
    import(&d, &all(), meta("7800X3D", "RTX 5060")).unwrap();
    let after = current(meta("7800X3D", "RTX 5060"));
    let mut want = before.clone();
    want.gpu.as_mut().unwrap().undervolt = None; // never written to the card or its state file
    assert_eq!(without_meta(&want), without_meta(&after));
    assert!(!st.0.join("gpu-undervolt.json").exists(), "the undervolt of a file is never written");
    assert_eq!("", GpuProfiles::load(None).at_start, "no GPU profile is marked to be applied at start");
    // a second export of the imported settings is the same text (but for the meta)
    assert_eq!(without_meta(&parse(&text_of(&after, false)).unwrap()), without_meta(&want));
}

/// The tester key, licence-like values, window place, anti-cheat confirmations, flags and every backup or marker file
/// never get into the file.
#[test]
fn secrets_backups_and_markers_are_never_exported() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let st = TempStore::new("secret");
    fill(true);
    put_state_files(&st.0);
    let text = text_of(&current(meta("7800X3D", "RTX 5060")), true);
    for bad in ["DOST-SECRET-KEY-123", "1234", "NVBACKUP-SECRET", "DEVBACKUP-SECRET", "SESSION-SECRET", "LOG-SECRET", "377", "Pending", "SeenMax", "AtStart"] {
        assert!(!text.contains(bad), "{} leaked into the file", bad);
    }
    // (a saved Profile keeps its own fixed keys, Snapshots::KEYS, checked by Snapshots::check: left out of this scan)
    let mut outside = serde_json::from_str::<Value>(&text).unwrap();
    outside["sections"]["profiles"] = Value::Null;
    let outside = outside.to_string();
    for k in EXCLUDED {
        assert!(!outside.contains(&format!("\"{}\"", k)), "{} is in the file", k);
        assert!(!PROGRAM.iter().chain(AUTO.iter()).chain(CPU.iter()).any(|x| x.name == k), "{} is both allowed and excluded", k);
    }
    // the same values planted in a file are refused on import
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["sections"]["program"]["TesterKey"] = json!("DOST-EVIL");
    v["sections"]["program"]["EacGames"] = json!("true");
    v["sections"]["program"]["Flags"] = json!("true");
    v["sections"]["auto"]["GpuOcAtStart"] = json!("true");
    let _b2 = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let d = parse(&v.to_string()).unwrap();
    assert_eq!(4, d.skipped.len(), "{:?}", d.skipped);
    import(&d, &all(), meta("", "")).unwrap();
    for k in ["TesterKey", "EacGames", "GpuOcAtStart"] {
        assert!(!Settings::try_stored(k), "{} was written by an import", k);
    }
    assert!(Settings::backend().try_get("Flags", "gpu-oc").is_none());
}

/// Wrong format or version fails the whole file; unknown keys and invalid values are left out (and invalid values
/// leave the current setting alone, never reset it).
#[test]
fn unknown_and_invalid_values_are_rejected() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("invalid");
    assert!(parse("not json").is_err());
    assert!(parse(r#"{"format":"other","version":1,"sections":{}}"#).is_err());
    assert!(parse(r#"{"format":"domainos-toolbox-settings","version":2,"sections":{}}"#).is_err());
    assert!(parse(r#"{"format":"domainos-toolbox-settings","version":1}"#).is_err());
    assert!(parse(&format!("{{\"format\":\"domainos-toolbox-settings\",\"version\":1,\"sections\":{{}},\"pad\":\"{}\"}}", "x".repeat(MAX_BYTES))).is_err());
    Settings::set("Language", "en").unwrap();
    Settings::set("ReapplyMs", "5000").unwrap();
    Settings::set("LiveIrq", "true").unwrap();
    Settings::set("MaskName", "vcache").unwrap();
    Settings::save_aff_rule("keep.exe", "3").unwrap();
    let doc = json!({
        "format": FORMAT, "version": 1,
        "sections": {
            "program": {"Language": "xx", "LiveIrq": "maybe", "ToolsFav": "1;rm -rf", "Unknown": "1"},
            "auto": {"ReapplyMs": "5", "AutoThreads": "false"},
            "evil": {"a": 1},
            "cpu": {"settings": {"MaskName": "../../x", "GameSetsMask": "zz", "IrqMode": "Core"},
                    "programs": {"..\\evil.exe": "1", "keep.exe": "not hex", "new.exe": "0xF0"}},
            "games": {"WatchList": "cs2.exe", "profiles": [
                {"exe": "cs2.exe", "class": "realtime", "io": "normal", "mem": "normal", "eco": "off", "boost": "", "rules": []},
                {"exe": "notalisted.exe", "class": "normal", "io": "normal", "mem": "normal", "eco": "off", "boost": "", "rules": []}]},
            "gpu": {"profiles": [{"name": "Hot", "core_mhz": 5000, "mem_mhz": 0, "volt_pct": 0, "power_pct": 0, "volt_mv": 0, "vendor": "nvidia"},
                                 {"name": "Ok", "core_mhz": 100, "mem_mhz": 0, "volt_pct": 0, "power_pct": 0, "volt_mv": 0, "vendor": "nvidia", "extra": 1}],
                    "undervolt": {"offset_mhz": 9999, "limit_mhz": 2900}},
        }
    });
    let d = parse(&doc.to_string()).unwrap();
    let sk = d.skipped.join("\n");
    for want in ["Language", "LiveIrq", "ToolsFav", "Unknown", "ReapplyMs", "evil", "MaskName", "GameSetsMask", "evil.exe", "keep.exe", "cs2.exe", "notalisted.exe", "Hot", "Ok", "undervolt"] {
        assert!(sk.contains(want), "{} is not reported: {}", want, sk);
    }
    assert!(d.gpu.as_ref().unwrap().profiles.is_empty());
    import(&d, &all(), meta("", "")).unwrap();
    assert_eq!("en", Settings::get("Language"), "an invalid value leaves the setting alone");
    assert_eq!("true", Settings::get("LiveIrq"));
    assert_eq!("5000", Settings::get("ReapplyMs"));
    assert_eq!("vcache", Settings::get("MaskName"));
    assert_eq!("false", Settings::get("AutoThreads"));
    assert_eq!("Core", Settings::get("IrqMode"));
    assert!(!Settings::try_stored("Unknown"));
    let r = Settings::load_aff_rules();
    assert_eq!(Some(&"3".to_string()), r.ci_get("keep.exe"), "the program with an invalid value keeps its cores");
    assert_eq!(Some(&"F0".to_string()), r.ci_get("new.exe"));
    assert!(r.ci_get("..\\evil.exe").is_none());
    assert!(GpuProfiles::load(None).profiles.is_empty());
}

/// Processor masks, saved Profiles, GPU profiles and games whose rules name processors start unticked, with why.
#[test]
fn machine_specific_sections_are_unticked_by_default() {
    let _g = static_hooks();
    let text;
    {
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let st = TempStore::new("ms-a");
        fill(true);
        put_state_files(&st.0);
        text = text_of(&current(meta("13600KF", "RTX 4070")), false);
    }
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("ms-b");
    fill(false);
    let d = parse(&text).unwrap();
    let p = preview(&d, &current(Meta::default()), "7800X3D", "RTX 5060");
    let sec = |k: &str| p["sections"].as_array().unwrap().iter().find(|s| s["key"] == k).cloned().unwrap();
    for k in ["cpu", "profiles", "gpu"] {
        assert_eq!(true, sec(k)["machine"], "{}", k);
        assert_eq!(false, sec(k)["ticked"], "{}", k);
        assert!(sec(k)["changes"].as_u64().unwrap() > 0, "{}", k);
    }
    assert!(sec("cpu")["why"].as_str().unwrap().contains("7800X3D") && sec("cpu")["why"].as_str().unwrap().contains("13600KF"));
    assert!(sec("gpu")["why"].as_str().unwrap().contains("RTX 4070"));
    assert!(sec("gpu")["note"].as_str().unwrap().contains("2900"), "the undervolt of the file is shown");
    assert!(sec("gpu")["note"].as_str().unwrap().contains("memory +500 MHz"), "with its memory offset (2.1.1-test6)");
    for k in ["program", "auto", "games"] {
        assert_eq!(false, sec(k)["machine"], "{}", k);
        assert_eq!(true, sec(k)["ticked"], "{}", k);
    }
    assert!(sec("program")["rows"].as_array().unwrap().iter().any(|r| r["was"] == "Off" && r["will"] == "On"));
    // a rule that names an ideal processor makes the games section machine-specific
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["sections"]["games"]["profiles"][0]["rules"][0]["ideal"] = json!("4");
    let d = parse(&v.to_string()).unwrap();
    let p = preview(&d, &current(Meta::default()), "7800X3D", "RTX 5060");
    let g = p["sections"].as_array().unwrap().iter().find(|s| s["key"] == "games").cloned().unwrap();
    assert_eq!(true, g["machine"]);
    assert_eq!(false, g["ticked"]);
}

/// Undo import puts back exactly what was set before (lists replaced, keys the import added removed).
#[test]
fn undo_import_restores_the_settings_from_before() {
    let _g = static_hooks();
    let text;
    {
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let _st = TempStore::new("undo-a");
        fill(true);
        Settings::set("HomeCharts", "false").unwrap();
        text = text_of(&current(meta("", "")), false);
    }
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let st = TempStore::new("undo-b");
    fill(false);
    let before = without_meta(&current(Meta::default()));
    assert!(!backup_exists());
    import(&parse(&text).unwrap(), &all(), meta("", "")).unwrap();
    assert!(backup_exists());
    let mid = without_meta(&current(Meta::default()));
    assert_ne!(before, mid);
    assert_eq!("false", Settings::get("HomeCharts"));
    assert_eq!(2, GpuProfiles::load(None).profiles.len(), "GPU profiles are added to the list");
    undo(None).unwrap();
    assert_eq!(before, without_meta(&current(Meta::default())));
    assert!(!Settings::try_stored("HomeCharts"), "a key the import added is removed again");
    assert_eq!("Quiet", GpuProfiles::load(None).at_start, "the start mark of a kept profile survives");
    assert!(!backup_exists());
    assert!(undo(None).is_err(), "nothing left to undo");
    assert!(!st.0.join(BACKUP).exists());
}

#[test]
fn only_the_ticked_sections_are_written() {
    let _g = static_hooks();
    let text;
    {
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let _st = TempStore::new("tick-a");
        fill(true);
        text = text_of(&current(meta("", "")), false);
    }
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("tick-b");
    fill(false);
    import(&parse(&text).unwrap(), &["program".to_string()], meta("", "")).unwrap();
    assert_eq!("1,5,12", Settings::get("ToolsFav"));
    assert_eq!("all", Settings::get("MaskName"), "the processor section was not ticked");
    assert_eq!("20000", Settings::get("ReapplyMs"));
    assert!(import(&parse(&text).unwrap(), &[], meta("", "")).is_err());
}

#[test]
fn pasted_text_and_names() {
    let t = format!("```json\n{}\n```", json!({"format": FORMAT, "version": 1, "sections": {"program": {"LiveIrq": "true"}}}));
    let d = parse(&t).unwrap();
    assert_eq!(Some("true"), d.program.as_ref().unwrap().get("LiveIrq"));
    assert_eq!("7800X3D", short_cpu("AMD Ryzen 7 7800X3D 8-Core Processor"));
    assert_eq!("13600KF", short_cpu("13th Gen Intel(R) Core(TM) i5-13600KF"));
    assert_eq!("285K", short_cpu("Intel(R) Core(TM) Ultra 9 285K"));
    assert_eq!("E3-1275", short_cpu("Intel(R) Xeon(R) CPU E3-1275 v6 @ 3.80GHz"));
    assert_eq!("RTX 5060", short_gpu("NVIDIA GeForce RTX 5060"));
    assert_eq!("RX 7800 XT", short_gpu("AMD Radeon RX 7800 XT"));
    assert_eq!("DomainOS-Toolbox-settings-2026-12-10.dostb", file_name("2026-12-10T12:00:00Z"));
}

/// 2.1.1-test6: the undervolt of a file carries its memory offset; a test5 file without one reads as 0, a memory offset
/// outside what NvOc ever writes (-300..+1500 MHz) is reported and left out.
#[test]
fn the_undervolt_of_a_file_carries_the_memory_offset() {
    let uv = |u: Value| {
        let doc = json!({"format": FORMAT, "version": 1, "sections": {"gpu": {"profiles": [], "undervolt": u}}});
        parse(&doc.to_string()).unwrap()
    };
    let d = uv(json!({"offset_mhz": 150, "limit_mhz": 2900, "mem_mhz": 1000}));
    assert_eq!(Some((150, 2900, 1000)), d.gpu.as_ref().unwrap().undervolt);
    let d = uv(json!({"offset_mhz": 150, "limit_mhz": 2900}));
    assert_eq!(Some((150, 2900, 0)), d.gpu.as_ref().unwrap().undervolt);
    for bad in [5000, -900] {
        let d = uv(json!({"offset_mhz": 150, "limit_mhz": 2900, "mem_mhz": bad}));
        assert_eq!(None, d.gpu.as_ref().unwrap().undervolt);
        assert!(d.skipped.join("\n").contains("undervolt"), "{:?}", d.skipped);
    }
}

// ---- 2.1.1-test7: undo takes back the import and nothing else ------------------------------------------------------

/// A file with only these sections.
fn file(sections: Value) -> Data {
    let d = parse(&json!({"format": FORMAT, "version": 1, "sections": sections}).to_string()).unwrap();
    assert!(d.skipped.is_empty(), "{:?}", d.skipped);
    d
}

fn import_of(sections: Value) -> Result<Vec<String>, String> {
    let names: Vec<String> = sections.as_object().unwrap().keys().cloned().collect();
    import(&file(sections), &names, meta("", ""))
}

fn own(exe: &str, class: &str) -> Preset {
    let mut p = Games::blank(exe);
    p.class = class.into();
    p.threads = vec![rule("*Own*", "above", "")];
    p
}

/// What the filters of the file format refuse: undoing an import of another section loses none of it, and neither does
/// an import of these very sections.
#[test]
fn what_the_file_cannot_carry_survives_an_import_and_its_undo() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("raw");
    fill(false);
    let long: Vec<String> = (0..700).map(|i| format!("game{i}.exe")).collect();
    Settings::set_watch(&long).unwrap();
    Games::save(&own("unticked.exe", "above")).unwrap();
    Games::save(&own("game1.exe", "high")).unwrap();
    Settings::save_aff_rule("named.exe", "vcache").unwrap();
    let before = Raw::now().unwrap();
    import_of(json!({"program": {"LiveIrq": "true"}})).unwrap();
    assert_eq!("true", Settings::get("LiveIrq"));
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!(before, Raw::now().unwrap());
    // the sections that hold them
    import_of(json!({"games": {"WatchList": "cs2.exe", "profiles": []}, "cpu": {"settings": {}, "programs": {"new.exe": "3"}}})).unwrap();
    assert_eq!(vec!["cs2.exe"], Games::list());
    assert!(Games::is_own("unticked.exe") && Games::is_own("game1.exe"), "a game that is not on the list keeps its profile");
    assert_eq!(Some(&"vcache".to_string()), Settings::load_aff_rules().ci_get("named.exe"));
    assert!(Settings::load_aff_rules().ci_get("discord.exe").is_none());
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!(before, Raw::now().unwrap());
}

/// A profile stored with the class High is read as Normal: it is exported that way, not dropped.
#[test]
fn a_profile_with_the_old_class_high_is_exported() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("high");
    Games::save(&own("cs2.exe", "high")).unwrap();
    let g = current(meta("", "")).games.unwrap();
    assert_eq!(("cs2.exe", "normal"), (g.profiles[0].exe.as_str(), g.profiles[0].class.as_str()));
}

#[test]
fn what_was_made_after_the_import_stays() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("later");
    fill(false);
    let gpu = json!({"profiles": [{"name": "Shared", "core_mhz": 10, "mem_mhz": 0, "volt_pct": 0, "power_pct": 0, "volt_mv": 0, "vendor": "nvidia"}]});
    import_of(json!({"games": {"WatchList": "cs2.exe, shared.exe", "profiles": [profile_json(&own("shared.exe", "above"))]}, "gpu": gpu})).unwrap();
    Games::save(&own("mine.exe", "above")).unwrap();
    let mut g = GpuProfiles::load(None);
    g.put("Mine", 20, 0, 0, 0, 0, Some("nvidia"));
    g.save(None).unwrap();
    Settings::set("LiveIrq", "true").unwrap(); // a section that was not imported
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert!(Games::is_own("mine.exe") && !Games::is_own("shared.exe") && Games::is_own("other.exe"));
    assert_eq!(vec!["cs2.exe", "other.exe"], Games::list());
    let names: Vec<String> = GpuProfiles::load(None).profiles.iter().map(|p| p.name.clone()).collect();
    assert_eq!(vec!["Quiet", "Mine"], names);
    assert_eq!("true", Settings::get("LiveIrq"));
}

/// An imported value the user changed again: nothing is written before he chose.
#[test]
fn undo_asks_about_values_changed_after_the_import() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("ask");
    fill(false);
    let run = |later: &str| {
        Settings::set("LiveIrq", "false").unwrap();
        import_of(json!({"program": {"LiveIrq": "true", "ToolsFav": "7", "ToolsRecent": "4"}})).unwrap();
        Settings::set("ToolsFav", later).unwrap();
        Settings::set("ToolsRecent", "1,2").unwrap(); // opening a tool is no reason to ask
        assert_eq!(Undone::Ask(vec!["Favourite tools".into()]), undo(None).unwrap());
        assert_eq!(("true", later), (Settings::get("LiveIrq").as_str(), Settings::get("ToolsFav").as_str()), "nothing is written while it asks");
    };
    run("9");
    assert_eq!(Undone::Done, undo(Some(Later::Keep)).unwrap());
    assert_eq!(("false", "9"), (Settings::get("LiveIrq").as_str(), Settings::get("ToolsFav").as_str()));
    run("10");
    assert_eq!(Undone::Done, undo(Some(Later::PutBack)).unwrap());
    assert_eq!(("false", "9"), (Settings::get("LiveIrq").as_str(), Settings::get("ToolsFav").as_str()), "9 was the value before this import");
}

#[test]
fn a_second_import_keeps_the_first_backup() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("two");
    fill(false);
    let before = Raw::now().unwrap();
    import_of(json!({"program": {"LiveIrq": "true", "ToolsFav": "7"}})).unwrap();
    import_of(json!({"program": {"LiveIrq": "true", "ToolsFav": "8"}, "cpu": {"settings": {"GameSetsMask": "1"}, "programs": {}}})).unwrap();
    assert_eq!("8", Settings::get("ToolsFav"));
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!(before, Raw::now().unwrap());
}

/// A backend that refuses one key, as a registry value with other rights would.
struct Refusing(MemorySettingsBackend, &'static str, std::sync::atomic::AtomicBool);
impl ISettingsBackend for Refusing {
    fn try_get(&self, sub: &str, name: &str) -> Option<String> {
        self.0.try_get(sub, name)
    }
    fn set(&self, sub: &str, name: &str, value: &str) -> Result<(), String> {
        if name == self.1 && self.2.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("access denied".into());
        }
        self.0.set(sub, name, value)
    }
    fn delete(&self, sub: &str, name: &str) -> Result<(), String> {
        self.0.delete(sub, name)
    }
    fn names(&self, sub: &str) -> Vec<String> {
        self.0.names(sub)
    }
}

/// An import that fails in the middle puts back what it had written; the backup of an earlier import stays as it was.
#[test]
fn a_failed_import_rolls_back() {
    let _g = static_hooks();
    let back = Arc::new(Refusing(MemorySettingsBackend::new(), "GameSetsMask", Default::default()));
    let _b = Settings::scoped_backend(back.clone());
    let _st = TempStore::new("fail");
    fill(false);
    let bad = json!({"program": {"LiveIrq": "true"}, "games": {"WatchList": "shared.exe", "profiles": []}, "cpu": {"settings": {"GameSetsMask": "1"}, "programs": {}}});
    let before = Raw::now().unwrap();
    back.2.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(import_of(bad.clone()).unwrap_err().contains("access denied"));
    assert_eq!(before, Raw::now().unwrap());
    assert!(!backup_exists(), "there is nothing to undo");
    import_of(json!({"program": {"ToolsFav": "7"}})).unwrap();
    let mid = Raw::now().unwrap();
    assert!(import_of(bad).is_err());
    assert_eq!(mid, Raw::now().unwrap());
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!(before, Raw::now().unwrap());
}

/// The profile applied at start is the user's own: an imported one of the same name is added under another name.
#[test]
fn an_imported_gpu_profile_never_becomes_the_start_profile() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let _st = TempStore::new("start");
    fill(false);
    let gpu = |core: i32| json!({"gpu": {"profiles": [{"name": "quiet", "core_mhz": core, "mem_mhz": 1500, "volt_pct": 100, "power_pct": 0, "volt_mv": 0, "vendor": "nvidia"}]}});
    let shown = preview(&file(gpu(300)), &current(Meta::default()), "", "");
    assert_eq!("GPU profile: quiet (imported)", shown["sections"][0]["rows"][0]["name"]);
    import_of(gpu(300)).unwrap();
    import_of(gpu(300)).unwrap(); // the same file again: already there
    import_of(gpu(301)).unwrap();
    let g = GpuProfiles::load(None);
    assert_eq!(vec!["Quiet", "quiet (imported)", "quiet (imported 2)"], g.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
    assert_eq!(Some(150), g.start_profile().map(|p| p.core_mhz));
    let long = GpuProfile { name: "x".repeat(40), core_mhz: 1, ..Default::default() };
    let name = gpu_name(&[long.clone()], &GpuProfile { core_mhz: 2, ..long }).unwrap();
    assert_eq!(Some(name.clone()), GpuProfiles::clean_name(Some(&name)));
}

#[test]
fn an_import_never_writes_over_files_it_cannot_read() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let st = TempStore::new("broken");
    fill(false);
    for (name, text) in [(GpuProfiles::FILE_NAME, "{\"Profiles\":[{\"Name\":5}]}"), (GpuProfiles::FILE_NAME, "{")] {
        let good = std::fs::read(st.0.join(name)).ok();
        std::fs::write(st.0.join(name), text).unwrap();
        assert!(import_of(json!({"program": {"ToolsFav": "7"}})).is_err(), "{name}");
        assert_eq!("3", Settings::get("ToolsFav"));
        assert_eq!(text, std::fs::read_to_string(st.0.join(name)).unwrap());
        match good {
            Some(b) => std::fs::write(st.0.join(name), b).unwrap(),
            None => std::fs::remove_file(st.0.join(name)).unwrap(),
        }
    }
    std::fs::write(st.0.join(BACKUP), "{").unwrap();
    assert!(undo(None).is_err());
    import_of(json!({"program": {"ToolsFav": "7"}})).unwrap();
    assert_eq!("{", std::fs::read_to_string(st.0.join(format!("{BACKUP}.bad"))).unwrap());
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!("3", Settings::get("ToolsFav"));
}

/// A backup of 2.1.1-test5 or test6 is a filtered export: what it holds goes back, what it lacks stays.
#[test]
fn a_backup_of_test5_is_still_undone() {
    let _g = static_hooks();
    let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
    let st = TempStore::new("old");
    fill(false);
    let text = text_of(&current(meta("", "")), true);
    std::fs::write(st.0.join(BACKUP), text).unwrap();
    Settings::set("ToolsFav", "7").unwrap();
    Games::save(&own("unticked.exe", "above")).unwrap();
    assert_eq!("2026-12-10", backup_day());
    assert_eq!(Undone::Done, undo(None).unwrap());
    assert_eq!("3", Settings::get("ToolsFav"));
    assert!(Games::is_own("unticked.exe") && !backup_exists());
}

#[test]
fn a_file_without_a_version_is_damaged_not_newer() {
    for v in [json!({"format": FORMAT, "sections": {}}), json!({"format": FORMAT, "version": 0, "sections": {}})] {
        assert_eq!("The file is damaged", parse(&v.to_string()).unwrap_err());
    }
    assert!(parse(&json!({"format": FORMAT, "version": 2, "sections": {}}).to_string()).unwrap_err().contains("newer"));
}
