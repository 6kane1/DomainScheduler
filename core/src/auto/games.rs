//! The games Auto handles and their profiles (1.17.6-test8).
//!
//! A game is a program of the list (setting "Watch", `cs2.exe` by default). Its profile is a [`Preset`]: the process
//! part (class, I/O priority, memory priority, power saving, priority boost) and the thread rules, top-down, the
//! first rule that fits a thread wins. A game the program ships a profile for starts with that factory profile;
//! any other game starts with an empty one. An edited profile is stored in `games.json` in the data folder and marked
//! "own"; a reset removes the stored copy.

use crate::base::ci::{self, CiMap, CiMapExt};
use crate::base::hooks::lock;
use crate::base::model::{Preset, ThreadRule};
use crate::base::settings::Settings;
use crate::system::Store;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;

/// The stored profiles, cached per file (tests point the data folder elsewhere).
static CACHE: Mutex<Option<(PathBuf, CiMap<Preset>)>> = Mutex::new(None);

pub struct Games;

impl Games {
    pub const DEFAULT_GAME: &'static str = "cs2.exe";

    fn rule(title: &str, pattern: &str, prio: &str) -> ThreadRule {
        ThreadRule {
            match_: if pattern.ends_with(".dll") { "module".into() } else { "desc".into() },
            pattern: pattern.into(),
            prio: prio.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    /// The profile the program ships for a game; None for a game it has none for.
    pub fn factory(exe: &str) -> Option<Preset> {
        if !ci::eq(exe, "cs2.exe") {
            return None;
        }
        // Source 2. The class, I/O and memory priority are the Windows defaults, power saving is off, the process'
        // priority boost is left as Windows has it. The main thread two steps up, the render thread and the job pool
        // one step up, the spatial-audio and video libraries down. No preferred core.
        let mut p = Preset { exe: exe.to_string(), class: "normal".into(), io: "normal".into(), mem: "normal".into(), eco: "off".into(), builtin: true, ..Default::default() };
        p.threads = vec![
            Self::rule("Main thread", "*MainThrd*", "highest"),
            Self::rule("Render", "*D3D11RenderThread*", "above"),
            Self::rule("Job pool", "*GlobPool*", "above"),
            Self::rule("Spatial audio", "embree3.dll", "lowest"),
            Self::rule("Spatial audio", "phonon.dll", "lowest"),
            Self::rule("Video", "video64.dll", "below"),
        ];
        Some(p)
    }

    /// A game without a factory profile starts with nothing to change (the Windows defaults, no rules).
    pub fn blank(exe: &str) -> Preset {
        Preset { exe: exe.to_string(), class: "normal".into(), io: "normal".into(), mem: "normal".into(), eco: "off".into(), ..Default::default() }
    }

    fn path() -> Option<PathBuf> {
        Store::dir().ok().map(|d| d.join("games.json"))
    }

    fn stored() -> CiMap<Preset> {
        let Some(path) = Self::path() else { return CiMap::new() };
        let mut c = lock(&CACHE);
        if let Some((p, m)) = c.as_ref() {
            if *p == path {
                return m.clone();
            }
        }
        let mut m: CiMap<Preset> = CiMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(root) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
                for v in root.get("games").and_then(|g| g.as_array()).into_iter().flatten() {
                    if let Some(mut p) = Store::preset_of(v) {
                        if !p.exe.trim().is_empty() {
                            p.builtin = false;
                            let exe = p.exe.clone();
                            m.ci_insert(&exe, p);
                        }
                    }
                }
            }
        }
        *c = Some((path, m.clone()));
        m
    }

    fn write(m: &CiMap<Preset>) -> Result<(), String> {
        let path = Self::path().ok_or_else(|| "the data folder is not available".to_string())?;
        let mut list: Vec<&Preset> = m.values().collect();
        list.sort_by_key(|p| ci::upper(&p.exe));
        let root = json!({"version": 1, "games": list.into_iter().map(Store::preset_value).collect::<Vec<_>>()});
        let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        *lock(&CACHE) = Some((path, m.clone()));
        Ok(())
    }

    /// The edited profiles as they are stored (for a snapshot of the settings).
    pub fn export() -> Value {
        let m = Self::stored();
        let mut list: Vec<&Preset> = m.values().collect();
        list.sort_by_key(|p| ci::upper(&p.exe));
        Value::Array(list.into_iter().map(Store::preset_value).collect())
    }

    /// Replaces the edited profiles with those of a snapshot; an entry that is not a profile is left out.
    pub fn import(list: &Value) -> Result<(), String> {
        let mut m: CiMap<Preset> = CiMap::new();
        for v in list.as_array().into_iter().flatten() {
            if let Some(mut p) = Store::preset_of(v) {
                if !p.exe.trim().is_empty() {
                    p.builtin = false;
                    let exe = p.exe.clone();
                    m.ci_insert(&exe, p);
                }
            }
        }
        Self::write(&m)
    }

    /// The games of the list, in the stored order; never empty (the default game).
    pub fn list() -> Vec<String> {
        let w = Settings::watch();
        if w.is_empty() { vec![Self::DEFAULT_GAME.to_string()] } else { w }
    }

    pub fn is_game(exe: &str) -> bool {
        Self::list().iter().any(|g| ci::eq(g, exe))
    }

    /// True when the user's own (edited) profile is stored for the game.
    pub fn is_own(exe: &str) -> bool {
        Self::stored().ci_get(exe).is_some()
    }

    /// The profile Auto applies to the game: the user's own, else the factory one, else an empty one.
    pub fn profile(exe: &str) -> Preset {
        if let Some(p) = Self::stored().ci_get(exe) {
            let mut p = p.clone();
            if p.class == "high" {
                p.class = "normal".into(); // could be chosen before 2.0.2 and was never applied
            }
            return p;
        }
        Self::factory(exe).unwrap_or_else(|| Self::blank(exe))
    }

