//! The Cleanup tools (1.17.6-test9): six kinds of files a user may remove to free disk space. Nothing here runs by
//! itself: `scan` only counts, `clean` deletes when the user presses the button of that tool.
//!
//! Safety rules (owner's top rule: never break the system):
//! - only files inside the folders listed in `roots` are deleted, and only those older than the age of that folder
//!   (a running program or a running update keeps its fresh files);
//! - a file that is in use fails to delete and is counted as skipped; nothing is forced or scheduled for a reboot;
//! - links and junctions are never followed and never deleted through;
//! - %TEMP% is cleaned only when it is a folder for temporary files (`temp_root_ok`): somebody's TEMP=D:\ must not mean
//!   "everything old on D:";
//! - the age of a file is the later of its creation and its change: an installer keeps the dates of its package, so a
//!   program that just unpacked itself has "old" files;
//! - "updates" waits while Windows needs a restart to finish an update;
//! - the listed folders themselves stay; only emptied sub-folders are removed;
//! - the recycle bin is emptied by Windows' own call.

use crate::base::app_log::{AppLog, Sev};
use crate::base::hooks::Hook;
use crate::base::l::L;
use crate::lf;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: u64 = 24 * 3600;
/// A walk stops after this many entries (a broken or enormous tree never hangs the program).
const MAX_ENTRIES: usize = 400_000;
const MAX_DEPTH: usize = 16;

/// Tests: an update waits for a restart.
pub static UPDATE_PENDING_HOOK: Hook<dyn Fn() -> bool + Send + Sync> = Hook::new();

pub struct Cleanup;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleaned {
    pub freed: u64,
    pub removed: u32,
    pub skipped: u32,
}

impl Cleanup {
    pub const IDS: [&'static str; 6] = ["updates", "temp", "reports", "apps", "shaders", "bin"];

    fn env(name: &str) -> Option<PathBuf> {
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
    }

    fn windir() -> Option<PathBuf> {
        Self::env("SystemRoot").or_else(|| Self::env("windir"))
    }

    /// The folders of a kind with the minimum age (seconds) a file must have to be removed.
    pub fn roots(id: &str) -> Vec<(PathBuf, u64)> {
        let mut v: Vec<(PathBuf, u64)> = Vec::new();
        let local = Self::env("LOCALAPPDATA");
        let roaming = Self::env("APPDATA");
        match id {
            "updates" => {
                if let Some(w) = Self::windir() {
                    v.push((w.join("SoftwareDistribution").join("Download"), 7 * DAY));
                }
            }
            "temp" => {
                if let Some(t) = Self::env("TEMP").filter(|t| Self::temp_root_ok(&t.to_string_lossy(), &Self::protected())) {
                    v.push((t, DAY));
                }
                if let Some(w) = Self::windir() {
                    v.push((w.join("Temp"), DAY));
                }
            }
            "reports" => {
                if let Some(p) = Self::env("ProgramData") {
                    let wer = p.join("Microsoft").join("Windows").join("WER");
                    v.push((wer.join("ReportArchive"), 7 * DAY));
                    v.push((wer.join("ReportQueue"), 7 * DAY));
                }
                if let Some(l) = &local {
                    let wer = l.join("Microsoft").join("Windows").join("WER");
                    v.push((wer.join("ReportArchive"), 7 * DAY));
                    v.push((wer.join("ReportQueue"), 7 * DAY));
                    v.push((l.join("CrashDumps"), 7 * DAY));
                }
            }
            "apps" => {
                if let Some(r) = &roaming {
                    for d in ["Cache", "Code Cache", "GPUCache"] {
                        v.push((r.join("discord").join(d), 0));
                    }
                }
                if let Some(l) = &local {
                    v.push((l.join("Steam").join("htmlcache"), 0));
                    for browser in [l.join("Google").join("Chrome"), l.join("Microsoft").join("Edge")] {
                        let profile = browser.join("User Data").join("Default");
                        v.push((profile.join("Cache"), 0));
                        v.push((profile.join("Code Cache"), 0));
                    }
                }
            }
            "shaders" => {
                if let Some(l) = &local {
                    // current drivers keep the cache per driver version under LocalLow
                    if let Some(low) = l.parent().map(|a| a.join("LocalLow").join("NVIDIA").join("PerDriverVersion")) {
                        v.push((low.join("DXCache"), 0));
                        v.push((low.join("GLCache"), 0));
                    }
                    v.push((l.join("NVIDIA").join("DXCache"), 0));
                    v.push((l.join("NVIDIA").join("GLCache"), 0));
                    v.push((l.join("AMD").join("DxCache"), 0));
                    v.push((l.join("AMD").join("DxcCache"), 0));
                    v.push((l.join("D3DSCache"), 0));
                }
            }
            _ => {}
        }
        v
    }

    /// Folders that %TEMP% must not be, nor lie above.
    fn protected() -> Vec<String> {
        ["SystemRoot", "windir", "USERPROFILE", "PUBLIC", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "APPDATA", "LOCALAPPDATA"].iter().filter_map(|n| Self::env(n)).map(|p| p.to_string_lossy().to_string()).collect()
    }

    /// Whether %TEMP% may be cleaned (pure, Windows paths as text): a full local path, not a drive root, not one of the
    /// protected folders and not above one, and named like a folder for temporary files ("Temp", "TMP", "my temp"; also
    /// the numbered session folder inside one).
    pub fn temp_root_ok(path: &str, protected: &[String]) -> bool {
        let norm = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let p = norm(path);
        let b = p.as_bytes();
        if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
            return false; // a drive root, a network or device path, a relative one
        }
        let parts: Vec<&str> = p[3..].split('\\').collect();
        if parts.iter().any(|x| x.is_empty() || *x == "." || *x == "..") {
            return false;
        }
        if protected.iter().map(|x| norm(x)).any(|x| x == p || x.starts_with(&format!("{}\\", p))) {
            return false;
        }
        let temp = |x: &str| x.split(|c: char| !c.is_alphabetic()).any(|w| w == "temp" || w == "tmp");
        let last = parts[parts.len() - 1];
        temp(last) || last.bytes().all(|c| c.is_ascii_digit()) && parts.len() > 1 && temp(parts[parts.len() - 2])
    }

