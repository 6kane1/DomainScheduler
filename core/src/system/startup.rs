//! The Autostart tool (1.17.6-test9): the programs Windows starts at logon from the Run keys of the registry.
//! An entry can be switched off (the way Task Manager does it: a flag under StartupApproved, the entry itself stays)
//! and deleted. A deleted entry is first written to `startup-removed.json` in the data folder and can be put back
//! exactly as it was. Nothing here runs by itself.
//!
//! Safety (owner's top rule: never break the system): entries of Windows itself, of security software, of
//! anti-cheats and of this program are shown but cannot be switched off or deleted.

use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Entry {
    /// "HKCU|Name", "HKLM|Name", "HKLM32|Name"
    pub id: String,
    pub name: String,
    pub command: String,
    pub exe: String,
    pub place: String,
    pub expand: bool,
    pub enabled: bool,
    /// Not empty: why this entry cannot be changed.
    pub locked: String,
}

/// Tests: the registry write of `put_back` (Ok(false): an entry with this name exists again).
pub static PUT_HOOK: crate::base::hooks::Hook<dyn Fn(&Entry) -> Result<bool, String> + Send + Sync> = crate::base::hooks::Hook::new();

pub struct Startup;

impl Startup {
    pub const PLACES: [&'static str; 3] = ["HKCU", "HKLM", "HKLM32"];
    pub const STORE: &'static str = "startup-removed.json";

    /// The Run key and the StartupApproved key of a place.
    pub fn keys(place: &str) -> (&'static str, &'static str) {
        match place {
            "HKLM32" => (r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32"),
            _ => (r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"),
        }
    }

    /// The StartupApproved flag: no value or an even first byte (02, 06) = on; an odd one (03, 07) = switched off.
    pub fn approved_on(bytes: Option<&[u8]>) -> bool {
        match bytes.and_then(|b| b.first()) {
            Some(b) => b % 2 == 0,
            None => true,
        }
    }

    /// The flag Task Manager writes: 12 bytes, the first is 02 (on) or 03 (off).
    pub fn approved_bytes(on: bool) -> Vec<u8> {
        let mut v = vec![0u8; 12];
        v[0] = if on { 2 } else { 3 };
        v
    }

    /// The program file of a command line: `"C:\A B\x.exe" -arg` and `C:\A\x.exe -arg` both give "x.exe".
    pub fn exe_of(command: &str) -> String {
        let c = command.trim();
        let path = if let Some(rest) = c.strip_prefix('"') {
            rest.split('"').next().unwrap_or("").to_string()
        } else {
            let lower = c.to_ascii_lowercase();
            match lower.find(".exe") {
                Some(i) => c[..i + 4].to_string(),
                None => c.split_whitespace().next().unwrap_or("").to_string(),
            }
        };
        path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }

    /// Why an entry is never changed here; "" when it may be.
    pub fn locked(name: &str, command: &str) -> &'static str {
        let n = name.to_ascii_lowercase();
        let c = command.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| n.contains(w) || c.contains(w));
        if has(&["domainscheduler", "domain os toolbox"]) {
            "own"
        } else if has(&["securityhealth", "windows defender", "msmpeng", "\\windows\\system32\\", "\\windows\\syswow64\\", "%windir%", "%systemroot%"]) {
            "windows"
        } else if has(&["vgtray", "vanguard", "faceit", "easyanticheat", "battleye", "esea", "anticheat", "anti-cheat"]) {
            "anticheat"
        } else {
            ""
        }
    }

    pub fn split_id(id: &str) -> Option<(&str, &str)> {
        let (place, name) = id.split_once('|')?;
        if Self::PLACES.contains(&place) && !name.is_empty() { Some((place, name)) } else { None }
    }

    // ---- the store of deleted entries (pure) --------------------------------------------------------------------

    pub fn store_add(store: &Value, e: &Entry, when: &str) -> Value {
        let mut list: Vec<Value> = store.as_array().cloned().unwrap_or_default();
        list.retain(|x| x["id"].as_str() != Some(&e.id));
        list.push(json!({"id": e.id, "name": e.name, "command": e.command, "place": e.place, "expand": e.expand, "when": when}));
        Value::Array(list)
    }

    pub fn store_take(store: &Value, id: &str) -> (Value, Option<Entry>) {
        let list: Vec<Value> = store.as_array().cloned().unwrap_or_default();
        let found = list.iter().find(|x| x["id"].as_str() == Some(id)).map(|x| {
            let command = x["command"].as_str().unwrap_or("").to_string();
            Entry {
                id: id.to_string(),
                name: x["name"].as_str().unwrap_or("").to_string(),
                exe: Self::exe_of(&command),
                command,
                place: x["place"].as_str().unwrap_or("").to_string(),
                expand: x["expand"].as_bool().unwrap_or(false),
                enabled: true,
                locked: String::new(),
            }
        });
        (Value::Array(list.into_iter().filter(|x| x["id"].as_str() != Some(id)).collect()), found)
    }

    fn store_path() -> Result<std::path::PathBuf, String> {
        Ok(crate::base::state_dir::store_dir()?.join(Self::STORE))
    }

    /// The deleted entries for the window (an unreadable file shows none; nothing is ever written on that).
    pub fn removed() -> Value {
        Self::try_removed().unwrap_or_else(|_| json!([]))
    }

    /// The deleted entries. Err: the file is there and cannot be read: it is never overwritten.
    fn try_removed() -> Result<Value, String> {
        let p = Self::store_path()?;
        if !p.is_file() {
            return Ok(json!([]));
        }
        let bad = |e: String| super::util::unreadable(Self::STORE, &e);
        let v: Value = serde_json::from_str(&super::util::read_all_text(&p).map_err(|e| bad(e.to_string()))?).map_err(|e| bad(e.to_string()))?;
        if v.is_array() { Ok(v) } else { Err(bad("not a list".into())) }
    }

    fn save_removed(v: &Value) -> Result<(), String> {
        super::util::save_user_json(&Self::store_path()?, &v.to_string())
    }

    // ---- the registry ----------------------------------------------------------------------------------------------

    #[cfg(windows)]
    fn hive(place: &str) -> crate::native::reg::Hive {
        if place == "HKCU" { crate::native::reg::Hive::CurrentUser } else { crate::native::reg::Hive::LocalMachine }
    }

    #[cfg(windows)]
    pub fn list() -> Vec<Entry> {
        use crate::native::reg::{Key, RegValue};
        let mut v = Vec::new();
        for place in Self::PLACES {
            let (run, approved) = Self::keys(place);
            let Some(k) = Key::open(Self::hive(place), run, false) else { continue };
            let ap = Key::open(Self::hive(place), approved, false);
            for name in k.value_names() {
                if name.is_empty() {
                    continue;
                }
                let (command, expand) = match k.get(&name) {
                    Some(RegValue::Sz(s)) => (s, false),
                    Some(RegValue::ExpandSz(s)) => (s, true),
                    _ => continue,
                };
                let flag = ap.as_ref().and_then(|a| a.get_binary(&name));
                v.push(Entry {
                    id: format!("{}|{}", place, name),
                    exe: Self::exe_of(&command),
                    locked: Self::locked(&name, &command).to_string(),
                    enabled: Self::approved_on(flag.as_deref()),
                    place: place.to_string(),
                    name,
                    command,
                    expand,
                });
            }
        }
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        v
    }

    #[cfg(not(windows))]
    pub fn list() -> Vec<Entry> {
        Vec::new()
    }

    fn find(id: &str) -> Result<Entry, String> {
        let e = Self::list().into_iter().find(|e| e.id == id).ok_or_else(|| "The entry is not there any more".to_string())?;
        if !e.locked.is_empty() {
            return Err("This entry is never changed".to_string());
        }
        Ok(e)
    }

    /// Switches an entry on or off the way Task Manager does; the entry itself stays.
    pub fn set_enabled(id: &str, on: bool) -> Result<(), String> {
        let e = Self::find(id)?;
        #[cfg(windows)]
        {
            use crate::native::reg::{Key, RegValue};
            let (_, approved) = Self::keys(&e.place);
            let k = Key::create(Self::hive(&e.place), approved)?;
            k.set(&e.name, &RegValue::Binary(Self::approved_bytes(on)))?;
            if Self::approved_on(k.get_binary(&e.name).as_deref()) != on {
                return Err("The value was not accepted".to_string());
            }
        }
        let _ = (e, on);
        Ok(())
    }

    /// Deletes an entry; it is written to the store first, so `restore` brings it back as it was.
    pub fn remove(id: &str, when: &str) -> Result<(), String> {
        let e = Self::find(id)?;
        Self::save_removed(&Self::store_add(&Self::try_removed()?, &e, when))?;
        #[cfg(windows)]
        {
            use crate::native::reg::Key;
            let (run, _) = Self::keys(&e.place);
            let k = Key::open(Self::hive(&e.place), run, true).ok_or_else(|| "The registry key cannot be opened for writing".to_string())?;
            k.delete_value(&e.name, true)?;
        }
        Ok(())
    }

    /// Puts a deleted entry back exactly as it was; an entry with that name that exists now is not overwritten.
    pub fn restore(id: &str) -> Result<(), String> {
        let (rest, found) = Self::store_take(&Self::try_removed()?, id);
        let e = found.ok_or_else(|| "The entry is not in the list of deleted ones".to_string())?;
        if !Self::put_back(&e)? {
            return Err("An entry with this name exists again: it is left as it is".to_string());
        }
        Self::save_removed(&rest)
    }

    /// Ok(false): an entry with this name exists again.
    fn put_back(e: &Entry) -> Result<bool, String> {
        if Self::split_id(&e.id).is_none() {
            return Err("The stored entry is damaged".to_string());
        }
        if let Some(h) = PUT_HOOK.get() {
            return h(e);
        }
        #[cfg(windows)]
        {
            use crate::native::reg::{Key, RegValue};
            let (run, _) = Self::keys(&e.place);
            let k = Key::create(Self::hive(&e.place), run)?;
            if k.get(&e.name).is_some() {
                return Ok(false);
            }
            k.set(&e.name, &if e.expand { RegValue::ExpandSz(e.command.clone()) } else { RegValue::Sz(e.command.clone()) })?;
        }
        Ok(true)
    }

    /// The factory reset: every deleted entry is put back before the file that keeps them goes (one whose name exists
    /// again is done). The number, and what could not be put back (it stays in the file).
    pub fn restore_all() -> (usize, Vec<String>) {
        let mut list = match Self::try_removed() {
            Ok(v) => v,
            Err(e) => return (0, vec![e]),
        };
        let ids: Vec<String> = list.as_array().into_iter().flatten().map(|x| x["id"].as_str().unwrap_or("").to_string()).collect();
        let (mut done, mut errors) = (0, Vec::new());
        for id in ids {
            let (rest, found) = Self::store_take(&list, &id);
            match found.ok_or_else(|| "The stored entry is damaged".to_string()).and_then(|e| Self::put_back(&e)) {
                Ok(new) => {
                    list = rest;
                    done += new as usize;
                }
                Err(e) => errors.push(format!("{}: {}", id, e)),
            }
        }
        if let Err(e) = Self::save_removed(&list) {
            errors.push(e);
        }
        (done, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_and_writes_the_flag_task_manager_uses() {
        assert!(Startup::approved_on(None));
        assert!(Startup::approved_on(Some(&[2, 0, 0])));
        assert!(Startup::approved_on(Some(&[6])));
        assert!(!Startup::approved_on(Some(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!Startup::approved_on(Some(&[7])));
        assert_eq!(12, Startup::approved_bytes(false).len());
        assert!(Startup::approved_on(Some(&Startup::approved_bytes(true))) && !Startup::approved_on(Some(&Startup::approved_bytes(false))));
    }

    /// 2.1.1-test7: the list of deleted entries is the only copy: an unreadable one is not taken for an empty one.
    #[test]
    fn an_unreadable_list_of_deleted_entries_is_kept() {
        let _g = crate::base::hooks::static_hooks();
        let dir = std::env::temp_dir().join(format!("ds-startup-{}", super::super::util::guid_n()));
        std::fs::create_dir_all(&dir).unwrap();
        let d2 = dir.clone();
        crate::base::state_dir::STORE_DIR_HOOK.set(Some(std::sync::Arc::new(move || d2.clone())));
        std::fs::write(dir.join(Startup::STORE), "[{\"id\": ").unwrap();
        assert!(Startup::restore("HKCU|Steam").unwrap_err().contains(Startup::STORE));
        assert_eq!((0, 1), { let (n, e) = Startup::restore_all(); (n, e.len()) });
        assert_eq!("[{\"id\": ", std::fs::read_to_string(dir.join(Startup::STORE)).unwrap());
        crate::base::state_dir::STORE_DIR_HOOK.set(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_program_file_is_read_from_a_command_line() {
        assert_eq!("Discord.exe", Startup::exe_of(r#""C:\Users\A B\AppData\Local\Discord\Update.exe\..\Discord.exe" --start-minimized"#));
        assert_eq!("steam.exe", Startup::exe_of(r"C:\Program Files (x86)\Steam\steam.exe -silent"));
        assert_eq!("tool", Startup::exe_of("tool /x"));
        assert_eq!("", Startup::exe_of(""));
    }

    /// The top rule: entries of Windows, security, anti-cheats and of this program are never switched off or deleted.
    #[test]
    fn windows_security_anti_cheat_and_own_entries_are_locked() {
        assert_eq!("windows", Startup::locked("SecurityHealth", r"%windir%\system32\SecurityHealthSystray.exe"));
        assert_eq!("windows", Startup::locked("RtkAudUService", r#""C:\Windows\System32\RtkAudUService64.exe" -background"#));
        assert_eq!("anticheat", Startup::locked("Riot Vanguard", r#""C:\Program Files\Riot Vanguard\vgtray.exe""#));
        assert_eq!("anticheat", Startup::locked("FACEIT", r"C:\Program Files\FACEIT AC\faceitclient.exe"));
        assert_eq!("own", Startup::locked("Domain OS Toolbox", r"C:\Program Files\Domain OS Toolbox\DomainScheduler.exe --autostart"));
        assert_eq!("", Startup::locked("Steam", r#""C:\Program Files (x86)\Steam\steam.exe" -silent"#));
        assert_eq!("", Startup::locked("Discord", r"C:\Users\x\AppData\Local\Discord\Update.exe --processStart Discord.exe"));
    }

    /// A deleted entry is kept whole and comes back as it was; deleting the same name twice keeps one record.
    #[test]
    fn a_deleted_entry_is_kept_and_taken_back_whole() {
        let e = Entry { id: "HKCU|Steam".into(), name: "Steam".into(), command: r#""C:\S\steam.exe" -silent"#.into(), exe: "steam.exe".into(), place: "HKCU".into(), expand: true, enabled: true, locked: String::new() };
        let s = Startup::store_add(&json!([]), &e, "2026-12-02");
        let s = Startup::store_add(&s, &e, "2026-12-03");
        assert_eq!(1, s.as_array().unwrap().len());
        let (rest, back) = Startup::store_take(&s, "HKCU|Steam");
        assert_eq!(Some(e), back);
        assert!(rest.as_array().unwrap().is_empty());
        assert_eq!(None, Startup::store_take(&s, "HKLM|Steam").1);
        assert!(Startup::split_id("HKCU|Steam").is_some() && Startup::split_id("X|Steam").is_none() && Startup::split_id("HKCU|").is_none());
    }
}
