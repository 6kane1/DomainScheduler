//! The registry (and the device restart) under every interrupt value the program writes or puts back: the manual pins
//! (`devices`) and the undo of the old automatic layout (`etw::irq_auto`). A wrong value here can stop Windows from
//! starting, so all of it goes through one seam that tests replace with a registry in memory (`IRQ_STORE_HOOK`).

use crate::base::hooks::Hook;
use crate::base::l::L;
use crate::base::model::PciDevice;
use crate::lf;
use std::sync::Arc;

/// A registry value of the kinds these keys hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IrqValue {
    Text(String),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
    /// Any other registry type (its number): it cannot be kept in a backup, so nothing is written over it.
    Other(u32),
}

impl IrqValue {
    /// The text of the backups: "" absent, "d:int", "q:number", "b:HEX", "s:text". Err: a type the backup cannot hold.
    pub fn enc(v: Option<&IrqValue>) -> Result<String, String> {
        Ok(match v {
            None => String::new(),
            Some(IrqValue::Dword(d)) => format!("d:{}", *d as i32),
            Some(IrqValue::Qword(q)) => format!("q:{}", q),
            Some(IrqValue::Binary(b)) => format!("b:{}", super::util::hex_upper(b)),
            Some(IrqValue::Text(s)) => format!("s:{}", s),
            Some(IrqValue::Other(k)) => return Err(lf!("a registry value of the type {0} cannot be backed up", *k as i32)),
        })
    }

    /// The value of a backup text (None: absent).
    pub fn dec(enc: &str) -> Result<Option<IrqValue>, String> {
        let bad = || format!("The input string '{}' was not in a correct format.", enc);
        if enc.is_empty() {
            return Ok(None);
        }
        Ok(Some(if let Some(x) = enc.strip_prefix("d:") {
            IrqValue::Dword(crate::base::settings::parse_int_integer_style(x).ok_or_else(bad)? as u32)
        } else if let Some(x) = enc.strip_prefix("q:") {
            IrqValue::Qword(x.parse().map_err(|_| bad())?)
        } else if let Some(x) = enc.strip_prefix("b:") {
            IrqValue::Binary(super::util::from_hex(x).ok_or_else(bad)?)
        } else if let Some(x) = enc.strip_prefix("s:") {
            IrqValue::Text(x.to_string())
        } else {
            return Err(bad());
        }))
    }

    /// The processors of an AssignmentSetOverride: Windows reads it as binary, DWORD or QWORD
    /// (docs/ida/windows-interrupts.md, point 2). None: not a mask.
    pub fn mask(&self) -> Option<u64> {
        match self {
            IrqValue::Dword(d) => Some(*d as u64),
            IrqValue::Qword(q) => Some(*q),
            IrqValue::Binary(b) if !b.is_empty() => {
                let mut full = [0u8; 8];
                let n = b.len().min(8);
                full[..n].copy_from_slice(&b[..n]);
                Some(u64::from_le_bytes(full))
            }
            _ => None,
        }
    }
}

/// hive: "HKLM" or "HKCU". Every call says in words why it failed.
pub trait IIrqStore: Send + Sync {
    /// Err: it is not known whether the key is there (never treated as "gone").
    fn has_key(&self, hive: &str, path: &str) -> Result<bool, String>;
    /// None: the key or the value does not exist.
    fn get(&self, hive: &str, path: &str, name: &str) -> Result<Option<IrqValue>, String>;
    fn create_key(&self, hive: &str, path: &str) -> Result<(), String>;
    /// Creates the key when it is missing.
    fn set(&self, hive: &str, path: &str, name: &str, v: &IrqValue) -> Result<(), String>;
    /// Nothing to do when the key or the value does not exist.
    fn delete(&self, hive: &str, path: &str, name: &str) -> Result<(), String>;
    /// Restarts the device so its interrupt policy takes effect; None, or why it takes effect only later.
    fn restart(&self, dev: &PciDevice) -> Option<String>;

    /// Writes a backed-up value: "" deletes it.
    fn put(&self, hive: &str, path: &str, name: &str, enc: &str) -> Result<(), String> {
        match IrqValue::dec(enc)? {
            Some(v) => self.set(hive, path, name, &v),
            None => self.delete(hive, path, name),
        }
    }
}