    /// The later of creation and change (pure); None: neither is known, the file stays.
    fn newest(modified: Option<SystemTime>, created: Option<SystemTime>) -> Option<SystemTime> {
        modified.max(created)
    }

    fn old_enough(md: &std::fs::Metadata, min_age: u64, now: SystemTime) -> bool {
        // Windows only: elsewhere (tests) a file cannot be given an older creation time.
        let created = if cfg!(windows) { md.created().ok() } else { None };
        min_age == 0 || Self::newest(md.modified().ok(), created).and_then(|t| now.duration_since(t).ok()).is_some_and(|d| d >= Duration::from_secs(min_age))
    }

    /// Windows waits for a restart to finish an update: its downloaded files are still needed.
    fn update_pending() -> bool {
        if let Some(h) = UPDATE_PENDING_HOOK.get() {
            return h();
        }
        #[cfg(windows)]
        {
            use crate::native::reg::{Hive, Key};
            [r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending"]
                .iter()
                .any(|p| Key::open(Hive::LocalMachine, p, false).is_some())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Why a kind is not cleaned now (None: it is); for the journal.
    fn held(id: &str) -> Option<String> {
        if id == "updates" && Self::update_pending() {
            return Some(L::t("Clean-up: the update files stay, Windows needs a restart to finish an update first").to_string());
        }
        let t = Self::env("TEMP").map(|t| t.to_string_lossy().to_string()).filter(|_| id == "temp")?;
        (!Self::temp_root_ok(&t, &Self::protected())).then(|| lf!("Clean-up: TEMP points to {0}, that is not a folder for temporary files: it is not cleaned", t))
    }

    /// The first folder of a kind, for display.
    pub fn shown(id: &str) -> String {
        if id == "bin" {
            return "$Recycle.Bin".to_string();
        }
        Self::roots(id).first().map(|r| r.0.display().to_string()).unwrap_or_default()
    }

    fn is_link(md: &std::fs::Metadata) -> bool {
        if md.file_type().is_symlink() {
            return true;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if md.file_attributes() & 0x400 != 0 {
                return true; // FILE_ATTRIBUTE_REPARSE_POINT: a junction or another link
            }
        }
        false
    }

    /// Walks one folder. delete = false only counts. The folder itself is never removed.
    fn walk(root: &Path, min_age: u64, delete: bool, now: SystemTime, out: &mut Cleaned) {
        let Ok(md) = std::fs::symlink_metadata(root) else { return };
        if !md.is_dir() || Self::is_link(&md) {
            return;
        }
        let mut seen = 0usize;
        // (folder, depth); the sub-folders are emptied before their parent is tried
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
        // (folder, was it old enough before anything in it was deleted)
        let mut dirs: Vec<(PathBuf, bool)> = Vec::new();
        let mut emptied: std::collections::HashSet<PathBuf> = Default::default();
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                seen += 1;
                if seen > MAX_ENTRIES {
                    return;
                }
                let path = e.path();
                let Ok(md) = std::fs::symlink_metadata(&path) else { continue };
                if Self::is_link(&md) {
                    continue;
                }
                if md.is_dir() {
                    if depth + 1 < MAX_DEPTH {
                        stack.push((path.clone(), depth + 1));
                        dirs.push((path, Self::old_enough(&md, min_age, now)));
                    }
                    continue;
                }
                if !Self::old_enough(&md, min_age, now) {
                    continue;
                }
                // counting only, or the file really went: both add to what is (or would be) freed
                if !delete || std::fs::remove_file(&path).is_ok() {
                    out.freed += md.len();
                    out.removed += 1;
                    emptied.extend(path.ancestors().skip(1).take_while(|a| *a != root).map(Path::to_path_buf));
                } else {
                    out.skipped += 1;
                }
            }
        }
        if delete {
            // deepest first; a folder that still holds something simply stays, and a fresh empty one too (a program may
            // have just made it)
            dirs.sort_by_key(|d| std::cmp::Reverse(d.0.components().count()));
            for (d, _) in dirs.iter().filter(|(d, old)| *old || emptied.contains(d)) {
                let _ = std::fs::remove_dir(d);
            }
        }
    }

    /// What `clean` would free now, in bytes.
    pub fn scan(id: &str) -> u64 {
        if id == "bin" {
            return bin::size();
        }
        if id == "updates" && Self::update_pending() {
            return 0;
        }
        let now = SystemTime::now();
        let mut c = Cleaned::default();
        for (root, age) in Self::roots(id) {
            Self::walk(&root, age, false, now, &mut c);
        }
        c.freed
    }

    pub fn clean(id: &str) -> Cleaned {
        if id == "bin" {
            let before = bin::size();
            let ok = bin::empty();
            return Cleaned { freed: if ok { before.saturating_sub(bin::size()) } else { 0 }, removed: 0, skipped: if ok { 0 } else { 1 } };
        }
        if let Some(why) = Self::held(id) {
            AppLog::add_sev(why, Sev::Warn);
            if id == "updates" {
                return Cleaned::default();
            }
        }
        if id == "shaders" {
            AppLog::add(L::t("Clean-up: games compile their shaders again, the first match after it can stutter"));
        }
        let now = SystemTime::now();
        let mut c = Cleaned::default();
        for (root, age) in Self::roots(id) {
            Self::walk(&root, age, true, now, &mut c);
        }
        c
    }
}

#[cfg(windows)]
mod bin {
    use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO};

