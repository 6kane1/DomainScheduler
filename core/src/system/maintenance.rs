//! Factory reset / uninstall (port of `Maintenance.cs`): the logon task, the settings (HKCU and HKLM) and the data
//! folders go away.

use super::autostart::Autostart;
use super::deps;
use super::devices::{irq_auto_has_backup, Devices};
use super::startup::Startup;
use super::store::Store;
use super::tweaks::Tweaks;
use crate::base::ci;
use crate::base::l::L;
use crate::gpu::nv_drs;
use crate::gpu::undervolt::Undervolt;
use crate::lf;
use crate::topo::reservation::Reservation;

/// `Maintenance` (static class).
pub struct Maintenance;

/// What the factory reset did.
pub struct Reset {
    pub lines: Vec<String>,
    /// The files that stay in the data folder because what they hold could not be put back.
    pub kept: Vec<String>,
}

impl Maintenance {
    /// Why the factory reset of the window must not start now (None: it may). The undo restarts devices: the graphics
    /// card or the mouse's controller would go away under a running game. --factory-reset and --uninstall run without a
    /// window and are never refused (Undo Domain OS must go through).
    pub fn refused() -> Option<String> {
        deps::game_running().then(|| L::t("Not while a game runs: the factory reset restarts devices. Close the game first.").to_string())
    }

    /// `run`, the lines only.
    pub fn factory_reset(restore_crashed: Option<&dyn Fn() -> Option<i32>>) -> Vec<String> {
        Self::run(restore_crashed).lines
    }

    /// Restores a crashed session first (nothing may stay changed), then puts back everything whose saved values live in
    /// the data folder, then removes everything the program created. What could not be put back is named, and its file
    /// stays.
    /// restore_crashed: C# `engine` + `SessionFile.Read()`: it reads the session and, when it did not end cleanly,
    /// restores it through the engine and returns the number of values (None: no crashed session or no engine).
    pub fn run(restore_crashed: Option<&dyn Fn() -> Option<i32>>) -> Reset {
        let mut log = Vec::new();
        let mut kept: Vec<String> = Vec::new();
        if let Some(why) = Self::refused() {
            return Reset { lines: vec![why], kept };
        }
        if let Some(n) = restore_crashed.and_then(|f| f()) {
            log.push(lf!("Restored after a crash: {0} values", n));
        }
        let file = |name: &str| Store::dir().map(|d| d.join(name).is_file()).unwrap_or(false);
        // the priority class Windows gives Valorant / Fortnite at start (2.1.2-test6): only what Toolbox wrote
        log.extend(super::ifeo::reset());
        for (h, name) in [(&deps::GAME_POWER_RESTORE, deps::names::GAME_POWER), (&deps::DEFENDER_REMOVE_ALL, deps::names::DEFENDER_EXCLUSIONS)] {
            if let Some(f) = h.get() {
                match f() {
                    Ok(p) if !p.is_empty() => log.push(p),
                    Ok(_) => {}
                    Err(e) => log.push(e),
                }
                if file(name) {
                    kept.push(name.to_string()); // both delete their file when everything went back
                }
            }
        }
        // 2.1.1-test2: the undervolt mode's clock lock and core offset.
        log.extend(Undervolt::put_back().into_iter().map(|l| l.0));
        if file(Undervolt::FILE_NAME) && Undervolt::left_on_card() {
            kept.push(Undervolt::FILE_NAME.to_string());
        }
        // 2.1.1-test7: the NVIDIA driver settings and the cores reserved from Windows.
        match nv_drs::restore() {
            Ok(0) => {}
            Ok(n) => log.push(lf!("NVIDIA driver: {0} settings put back", n)),
            Err(e) => {
                log.push(lf!("NVIDIA driver settings were not all put back: {0}", L::t(&e)));
                kept.push(nv_drs::BACKUP_NAME.to_string());
            }
        }
        if Reservation::backup_path().map(|p| p.is_file()).unwrap_or(false) {
            match Reservation::revert() {
                None => log.push(L::t("Core reserve: the previous value is back; restart Windows").to_string()),
                Some(e) => {
                    log.push(lf!("Core reserve was not put back: {0}", e));
                    kept.push(Reservation::BACKUP_NAME.to_string());
                }
            }
        }
        // The system changes the user switched on here, and protection switches of older versions.
        log.extend(Tweaks::revert_retired());
        let (lines, ok) = Tweaks::revert_all();
        log.extend(lines);
        if !ok || Tweaks::retired().iter().any(Tweaks::has_backup) {
            kept.push(Tweaks::BACKUP_NAME.to_string());
        }
        // Autostart entries the user deleted here are kept only in the data folder.
        let (n, errors) = Startup::restore_all();
        if n > 0 {
            log.push(lf!("Autostart: {0} deleted entries are back", n));
        }
        if !errors.is_empty() {
            log.push(lf!("Autostart: not every deleted entry could be put back: {0}", errors.join("; ")));
            kept.push(Startup::STORE.to_string());
        }
        if irq_auto_has_backup() || Devices::has_backup() {
            match Devices::revert_all() {
                None => log.push(L::t("Device interrupt changes reverted; restart Windows").to_string()),
                Some(d) => {
                    log.push(lf!("Devices: {0}", d));
                    kept.extend([Devices::BACKUP_NAME, deps::names::IRQ_AUTO_BACKUP, super::BootGuard::FILE_NAME].iter().filter(|n| file(n)).map(|n| n.to_string()));
                }
            }
        }
        // entries of a backup that are not this program's: set aside by the undo
        for n in [Devices::BACKUP_NAME, deps::names::IRQ_AUTO_BACKUP] {
            let bad = format!("{}.bad", n);
            if file(&bad) {
                kept.push(bad);
            }
        }
        Autostart::task_delete();
        log.push(lf!("Autostart task {0} removed", Autostart::TASK_NAME));
        match Self::remove_settings() {
            Ok(()) => log.push(L::t("Settings removed").to_string()),
            Err(e) => log.push(lf!("Settings: {0}", e)),
        }
        match Self::remove_data(&kept) {
            Ok(()) if kept.is_empty() => log.push(L::t("Data folder removed").to_string()),
            Ok(()) => log.push(lf!("Data folder emptied except {0}: these files hold the values that could not be put back", kept.join(", "))),
            Err(e) => log.push(lf!("Data folder: {0}", e)),
        }
        Reset { lines: log, kept }
    }

