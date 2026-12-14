//! Profiles of the settings (the "Profiles" tool, 1.17.6-test9): a snapshot holds only what the user set in the
//! Toolbox itself: the games and their edited profiles and rules, the two core tools of the game, the programs with
//! their cores, the system threads switch, the favourites. Nothing of Windows is in it. A snapshot can be applied,
//! written to a file in Downloads and read back from such a file.

use crate::auto::games::Games;
use crate::base::file::{read_json, Stored};
use crate::base::settings::Settings;
use serde_json::{json, Value};

pub struct Snapshots;

impl Snapshots {
    pub const APP: &'static str = "domain-os-toolbox-settings";
    pub const STORE: &'static str = "snapshots.json";
    pub const MAX: usize = 20;
    pub const FILE_PREFIX: &'static str = "Toolbox-settings-";
    /// The settings a snapshot carries (name, kind): nothing else is ever written from a snapshot.
    pub const KEYS: [&'static str; 10] = ["WatchList", "SysThreadsStrict", "SysThreadsMode", "SysThreadsOff", "GameSetsOn", "GameSetsMask", "GameAffOn", "GameAffMask", "LiveIrq", "ToolsFav"];

    /// What the Toolbox is set to now.
    pub fn capture(name: &str, when: &str) -> Value {
        let mut settings = serde_json::Map::new();
        for k in Self::KEYS {
            settings.insert(k.to_string(), json!(Settings::get(k)));
        }
        let programs: serde_json::Map<String, Value> = Settings::load_aff_rules().iter().map(|(k, v)| (k.as_str().to_string(), json!(v))).collect();
        json!({"app": Self::APP, "version": 1, "name": name, "when": when, "settings": settings, "games": Games::export(), "programs": programs})
    }

    /// A snapshot is taken only when it is one of ours and every value has the expected shape.
    pub fn check(s: &Value) -> Result<(), String> {
        if s["app"].as_str() != Some(Self::APP) || s["version"].as_i64() != Some(1) {
            return Err("This is not a file of Toolbox settings".into());
        }
        if s["name"].as_str().map(|n| n.trim().is_empty() || n.chars().count() > 60).unwrap_or(true) {
            return Err("The profile has no name".into());
        }
        let Some(set) = s["settings"].as_object() else { return Err("The file is damaged".into()) };
        for (k, v) in set {
            let text = v.as_str().ok_or_else(|| "The file is damaged".to_string())?;
            if !Self::KEYS.contains(&k.as_str()) || text.len() > 4000 {
                return Err("The file holds settings this version does not know".into());
            }
            if k == "SysThreadsMode" && !["", "game", "always"].contains(&text) {
                return Err("The file is damaged".into());
            }
            if k.ends_with("Mask") && !text.is_empty() && u64::from_str_radix(text.trim_start_matches("0x"), 16).is_err() {
                return Err("The file is damaged".into());
            }
        }
        if !s["games"].is_array() || !s["programs"].is_object() {
            return Err("The file is damaged".into());
        }
        for (exe, v) in s["programs"].as_object().into_iter().flatten() {
            let ok = v.as_str().map(|t| u64::from_str_radix(t.trim_start_matches("0x"), 16).is_ok()).unwrap_or(false);
            if !ok || !exe.to_ascii_lowercase().ends_with(".exe") || exe.contains(['\\', '/', ':']) {
                return Err("The file is damaged".into());
            }
        }
        Ok(())
    }

    /// Writes a snapshot into the settings. The caller configures the program afterwards.
    pub fn apply(s: &Value) -> Result<(), String> {
        Self::check(s)?;
        for (k, v) in s["settings"].as_object().into_iter().flatten() {
            Settings::set(k, v.as_str().unwrap_or(""))?;
        }
        Games::import(&s["games"])?;
        for (exe, _) in Settings::load_aff_rules().iter() {
            let _ = Settings::save_aff_rule(exe.as_str(), "");
        }
        for (exe, v) in s["programs"].as_object().into_iter().flatten() {
            Settings::save_aff_rule(exe, v.as_str().unwrap_or(""))?;
        }
        Ok(())
    }

    /// A safe file name for a profile: letters, digits, '-' and '_' stay, the rest becomes '-'.
    pub fn file_name(name: &str) -> String {
        let core: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
        format!("{}{}.json", Self::FILE_PREFIX, if core.is_empty() { "profile".to_string() } else { core })
    }

    // ---- the list (pure) ---------------------------------------------------------------------------------------

    pub fn put(list: &Value, snap: Value) -> Value {
        let mut v: Vec<Value> = list.as_array().cloned().unwrap_or_default();
        v.retain(|x| x["name"] != snap["name"]);
        v.push(snap);
        if v.len() > Self::MAX {
            let cut = v.len() - Self::MAX;
            v.drain(..cut);
        }
        Value::Array(v)
    }

    pub fn without(list: &Value, name: &str) -> Value {
        Value::Array(list.as_array().cloned().unwrap_or_default().into_iter().filter(|x| x["name"].as_str() != Some(name)).collect())
    }

    // ---- the files ---------------------------------------------------------------------------------------------

    fn path() -> Result<std::path::PathBuf, String> {
        Ok(crate::base::state_dir::store_dir()?.join(Self::STORE))
    }

    /// The saved profiles for display: an unreadable file shows none (and is never replaced, see `stored`).
    pub fn list() -> Value {
        Self::stored().unwrap_or_else(|_| json!([]))
    }

    /// The saved profiles to change and write back. Err: the file is there but cannot be read now. A damaged file counts
    /// as empty; `save_list` keeps it as "snapshots.json.bad".
    pub fn stored() -> Result<Value, String> {
        match read_json(&Self::path()?, Value::is_array) {
            Stored::Ok(v) => Ok(v),
            Stored::Locked(e) => Err(e),
            Stored::Missing | Stored::Damaged => Ok(json!([])),
        }
    }

    /// Replaces the whole list (2.1.1-test5: the settings file's import and its undo; every entry was checked).
    pub fn replace_all(v: &Value) -> Result<(), String> {
        Self::save_list(v)
    }

    fn save_list(v: &Value) -> Result<(), String> {
        super::util::save_user_json(&Self::path()?, &serde_json::to_string_pretty(v).map_err(|e| e.to_string())?)
    }

    pub fn get(name: &str) -> Option<Value> {
        Self::list().as_array().and_then(|l| l.iter().find(|x| x["name"].as_str() == Some(name)).cloned())
    }

    pub fn save(name: &str, when: &str) -> Result<(), String> {
        let snap = Self::capture(name.trim(), when);
        Self::check(&snap)?;
        Self::save_list(&Self::put(&Self::stored()?, snap))
    }

    pub fn delete(name: &str) -> Result<(), String> {
        Self::save_list(&Self::without(&Self::stored()?, name))
    }

    /// Writes the profile to a new file in `dir` (Downloads), never through a link and never over another file (Toolbox
    /// runs as administrator, the folder is the user's); the path of the file.
    pub fn export(name: &str, dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let snap = Self::get(name).ok_or_else(|| "The profile is not there any more".to_string())?;
        let text = serde_json::to_string_pretty(&snap).map_err(|e| e.to_string())?;
        crate::ffi::update_service::UpdateService::put_in(dir, &Self::file_name(name), text.as_bytes()).map(Into::into).ok_or_else(|| "The file could not be written to Downloads".to_string())
    }

    /// The files of profiles that lie in `dir` (Downloads), newest first.
    pub fn files(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                let m = e.metadata().ok()?;
                (m.is_file() && m.len() <= 1 << 20 && n.starts_with(Self::FILE_PREFIX) && n.to_ascii_lowercase().ends_with(".json")).then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), n))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v.into_iter().map(|x| x.1).take(20).collect()
    }

    /// Reads a file of `dir` into the list of profiles (it is not applied by this); the profile's name.
    pub fn import(file: &str, dir: &std::path::Path) -> Result<String, String> {
        if !file.starts_with(Self::FILE_PREFIX) || file.contains(['\\', '/', ':']) {
            return Err("This is not a file of Toolbox settings".into());
        }
        let text = std::fs::read_to_string(dir.join(file)).map_err(|e| e.to_string())?;
        let snap: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "The file is damaged".to_string())?;
        Self::check(&snap)?;
        let name = snap["name"].as_str().unwrap_or("").to_string();
        Self::save_list(&Self::put(&Self::stored()?, snap))?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(name: &str) -> Value {
        json!({"app": Snapshots::APP, "version": 1, "name": name, "when": "2026-12-02", "settings": {"GameSetsOn": "True", "GameSetsMask": "FC", "WatchList": "cs2.exe"}, "games": [], "programs": {"discord.exe": "3"}})
    }

    /// Only a file of ours with known settings and well-formed values is taken: nothing else can be written from it.
    #[test]
    fn a_snapshot_is_checked_before_anything_is_written() {
        assert!(Snapshots::check(&snap("Мой")).is_ok());
        let mut s = snap("x");
        s["app"] = json!("other");
        assert!(Snapshots::check(&s).is_err());
        let mut s = snap("x");
        s["settings"]["TesterKey"] = json!("DOST-1");
        assert!(Snapshots::check(&s).is_err(), "a setting outside the list is refused");
        let mut s = snap("x");
        s["settings"]["GameSetsMask"] = json!("zz");
        assert!(Snapshots::check(&s).is_err());
        let mut s = snap("x");
        s["programs"] = json!({"..\\evil.exe": "1"});
        assert!(Snapshots::check(&s).is_err());
        let mut s = snap("x");
        s["programs"] = json!({"a.exe": "not hex"});
        assert!(Snapshots::check(&s).is_err());
        assert!(Snapshots::check(&snap("")).is_err());
        assert!(Snapshots::check(&json!({})).is_err());
    }

    #[test]
    fn the_list_keeps_one_profile_per_name_and_the_newest_twenty() {
        let mut l = json!([]);
        l = Snapshots::put(&l, snap("a"));
        l = Snapshots::put(&l, snap("a"));
        assert_eq!(1, l.as_array().unwrap().len());
        for i in 0..30 {
            l = Snapshots::put(&l, snap(&format!("p{}", i)));
        }
        assert_eq!(Snapshots::MAX, l.as_array().unwrap().len());
        assert!(l.as_array().unwrap().iter().all(|x| x["name"] != "a"), "the oldest are dropped");
        let l = Snapshots::without(&l, "p29");
        assert_eq!(Snapshots::MAX - 1, l.as_array().unwrap().len());
    }

    #[test]
    fn the_file_name_of_a_profile_is_safe() {
        assert_eq!("Toolbox-settings-My-set.json", Snapshots::file_name("My set"));
        assert_eq!("Toolbox-settings-------evil.json", Snapshots::file_name("..\\..\\evil"));
        assert_eq!("Toolbox-settings-profile.json", Snapshots::file_name("  "));
        assert!(Snapshots::file_name("Мой профиль").contains("Мой-профиль"));
    }

    /// A file is written, found in the folder, read back as the same profile; a foreign file name is refused.
    #[test]
    fn a_profile_goes_to_a_file_and_comes_back() {
        let dir = std::env::temp_dir().join(format!("dos-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = snap("Вечер");
        std::fs::write(dir.join(Snapshots::file_name("Вечер")), s.to_string()).unwrap();
        std::fs::write(dir.join("other.json"), "{}").unwrap();
        assert_eq!(vec![Snapshots::file_name("Вечер")], Snapshots::files(&dir));
        assert!(Snapshots::import("other.json", &dir).is_err());
        assert!(Snapshots::import("..\\Toolbox-settings-x.json", &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A damaged snapshots.json is kept beside the new one, an unreadable one is not replaced.
    #[test]
    fn a_list_that_cannot_be_read_is_never_wiped() {
        let _g = crate::base::hooks::static_hooks();
        let _b = Settings::scoped_backend(std::sync::Arc::new(crate::base::settings::MemorySettingsBackend::new()));
        let dir = std::env::temp_dir().join(format!("dos-snaps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d2 = dir.clone();
        crate::base::state_dir::STORE_DIR_HOOK.set(Some(std::sync::Arc::new(move || d2.clone())));
        let f = dir.join(Snapshots::STORE);
        std::fs::write(&f, "[{").unwrap();
        Snapshots::save("a", "2026-12-13").unwrap();
        assert_eq!("[{", std::fs::read_to_string(dir.join("snapshots.json.bad")).unwrap());
        assert_eq!(1, Snapshots::list().as_array().unwrap().len());
        std::fs::remove_file(&f).unwrap();
        std::fs::create_dir(&f).unwrap(); // stands for a locked file
        assert!(Snapshots::save("b", "2026-12-13").is_err() && Snapshots::delete("a").is_err() && f.is_dir());
        crate::base::state_dir::STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