    pub fn size() -> u64 {
        let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
        // SAFETY: a zeroed struct with its size set; a null root asks for every drive.
        let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
        if hr == 0 && info.i64Size > 0 { info.i64Size as u64 } else { 0 }
    }

    pub fn empty() -> bool {
        // SAFETY: no window, every drive, no dialogs.
        let hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
        hr == 0
    }
}

#[cfg(not(windows))]
mod bin {
    pub fn size() -> u64 {
        0
    }
    pub fn empty() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;

    fn file(p: &Path, bytes: usize, age_days: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = File::create(p).unwrap();
        f.write_all(&vec![7u8; bytes]).unwrap();
        let when = SystemTime::now() - Duration::from_secs(age_days * DAY);
        #[cfg(not(windows))]
        f.set_modified(when).unwrap();
        // the age counts from the later of the two dates, and on Windows a file made here was created just now
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            f.set_times(std::fs::FileTimes::new().set_modified(when).set_created(when)).unwrap();
        }
    }

    #[test]
    fn only_old_files_inside_the_folder_go_and_the_folder_itself_stays() {
        let root = std::env::temp_dir().join(format!("dos-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        file(&root.join("old.bin"), 1000, 10);
        file(&root.join("fresh.bin"), 500, 0);
        file(&root.join("sub").join("deep").join("old2.bin"), 300, 30);
        file(&root.join("keep").join("fresh2.bin"), 200, 0);
        let outside = std::env::temp_dir().join(format!("dos-clean-outside-{}", std::process::id()));
        file(&outside.join("precious.txt"), 50, 100);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

        let now = SystemTime::now();
        let mut c = Cleaned::default();
        Cleanup::walk(&root, 7 * DAY, false, now, &mut c);
        assert_eq!((c.freed, c.removed, c.skipped), (1300, 2, 0)); // counting deletes nothing
        assert!(root.join("old.bin").exists());

        let mut c = Cleaned::default();
        Cleanup::walk(&root, 7 * DAY, true, now, &mut c);
        assert_eq!((c.freed, c.removed), (1300, 2));
        assert!(root.exists() && root.join("fresh.bin").exists() && root.join("keep").join("fresh2.bin").exists());
        assert!(!root.join("old.bin").exists() && !root.join("sub").exists()); // the emptied sub-folders went too
        assert!(outside.join("precious.txt").exists()); // a link is never followed
        // age 0: everything inside goes, the folder stays
        let mut c = Cleaned::default();
        Cleanup::walk(&root, 0, true, now, &mut c);
        assert_eq!(c.freed, 700);
        assert!(root.exists());
        // a missing folder and a file given as the folder: nothing happens
        let mut c = Cleaned::default();
        Cleanup::walk(&root.join("nope"), 0, true, now, &mut c);
        Cleanup::walk(&outside.join("precious.txt"), 0, true, now, &mut c);
        assert_eq!(c, Cleaned::default());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    /// 2.1.1-test7: TEMP on a drive root, on the Windows folder, a profile or any folder that is not for temporary files
    /// is never walked.
    #[test]
    fn only_a_folder_for_temporary_files_is_taken_for_temp() {
        let no: Vec<String> = [r"C:\Windows", r"C:\Users\Ars", r"C:\Users\Ars\AppData\Local", r"C:\Program Files"].map(String::from).to_vec();
        for ok in [r"C:\Users\Ars\AppData\Local\Temp", r"C:\Users\ARS~1\AppData\Local\Temp\", r"C:\Users\Ars\AppData\Local\Temp\2", r"D:\Temp", "R:/TMP", r"C:\Windows\Temp", r"E:\my temp"] {
            assert!(Cleanup::temp_root_ok(ok, &no), "{}", ok);
        }
        for bad in [r"D:\", "D:", "R:/", r"C:\Windows", r"c:\windows\", r"C:\Users", r"C:\Users\Ars", r"C:\Users\Ars\AppData", r"D:\Games", r"D:\Templates", r"D:\Work\2026", r"D:\Temp\..", r"\\server\temp", r"\\?\C:\Temp", "temp", ""] {
            assert!(!Cleanup::temp_root_ok(bad, &no), "{}", bad);
        }
        // a protected folder inside a temp-named one
        assert!(!Cleanup::temp_root_ok(r"D:\Temp", &[r"D:\Temp\Profile".to_string()]));
    }

    /// 2.1.1-test7: the age counts from the later date: files unpacked a minute ago keep the old dates of their package.
    #[test]
    fn the_age_is_the_later_of_creation_and_change() {
        let now = SystemTime::now();
        let old = now - Duration::from_secs(400 * DAY);
        assert_eq!(Some(now), Cleanup::newest(Some(old), Some(now)));
        assert_eq!(Some(now), Cleanup::newest(Some(now), Some(old)));
        assert_eq!(Some(old), Cleanup::newest(Some(old), None));
        assert_eq!(None, Cleanup::newest(None, None));
    }

    /// 2.1.1-test7: a fresh empty folder stays (an installer made it a moment ago), an update that waits for a restart
    /// keeps its files.
    #[test]
    fn fresh_folders_and_pending_updates_stay() {
        let _g = crate::base::hooks::static_hooks();
        let root = std::env::temp_dir().join(format!("dos-clean-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("new").join("empty")).unwrap();
        let mut c = Cleaned::default();
        Cleanup::walk(&root, DAY, true, SystemTime::now(), &mut c);
        assert!(root.join("new").join("empty").is_dir());
        let _ = std::fs::remove_dir_all(&root);
        UPDATE_PENDING_HOOK.set(Some(std::sync::Arc::new(|| true)));
        assert!(Cleanup::held("updates").is_some() && Cleanup::held("apps").is_none());
        assert_eq!((0, Cleaned::default()), (Cleanup::scan("updates"), Cleanup::clean("updates")));
        UPDATE_PENDING_HOOK.set(None);
    }

    #[test]
    fn every_kind_names_folders_under_known_roots_only() {
        for id in Cleanup::IDS {
            for (root, _) in Cleanup::roots(id) {
                assert!(root.is_absolute(), "{id}: {}", root.display());
                assert!(root.components().count() >= 3, "{id}: too shallow: {}", root.display());
            }
        }
        assert!(Cleanup::roots("nonsense").is_empty());
    }
}