    fn remove_settings() -> Result<(), String> {
        #[cfg(windows)]
        {
            use crate::native::reg::{Hive, Key};
            use crate::native::settings_backend::{MACHINE_ROOT, ROOT};
            if let Some(k) = Key::open(Hive::CurrentUser, "", true) {
                k.delete_subkey_tree(ROOT)?;
            }
            if let Some(k) = Key::open(Hive::LocalMachine, "", true) {
                k.delete_subkey_tree(MACHINE_ROOT)?;
            }
        }
        Ok(())
    }

    /// Everything in the state folder except "native" (the program's own unpacked libraries, in use while it runs) and
    /// the kept files. One file that cannot be deleted does not stop the rest.
    fn remove_data(kept: &[String]) -> Result<(), String> {
        let mut err = None;
        for e in std::fs::read_dir(Store::dir()?).map_err(|e| e.to_string())?.flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
            let r = if p.is_dir() {
                if ci::eq(&name, "native") { Ok(()) } else { std::fs::remove_dir_all(&p) }
            } else if kept.iter().any(|k| ci::eq(k, &name)) {
                Ok(())
            } else {
                std::fs::remove_file(&p)
            };
            if let Err(e) = r {
                err.get_or_insert(format!("{}: {}", name, e));
            }
        }
        // The user's folder of versions before 1.15.0 Test 1.3 (already taken over and renamed *.migrated).
        let legacy = Store::legacy_dir();
        if legacy.is_dir() {
            std::fs::remove_dir_all(&legacy).map_err(|e| e.to_string())?;
        }
        err.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::settings::{MemorySettingsBackend, Settings};
    use crate::base::state_dir::STORE_DIR_HOOK;
    use std::sync::Arc;

