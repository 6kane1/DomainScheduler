//! The Cleanup tools (1.17.6-test9): six kinds of files a user may remove to free disk space. Nothing here runs by
//! itself: `scan` only counts, `clean` deletes when the user presses the button of that tool.
//!
//! Safety rules (owner's top rule: never break the system):
//! - only files inside the folders listed in `roots` are deleted, and only those older than the age of that folder
//!   (a running program or a running update keeps its fresh files);
//! - a file that is in use fails to delete and is counted as skipped; nothing is forced or scheduled for a reboot;
//! - links and junctions are never followed and never deleted through;
//! - the listed folders themselves stay; only emptied sub-folders are removed;
//! - the recycle bin is emptied by Windows' own call.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: u64 = 24 * 3600;
/// A walk stops after this many entries (a broken or enormous tree never hangs the program).
const MAX_ENTRIES: usize = 400_000;
const MAX_DEPTH: usize = 16;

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
                if let Some(t) = Self::env("TEMP") {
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
        let mut dirs: Vec<PathBuf> = Vec::new();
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
                        dirs.push(path);
                    }
                    continue;
                }
                let old_enough = min_age == 0 || md.modified().ok().and_then(|m| now.duration_since(m).ok()).map(|d| d >= Duration::from_secs(min_age)).unwrap_or(false);
                if !old_enough {
                    continue;
                }
                // counting only, or the file really went: both add to what is (or would be) freed
                if !delete || std::fs::remove_file(&path).is_ok() {
                    out.freed += md.len();
                    out.removed += 1;
                } else {
                    out.skipped += 1;
                }
            }
        }
        if delete {
            // deepest first; a folder that still holds something simply stays
            dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
            for d in dirs {
                let _ = std::fs::remove_dir(&d);
            }
        }
    }

    /// What `clean` would free now, in bytes.
    pub fn scan(id: &str) -> u64 {
        if id == "bin" {
            return bin::size();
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
        f.set_modified(SystemTime::now() - Duration::from_secs(age_days * DAY)).unwrap();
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