    /// Stores the profile as the user's own. A profile equal to the factory one is not stored (it stays "factory").
    pub fn save(p: &Preset) -> Result<(), String> {
        let mut own = p.clone();
        own.builtin = false;
        own.enabled = true;
        let mut m = Self::stored();
        let same = Self::factory(&own.exe).map(|mut f| { f.builtin = false; f == own }).unwrap_or(false);
        if same {
            m.ci_remove(&own.exe);
        } else {
            let exe = own.exe.clone();
            m.ci_insert(&exe, own);
        }
        Self::write(&m)
    }

    /// Back to the factory profile (or to an empty one for a game without it).
    pub fn reset(exe: &str) -> Result<(), String> {
        let mut m = Self::stored();
        if m.ci_remove(exe).is_none() {
            return Ok(());
        }
        Self::write(&m)
    }

    /// Adds a game to the list. The name is a file name with ".exe"; a path is cut to its last part.
    pub fn add(exe: &str) -> Result<String, String> {
        let name = exe.trim().rsplit(['\\', '/']).next().unwrap_or("").trim().to_string();
        let name = if name.is_empty() || ci::lower(&name).ends_with(".exe") { name } else { format!("{name}.exe") };
        if name.len() < 5 || name.len() > 80 || name.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c)) {
            return Err("not a program name".into());
        }
        let mut list = Self::list();
        if !list.iter().any(|g| ci::eq(g, &name)) {
            list.push(name.clone());
            Settings::set_watch(&list)?;
        }
        Ok(name)
    }

    /// Takes a game off the list and keeps its edited profile: ticked again, it has it back. The last game stays.
    pub fn unlist(exe: &str) -> Result<(), String> {
        let mut list = Self::list();
        if list.len() <= 1 {
            return Ok(());
        }
        list.retain(|g| !ci::eq(g, exe));
        Settings::set_watch(&list)
    }

    /// Takes a game off the list (its own profile goes too). The last game stays.
    pub fn remove(exe: &str) -> Result<(), String> {
        let mut list = Self::list();
        if list.len() <= 1 {
            return Ok(());
        }
        list.retain(|g| !ci::eq(g, exe));
        Settings::set_watch(&list)?;
        Self::reset(exe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::settings::MemorySettingsBackend;
    use crate::base::state_dir::STORE_DIR_HOOK;
    use std::sync::Arc;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dos-games-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d2 = d.clone();
        STORE_DIR_HOOK.set(Some(Arc::new(move || d2.clone())));
        d
    }

    #[test]
    fn profiles_start_from_the_factory_and_an_edit_is_stored_as_own_until_reset() {
        let _g = crate::base::hooks::static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let d = temp("own");
        assert_eq!(Games::list(), vec!["cs2.exe".to_string()]);
        let f = Games::profile("cs2.exe");
        assert!(f.builtin && !Games::is_own("cs2.exe"));
        assert_eq!(f.threads.iter().map(|t| t.pattern.as_str()).collect::<Vec<_>>(), ["*MainThrd*", "*D3D11RenderThread*", "*GlobPool*", "embree3.dll", "phonon.dll", "video64.dll"]);
        assert_eq!((f.class.as_str(), f.io.as_str(), f.mem.as_str(), f.eco.as_str(), f.boost.as_str()), ("normal", "normal", "normal", "off", ""));
        // saving the factory profile unchanged stores nothing
        Games::save(&f).unwrap();
        assert!(!Games::is_own("cs2.exe"));
        // an edit is the user's own profile and survives a reload from the file
        let mut e = f.clone();
        e.threads[2].prio = "highest".into();
        e.threads.push(ThreadRule { match_: "desc".into(), pattern: "*Audio*".into(), prio: "above".into(), title: "Sound".into(), ..Default::default() });
        Games::save(&e).unwrap();
        *lock(&CACHE) = None;
        let p = Games::profile("CS2.exe");
        assert!(Games::is_own("cs2.exe") && !p.builtin);
        assert_eq!((p.threads[2].prio.as_str(), p.threads[6].title.as_str()), ("highest", "Sound"));
        // a profile stored with the class High (offered before 2.0.2, never applied) is read as Normal
        let mut hi = p.clone();
        hi.class = "high".into();
        Games::save(&hi).unwrap();
        assert_eq!("normal", Games::profile("cs2.exe").class);
        // reset: the factory profile again
        Games::reset("cs2.exe").unwrap();
        assert!(!Games::is_own("cs2.exe") && Games::profile("cs2.exe").builtin);
        STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn no_game_under_an_anti_cheat_has_a_factory_profile() {
        for other in ["VALORANT-Win64-Shipping.exe", "FortniteClient-Win64-Shipping.exe", "r5apex.exe", "RustClient.exe", "eldenring.exe"] {
            assert!(Games::factory(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_game_is_added_by_name_gets_an_empty_profile_and_the_last_game_stays() {
        let _g = crate::base::hooks::static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let d = temp("list");
        assert_eq!(Games::add(r"C:\Games\My Game\game").unwrap(), "game.exe");
        assert!(Games::add("  ").is_err() && Games::add("a<b.exe").is_err());
        assert_eq!(Games::list(), vec!["cs2.exe".to_string(), "game.exe".to_string()]);
        let p = Games::profile("game.exe");
        assert!(p.threads.is_empty() && !p.builtin && p.class == "normal");
        Games::remove("cs2.exe").unwrap();
        assert_eq!(Games::list(), vec!["game.exe".to_string()]);
        Games::remove("game.exe").unwrap(); // the last one stays
        assert_eq!(Games::list(), vec!["game.exe".to_string()]);
        STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(d);
    }
}