    /// LatencyDefaultsTests: the factory reset puts the game power values back (GamePower.Restore()) before the data
    /// folder goes; here: restore, the hooks' lines, the task, the folder (the "native" folder stays).
    #[test]
    fn factory_reset_restores_first_and_keeps_native() {
        let _g = static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        let state = std::env::temp_dir().join(format!("ds-reset-{}", super::super::util::guid_n()));
        std::fs::create_dir_all(state.join("native")).unwrap();
        std::fs::create_dir_all(state.join("profiles")).unwrap();
        std::fs::write(state.join("presets.json"), "{}").unwrap();
        let s2 = state.clone();
        STORE_DIR_HOOK.set(Some(Arc::new(move || s2.clone())));
        deps::GAME_POWER_RESTORE.set(Some(Arc::new(|| Ok("power back".to_string()))));
        let mem = Arc::new(crate::system::autostart::MemTasks::default());
        Autostart::set_primary(Some(mem.clone()));
        Autostart::set_fallback(Some(mem.clone()));
        assert!(!Store::legacy_dir().exists(), "a real legacy folder exists here; the test would remove it");
        let restore = || Some(3);
        let log = Maintenance::factory_reset(Some(&restore));
        deps::GAME_POWER_RESTORE.set(None);
        Autostart::set_primary(None);
        Autostart::set_fallback(None);
        STORE_DIR_HOOK.set(None);
        assert_eq!(log[0], "Restored after a crash: 3 values");
        assert_eq!(log[1], "power back");
        assert!(log.contains(&"Autostart task DomainScheduler removed".to_string()));
        assert_eq!(log.last().unwrap(), "Data folder removed");
        assert!(state.join("native").is_dir());
        assert!(!state.join("profiles").exists() && !state.join("presets.json").exists());
        let _ = std::fs::remove_dir_all(&state);
    }

    /// A PC where everything the program can change was changed: Core reserve, an NVIDIA setting, a system change, a
    /// deleted autostart entry.
    struct Changed {
        state: std::path::PathBuf,
        reserved: Arc<crate::topo::reservation::FakeReserved>,
        drs: Arc<std::sync::Mutex<nv_drs::FakeDrs>>,
        reg: Arc<crate::system::tweaks::MemoryRegStore>,
        started: Arc<std::sync::Mutex<Vec<String>>>,
        _b: crate::base::settings::BackendGuard,
        _g: std::sync::MutexGuard<'static, ()>,
    }

    const ULL: u32 = 0x1083_5000;

    impl Changed {
        fn new() -> Changed {
            use crate::system::tweaks::IRegStore;
            use crate::topo::reservation::IReservedRegistry;
            let g = static_hooks();
            let b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
            let state = std::env::temp_dir().join(format!("ds-reset-{}", super::super::util::guid_n()));
            std::fs::create_dir_all(&state).unwrap();
            let s2 = state.clone();
            STORE_DIR_HOOK.set(Some(Arc::new(move || s2.clone())));
            let mem = Arc::new(crate::system::autostart::MemTasks::default());
            Autostart::set_primary(Some(mem.clone()));
            Autostart::set_fallback(Some(mem));
            let reserved = Arc::new(crate::topo::reservation::FakeReserved::default());
            reserved.write(&[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]).unwrap();
            Reservation::set_reg(Some(reserved.clone()));
            std::fs::write(state.join(Reservation::BACKUP_NAME), "absent|2026-12-01T10:00:00.0000000Z|2026-12-01T10:00:00.0000000Z").unwrap();
            let drs = Arc::new(std::sync::Mutex::new(nv_drs::FakeDrs::new()));
            nv_drs::set_backend(Some(Box::new(nv_drs::SharedFake(drs.clone()))));
            nv_drs::set_backup_dir(None);
            nv_drs::apply(&nv_drs::Target::Base, &[(ULL, nv_drs::Op::Set(1))], "t").unwrap();
            let reg = Arc::new(crate::system::tweaks::MemoryRegStore::new());
            Tweaks::set_reg(Some(reg.clone()));
            reg.set("HKCU", r"System\GameConfigStore", "GameDVR_Enabled", "dword", Some("1")).unwrap();
            let dvr = Tweaks::catalog().iter().find(|t| t.id == "game-dvr").unwrap();
            assert_eq!(None, Tweaks::apply(dvr));
            std::fs::write(state.join(Startup::STORE), r#"[{"id":"HKCU|Steam","name":"Steam","command":"C:\\S\\steam.exe","place":"HKCU","expand":false,"when":"x"}]"#).unwrap();
            std::fs::write(state.join("presets.json"), "{}").unwrap();
            let started: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
            let s3 = started.clone();
            crate::system::startup::PUT_HOOK.set(Some(Arc::new(move |e| {
                crate::base::hooks::lock(&s3).push(format!("{} = {}", e.id, e.command));
                Ok(true)
            })));
            Changed { state, reserved, drs, reg, started, _b: b, _g: g }
        }
        fn files(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(&self.state).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
            v.sort();
            v
        }
    }