/// Tests: replaces the registry.
pub static IRQ_STORE_HOOK: Hook<dyn IIrqStore> = Hook::new();

pub fn irq_store() -> Arc<dyn IIrqStore> {
    IRQ_STORE_HOOK.get().unwrap_or_else(|| Arc::new(WinIrqStore))
}

pub struct WinIrqStore;

#[cfg(windows)]
impl WinIrqStore {
    fn hive(h: &str) -> crate::native::reg::Hive {
        if h == "HKCU" { crate::native::reg::Hive::CurrentUser } else { crate::native::reg::Hive::LocalMachine }
    }

    fn err(msg: String) -> String {
        if msg == crate::native::reg::error_text(5) { L::t("Access denied: run as administrator").to_string() } else { msg }
    }

    /// None: the key does not exist.
    fn open(hive: &str, path: &str, writable: bool) -> Result<Option<crate::native::reg::Key>, String> {
        match crate::native::reg::Key::open_err(Self::hive(hive), path, writable) {
            Ok(k) => Ok(Some(k)),
            Err(2) | Err(3) => Ok(None),
            Err(c) => Err(Self::err(crate::native::reg::error_text(c))),
        }
    }
}

#[cfg(windows)]
impl IIrqStore for WinIrqStore {
    fn has_key(&self, hive: &str, path: &str) -> Result<bool, String> {
        Self::open(hive, path, false).map(|k| k.is_some())
    }
    fn get(&self, hive: &str, path: &str, name: &str) -> Result<Option<IrqValue>, String> {
        use crate::native::reg::RegValue;
        Ok(Self::open(hive, path, false)?.and_then(|k| k.get(name)).map(|v| match v {
            RegValue::Dword(d) => IrqValue::Dword(d),
            RegValue::Qword(q) => IrqValue::Qword(q),
            RegValue::Binary(b) => IrqValue::Binary(b),
            RegValue::Sz(s) => IrqValue::Text(s),
            RegValue::ExpandSz(_) => IrqValue::Other(2),
            RegValue::MultiSz(_) => IrqValue::Other(7),
            RegValue::Other(k, _) => IrqValue::Other(k),
        }))
    }
    fn create_key(&self, hive: &str, path: &str) -> Result<(), String> {
        crate::native::reg::Key::create(Self::hive(hive), path).map(|_| ()).map_err(Self::err)
    }
    fn set(&self, hive: &str, path: &str, name: &str, v: &IrqValue) -> Result<(), String> {
        use crate::native::reg::{Key, RegValue};
        let v = match v {
            IrqValue::Dword(d) => RegValue::Dword(*d),
            IrqValue::Qword(q) => RegValue::Qword(*q),
            IrqValue::Binary(b) => RegValue::Binary(b.clone()),
            IrqValue::Text(s) => RegValue::Sz(s.clone()),
            IrqValue::Other(k) => return Err(lf!("a registry value of the type {0} cannot be backed up", *k as i32)),
        };
        Key::create(Self::hive(hive), path).and_then(|k| k.set(name, &v)).map_err(Self::err)
    }
    fn delete(&self, hive: &str, path: &str, name: &str) -> Result<(), String> {
        match Self::open(hive, path, true)? {
            Some(k) => k.delete_value(name, false).map_err(Self::err),
            None => Ok(()),
        }
    }
    fn restart(&self, dev: &PciDevice) -> Option<String> {
        super::devices::win::restart(dev)
    }
}

#[cfg(not(windows))]
impl IIrqStore for WinIrqStore {
    fn has_key(&self, _h: &str, _p: &str) -> Result<bool, String> {
        Err("Device writes need Windows".into())
    }
    fn get(&self, _h: &str, _p: &str, _n: &str) -> Result<Option<IrqValue>, String> {
        Err("Device writes need Windows".into())
    }
    fn create_key(&self, _h: &str, _p: &str) -> Result<(), String> {
        Err("Device writes need Windows".into())
    }
    fn set(&self, _h: &str, _p: &str, _n: &str, _v: &IrqValue) -> Result<(), String> {
        Err("Device writes need Windows".into())
    }
    fn delete(&self, _h: &str, _p: &str, _n: &str) -> Result<(), String> {
        Err("Device writes need Windows".into())
    }
    fn restart(&self, _d: &PciDevice) -> Option<String> {
        Some(L::t("Device list unavailable").to_string())
    }
}

