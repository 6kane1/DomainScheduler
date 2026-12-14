//! Small files the user cannot get back (saved settings, the import backup): written to a temporary file that then takes
//! the name; reading tells a missing file from one that cannot be read. (Lists are saved by `system::util::save_user_json`.)

use serde_json::Value;
use std::path::{Path, PathBuf};

fn beside(path: &Path, ext: &str) -> PathBuf {
    let mut p = path.as_os_str().to_os_string();
    p.push(ext);
    PathBuf::from(p)
}

/// Writes the whole file or leaves the old one as it was (a power loss or a full disk never leaves half a file).
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = beside(path, ".tmp");
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(data).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// What a JSON file holds. "Not there" and "there, but not readable" are different answers: whoever saves after the
/// second one would wipe what the user had.
#[derive(Clone, Debug, PartialEq)]
pub enum Stored {
    Missing,
    /// The file cannot be read now (locked, access denied): nothing may be saved over it.
    Locked(String),
    /// The file was read but is not what it should be.
    Damaged,
    Ok(Value),
}

pub fn read_json(path: &Path, good: impl Fn(&Value) -> bool) -> Stored {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::Missing,
        Err(e) => Stored::Locked(e.to_string()),
        Ok(b) => match std::str::from_utf8(&b).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()) {
            Some(v) if good(&v) => Stored::Ok(v),
            _ => Stored::Damaged,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dos-file-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn missing_damaged_and_unreadable_are_different_answers() {
        let d = dir("read");
        let p = d.join("x.json");
        let arr = |v: &Value| v.is_array();
        assert_eq!(Stored::Missing, read_json(&p, arr));
        write_atomic(&p, b"[1]").unwrap();
        assert_eq!(Stored::Ok(json!([1])), read_json(&p, arr));
        for bad in ["[1, 2", "{}"] {
            std::fs::write(&p, bad).unwrap();
            assert_eq!(Stored::Damaged, read_json(&p, arr));
        }
        // a folder at the place of the file stands for one that is locked
        let q = d.join("y.json");
        std::fs::create_dir(&q).unwrap();
        assert!(matches!(read_json(&q, arr), Stored::Locked(_)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file() {
        let d = dir("atomic");
        let p = d.join("x.json");
        write_atomic(&p, b"old").unwrap();
        std::fs::create_dir(d.join("x.json.tmp")).unwrap(); // the temporary file cannot be made
        assert!(write_atomic(&p, b"new").is_err());
        assert_eq!("old", std::fs::read_to_string(&p).unwrap());
        let _ = std::fs::remove_dir_all(d);
    }
}