    impl Drop for Changed {
        fn drop(&mut self) {
            Reservation::set_reg(None);
            nv_drs::set_backend(None);
            Tweaks::set_reg(None);
            Autostart::set_primary(None);
            Autostart::set_fallback(None);
            STORE_DIR_HOOK.set(None);
            deps::GAME_RUNNING.set(None);
            crate::system::startup::PUT_HOOK.set(None);
            let _ = std::fs::remove_dir_all(&self.state);
        }
    }

    /// 2.1.1-test7: the reset puts back Core reserve, the NVIDIA settings, the system changes and the deleted autostart
    /// entries before their saved values go with the folder.
    #[test]
    fn everything_with_a_backup_goes_back_before_the_folder() {
        use crate::system::tweaks::IRegStore;
        let c = Changed::new();
        let r = Maintenance::run(None);
        assert_eq!(None, *crate::base::hooks::lock(&c.reserved.value), "{:?}", r.lines);
        assert!(!crate::base::hooks::lock(&c.drs).profiles[&nv_drs::Target::Base].contains_key(&ULL));
        assert_eq!(Some("1".to_string()), c.reg.get("HKCU", r"System\GameConfigStore", "GameDVR_Enabled").unwrap());
        assert_eq!(vec![r"HKCU|Steam = C:\S\steam.exe".to_string()], *crate::base::hooks::lock(&c.started));
        assert!(r.lines.iter().any(|l| l.contains("1 deleted entries")), "{:?}", r.lines);
        assert!(r.kept.is_empty() && c.files().is_empty(), "{:?} {:?}", r.kept, c.files());
        assert_eq!("Data folder removed", r.lines.last().unwrap());
    }

    /// 2.1.1-test7: what could not be put back keeps its backup file, and the last line says so.
    #[test]
    fn a_failed_restore_keeps_its_backup_file() {
        let c = Changed::new();
        crate::base::hooks::lock(&c.drs).fail_write = true;
        std::fs::write(c.state.join(Startup::STORE), "[ broken").unwrap();
        std::fs::write(c.state.join(Devices::BACKUP_NAME), "{ broken").unwrap();
        let r = Maintenance::run(None);
        assert_eq!(vec![super::super::BootGuard::FILE_NAME, Devices::BACKUP_NAME, nv_drs::BACKUP_NAME, Startup::STORE], c.files());
        assert!(r.lines.last().unwrap().contains(nv_drs::BACKUP_NAME), "{:?}", r.lines);
        assert_eq!("{ broken", std::fs::read_to_string(c.state.join(Devices::BACKUP_NAME)).unwrap());
        // the next reset, when the driver answers again
        crate::base::hooks::lock(&c.drs).fail_write = false;
        Maintenance::run(None);
        assert!(!c.files().contains(&nv_drs::BACKUP_NAME.to_string()));
    }

    /// A value that was already set before Toolbox (the playbook sets some of the same) stays as it is.
    #[test]
    fn a_change_the_playbook_had_made_is_left_alone() {
        use crate::system::tweaks::IRegStore;
        let c = Changed::new();
        let wu = Tweaks::catalog().iter().find(|t| t.id == "wu-feature").unwrap();
        for x in &wu.changes {
            c.reg.set(&x.hive, &x.path, &x.name, &x.kind, Some(&x.on)).unwrap();
        }
        assert_eq!(None, Tweaks::apply(wu));
        Maintenance::run(None);
        for x in &wu.changes {
            assert_eq!(Some(x.on.clone()), c.reg.get(&x.hive, &x.path, &x.name).unwrap(), "{}", x.name);
        }
    }

    /// 2.1.1-test7: never while a game runs: nothing is touched.
    #[test]
    fn the_reset_is_refused_while_a_game_runs() {
        let c = Changed::new();
        deps::GAME_RUNNING.set(Some(Arc::new(|| true)));
        let before = c.files();
        let r = Maintenance::run(None);
        assert_eq!(1, r.lines.len());
        assert!(r.lines[0].contains("game") && c.files() == before);
        assert!(crate::base::hooks::lock(&c.reserved.value).is_some());
    }
}