/// The registry in memory (tests): keys exist only when they were added or written, a denied prefix fails every write.
#[cfg(any(test, feature = "testsupport"))]
#[derive(Default)]
pub struct MemIrqStore {
    pub keys: std::sync::Mutex<std::collections::BTreeSet<String>>,
    pub values: std::sync::Mutex<std::collections::BTreeMap<(String, String), IrqValue>>,
    /// Writes to a path that starts with one of these fail.
    pub denied: std::sync::Mutex<Vec<String>>,
    /// Writes of this value name are taken but not kept (the read-back differs).
    pub drops: std::sync::Mutex<Vec<String>>,
    /// Device instances that were restarted, in order.
    pub restarts: std::sync::Mutex<Vec<String>>,
}

#[cfg(any(test, feature = "testsupport"))]
impl MemIrqStore {
    fn full(hive: &str, path: &str) -> String {
        format!("{}|{}", hive, path).to_lowercase()
    }
    fn check(&self, path: &str) -> Result<(), String> {
        let d = crate::base::hooks::lock(&self.denied);
        if d.iter().any(|p| path.to_lowercase().starts_with(&p.to_lowercase())) { Err("denied".into()) } else { Ok(()) }
    }
    pub fn value(&self, path: &str, name: &str) -> Option<IrqValue> {
        self.get("HKLM", path, name).unwrap()
    }
}

#[cfg(any(test, feature = "testsupport"))]
impl IIrqStore for MemIrqStore {
    fn has_key(&self, hive: &str, path: &str) -> Result<bool, String> {
        let k = Self::full(hive, path);
        Ok(crate::base::hooks::lock(&self.keys).iter().any(|x| *x == k || x.starts_with(&format!("{}\\", k))))
    }
    fn get(&self, hive: &str, path: &str, name: &str) -> Result<Option<IrqValue>, String> {
        Ok(crate::base::hooks::lock(&self.values).get(&(Self::full(hive, path), name.to_lowercase())).cloned())
    }
    fn create_key(&self, hive: &str, path: &str) -> Result<(), String> {
        self.check(path)?;
        crate::base::hooks::lock(&self.keys).insert(Self::full(hive, path));
        Ok(())
    }
    fn set(&self, hive: &str, path: &str, name: &str, v: &IrqValue) -> Result<(), String> {
        self.create_key(hive, path)?;
        if !crate::base::hooks::lock(&self.drops).iter().any(|n| n == name) {
            crate::base::hooks::lock(&self.values).insert((Self::full(hive, path), name.to_lowercase()), v.clone());
        }
        Ok(())
    }
    fn delete(&self, hive: &str, path: &str, name: &str) -> Result<(), String> {
        self.check(path)?;
        crate::base::hooks::lock(&self.values).remove(&(Self::full(hive, path), name.to_lowercase()));
        Ok(())
    }
    fn restart(&self, dev: &PciDevice) -> Option<String> {
        crate::base::hooks::lock(&self.restarts).push(dev.pdo.clone());
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2.1.1-test7: a pin another tool stored as DWORD or QWORD is read and comes back in its own type.
    #[test]
    fn every_type_windows_reads_goes_to_the_backup_and_back() {
        for (v, enc, mask) in [
            (IrqValue::Dword(0x10), "d:16", Some(0x10)),
            (IrqValue::Dword(0xFFFF_FFFF), "d:-1", Some(0xFFFF_FFFF)),
            (IrqValue::Qword(1 << 40), "q:1099511627776", Some(1 << 40)),
            (IrqValue::Binary(vec![0x00, 0x40]), "b:0040", Some(0x4000)),
            (IrqValue::Text("1".into()), "s:1", None),
        ] {
            assert_eq!(Ok(enc.to_string()), IrqValue::enc(Some(&v)));
            assert_eq!(Ok(Some(v.clone())), IrqValue::dec(enc));
            assert_eq!(mask, v.mask());
        }
        assert_eq!(Ok(String::new()), IrqValue::enc(None));
        assert!(IrqValue::enc(Some(&IrqValue::Other(7))).is_err()); // never "absent": the undo would delete it
        assert!(IrqValue::dec("x:1").is_err() && IrqValue::dec("q:-1").is_err() && IrqValue::dec("b:0").is_err());
    }
}
