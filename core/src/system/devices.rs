//! PCI devices and their interrupt affinity (section 7), port of `Devices.cs`. Reading is used by the game mask
//! (pinned interrupts are kept off the game's cores); writing is a separate, manual operation: backup -> boot guard ->
//! registry -> device restart -> read-back -> rollback on mismatch. Nothing writes a pin by itself.
//! The registry is reached through `irq_store` only (tests: in memory).

use super::boot_guard::BootGuard;
use super::deps;
use super::irq_store::{irq_store, IIrqStore, IrqValue};
use super::util::{create_parent, move_overwrite, parse_stj_date, read_all_text, stj_date, write_all_text};
use crate::base::app_log::{AppLog, Sev};
use crate::base::ci::{self, CiMap, CiMapExt};
use crate::base::flags::Flags;
use crate::base::hooks::Hook;
use crate::base::l::L;
use crate::base::model::{IrqConfig, PciDevice};
use crate::base::state_dir::store_dir;
use crate::base::time::DateTime;
use crate::lf;
use crate::topo::reservation::Reservation;
use indexmap::IndexMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqKind {
    Dpc,
    Isr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrqResource {
    pub vector: i32,
    pub affinity: u64,
    pub group: u16,
    /// true = MSI
    pub message: bool,
    pub kind: IrqKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceFacts {
    pub driver_file: String,
    /// From the Devices state file, not the registry.
    pub restarted: DateTime,
    /// `Reservation::boot_utc()`
    pub boot: DateTime,
    pub resources: Vec<IrqResource>,
    /// Pins of the other devices.
    pub others: Vec<(String, u64)>,
}

impl Default for DeviceFacts {
    fn default() -> Self {
        DeviceFacts { driver_file: String::new(), restarted: DateTime::MIN, boot: DateTime::MIN, resources: Vec::new(), others: Vec::new() }
    }
}

// Test hooks.
pub static LIST_HOOK: Hook<dyn Fn() -> Vec<PciDevice> + Send + Sync> = Hook::new();
/// devInst -> (message interrupts, line interrupts, numbers)
pub static ALLOC_HOOK: Hook<dyn Fn(u32) -> (i32, i32, Vec<i32>) + Send + Sync> = Hook::new();
/// instance id -> raw IRQ resource descriptor data
pub static RESOURCE_HOOK: Hook<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync> = Hook::new();
/// instance id -> registry values
pub static READ_HOOK: Hook<dyn Fn(&str) -> IrqConfig + Send + Sync> = Hook::new();
pub static STATE_PATH_HOOK: Hook<dyn Fn() -> PathBuf + Send + Sync> = Hook::new();

static WRITE_CALLS: AtomicI32 = AtomicI32::new(0);
/// A graphics card was restarted by this program: its driver lost the clock values.
static CARD_RESTARTED: AtomicBool = AtomicBool::new(false);
static CARD_AT_STOCK: AtomicBool = AtomicBool::new(false);

const ENUM_ROOT: &str = r"SYSTEM\CurrentControlSet\Enum\";
const POLICY_SUB: &str = r"\Device Parameters\Interrupt Management\Affinity Policy";
const MSI_SUB: &str = r"\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties";
const BACKED_UP_NAMES: [&str; 5] = ["AssignmentSetOverride", "DevicePolicy", "DevicePriority", "MSISupported", "MessageNumberLimit"];

// ---- private copies of IrqAuto's pure checks (IrqAuto.cs; the etw area owns the original) ------------------

/// `\w` of .NET regex (letters, digits, connector punctuation, marks): enough for `\b`.
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `\bWORD\b` (ignore case) somewhere in s (s and w already lower case).
fn has_word(s: &[char], w: &str) -> bool {
    let w: Vec<char> = w.chars().collect();
    if w.len() > s.len() {
        return false;
    }
    (0..=s.len() - w.len()).any(|i| s[i..i + w.len()] == w[..] && (i == 0 || !word(s[i - 1])) && (i + w.len() == s.len() || !word(s[i + w.len()])))
}

/// `NVM\s*Express|NVMe|\bSATA\b|AHCI|\bRAID\b|SCSI|Storage|\bVMD\b|\bIDE\b|Mass Storage|Disk` (ignore case).
fn stor_name(name: &str) -> bool {
    let l = ci::lower(name);
    for part in ["nvme", "ahci", "scsi", "storage", "mass storage", "disk"] {
        if l.contains(part) {
            return true;
        }
    }
    let c: Vec<char> = l.chars().collect();
    for i in 0..c.len() {
        if c[i..].starts_with(&['n', 'v', 'm']) {
            let mut j = i + 3;
            while j < c.len() && c[j].is_whitespace() {
                j += 1;
            }
            if c[j..].starts_with(&['e', 'x', 'p', 'r', 'e', 's', 's']) {
                return true;
            }
        }
    }
    ["sata", "raid", "vmd", "ide"].iter().any(|w| has_word(&c, w))
}

/// `^(stornvme|storahci|...|usbstor)$` (ignore case; `$` also before a final "\n").
fn stor_service(service: &str) -> bool {
    let s = service.strip_suffix('\n').unwrap_or(service);
    let l = ci::lower(s);
    const EXACT: [&str; 21] = [
        "stornvme", "storahci", "storport", "iavroc", "rcraid", "rcbottom", "amd_sata", "amdsata", "amd_xata", "amdxata", "secnvme", "msahci", "pciide", "intelide",
        "atapi", "vmd", "arcsas", "stexstor", "disk", "uaspstor", "usbstor",
    ];
    const PREFIX: [&str; 8] = ["stornvm", "iastor", "nvme", "samsungnvme", "megasas", "lsi_", "percsas", "mvs"];
    EXACT.contains(&l.as_str()) || PREFIX.iter().any(|p| l.starts_with(p) && l[p.len()..].chars().all(word))
}

/// `IrqAuto.IsStorage`: a storage controller (NVMe, SATA/AHCI, RAID, VMD, SCSI) or a disk: never touched by the
/// interrupt layout or a manual pin. The boot disk always hangs on one of these, so a wrong value there can stop
/// Windows from starting.
fn irq_is_storage(cls: &str, name: &str, service: &str) -> bool {
    for c in ["SCSIAdapter", "HDC", "IDE", "Storage", "DiskDrive", "Volume", "StorageVolume"] {
        if ci::eq(cls, c) {
            return true;
        }
    }
    stor_name(name) || stor_service(service)
}

/// `IrqAuto.InstanceRx`: ENUMERATOR\DEVICE\INSTANCE, nothing that could reach outside the device's key.
fn instance_rx(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let p: Vec<&str> = s.split('\\').collect();
    if p.len() != 3 {
        return false;
    }
    let rest = |x: &str| (1..=200).contains(&x.chars().count()) && x.chars().all(|c| c.is_ascii_alphanumeric() || "&_.#{}+- ".contains(c));
    (1..=32).contains(&p[0].chars().count()) && p[0].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && rest(p[1]) && rest(p[2])
}

/// `IrqAuto.HasBackup` (irq-auto-backup.json exists; false when the state folder cannot be used).
pub(crate) fn irq_auto_has_backup() -> bool {
    store_dir().map(|d| d.join(deps::names::IRQ_AUTO_BACKUP).is_file()).unwrap_or(false)
}

/// The manual device backup: PCI instance -> value name -> "" (absent) / "d:int" / "q:number" / "b:hex" (`IrqValue::enc`).
/// C# Dictionary order.
#[derive(Default, Clone)]
struct Backup {
    devices: IndexMap<String, Option<IndexMap<String, Option<String>>>>,
    /// 2.1.1-test7: the processors this program pinned the device to (what `lost_card_pins` compares with).
    pins: IndexMap<String, u64>,
}

fn parse_backup(json: &str) -> Result<Option<Backup>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let o = match v {
        serde_json::Value::Null => return Ok(None),
        serde_json::Value::Object(o) => o,
        _ => return Err("The JSON value could not be converted to Backup.".into()),
    };
    let mut b = Backup::default();
    match o.get("Devices") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Object(d)) => {
            for (pdo, vals) in d {
                let inner = match vals {
                    serde_json::Value::Null => None,
                    serde_json::Value::Object(m) => {
                        let mut im = IndexMap::new();
                        for (k, x) in m {
                            im.insert(
                                k.clone(),
                                match x {
                                    serde_json::Value::Null => None,
                                    serde_json::Value::String(s) => Some(s.clone()),
                                    _ => return Err("The JSON value could not be converted to System.String.".into()),
                                },
                            );
                        }
                        Some(im)
                    }
                    _ => return Err("The JSON value could not be converted to Dictionary.".into()),
                };
                b.devices.insert(pdo.clone(), inner);
            }
        }
        Some(_) => return Err("The JSON value could not be converted to Dictionary.".into()),
    }
    if let Some(serde_json::Value::Object(p)) = o.get("Pins") {
        b.pins = p.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect();
    }
    Ok(Some(b))
}

fn backup_json(b: &Backup) -> String {
    let mut devs = serde_json::Map::new();
    for (pdo, vals) in &b.devices {
        let v = match vals {
            None => serde_json::Value::Null,
            Some(m) => {
                let mut o = serde_json::Map::new();
                for (k, x) in m {
                    o.insert(k.clone(), x.clone().map(serde_json::Value::String).unwrap_or(serde_json::Value::Null));
                }
                serde_json::Value::Object(o)
            }
        };
        devs.insert(pdo.clone(), v);
    }
    // serde_json's map is sorted; the C# file keeps insertion order. Both read the same.
    let mut root = serde_json::Map::new();
    root.insert("Devices".into(), serde_json::Value::Object(devs));
    if !b.pins.is_empty() {
        root.insert("Pins".into(), serde_json::Value::Object(b.pins.iter().map(|(k, v)| (k.clone(), serde_json::json!(v))).collect()));
    }
    serde_json::Value::Object(root).to_string()
}

/// `Devices` (static class).
pub struct Devices;

impl Devices {
    pub const BACKUP_NAME: &'static str = "irq-backup.json";

    pub fn backup_path() -> Result<PathBuf, String> {
        Ok(store_dir()?.join(Self::BACKUP_NAME))
    }

    /// A backup file exists (false when the state folder cannot be used).
    pub fn has_backup() -> bool {
        Self::backup_path().map(|p| p.is_file()).unwrap_or(false)
    }

    /// The present PCI devices (no name or no instance: skipped).
    pub fn list() -> Vec<PciDevice> {
        if let Some(h) = LIST_HOOK.get() {
            return h();
        }
        #[cfg(windows)]
        {
            win::list()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    pub fn list_pci_names() -> Vec<(String, String)> {
        Self::list().into_iter().map(|d| (d.name, d.pdo)).collect()
    }

    /// The device's interrupt settings in the registry.
    pub fn read_irq(instance: &str) -> IrqConfig {
        if let Some(h) = READ_HOOK.get() {
            return h(instance);
        }
        Self::read_irq_in(&*irq_store(), instance)
    }

    fn read_irq_in(st: &dyn IIrqStore, instance: &str) -> IrqConfig {
        let get = |sub: &str, n: &str| st.get("HKLM", &format!("{}{}{}", ENUM_ROOT, instance, sub), n).ok().flatten();
        let int = |sub: &str, n: &str| match get(sub, n) {
            Some(IrqValue::Dword(d)) => Some(d as i32),
            _ => None,
        };
        let mut c = IrqConfig { assign: get(POLICY_SUB, "AssignmentSetOverride").and_then(|v| v.mask()), priority: int(POLICY_SUB, "DevicePriority"), ..Default::default() };
        if let Some(m) = int(MSI_SUB, "MSISupported") {
            c.msi = m != 0;
        }
        if let Some(n) = int(MSI_SUB, "MessageNumberLimit") {
            c.msg_limit = n;
        }
        c
    }

    /// Devices whose interrupts are pinned to given processors (AssignmentSetOverride != 0).
    pub fn pinned_irqs() -> Vec<(String, u64)> {
        let mut res = Vec::new();
        for (name, inst) in Self::list_pci_names() {
            let c = Self::read_irq(&inst);
            if let Some(a) = c.assign.filter(|a| *a != 0) {
                res.push((name, a));
            }
        }
        res
    }

    /// The interrupts Windows allocated to a device: (message, line, numbers).
    pub fn allocated(dev_inst: u32) -> (i32, i32, Vec<i32>) {
        if let Some(h) = ALLOC_HOOK.get() {
            return h(dev_inst);
        }
        let res = Self::resources(dev_inst);
        (res.iter().filter(|r| r.message).count() as i32, res.iter().filter(|r| !r.message).count() as i32, res.iter().map(|r| r.vector).collect())
    }

    /// Allocated interrupt resources of a device (CfgMgr32, ALLOC_LOG_CONF, ResType_IRQ).
    pub fn resources(dev_inst: u32) -> Vec<IrqResource> {
        #[cfg(windows)]
        {
            win::resources(dev_inst)
        }
        #[cfg(not(windows))]
        {
            let _ = dev_inst;
            Vec::new()
        }
    }

    /// IRQ_DES_64 records (24 bytes each): Count, Type, Flags, Alloc_Num, Affinity. Message signalled interrupts carry
    /// the top bit of Alloc_Num. CfgMgr32 lists the interrupt (ISR) resources; DPC routines are not resources and are
    /// not visible here.
    pub fn parse_irq(data: Option<&[u8]>) -> Vec<IrqResource> {
        let mut list = Vec::new();
        let Some(data) = data else { return list };
        let mut off = 0usize;
        while off + 16 <= data.len() {
            let alloc = u32::from_le_bytes(data[off + 12..off + 16].try_into().unwrap_or([0; 4]));
            let aff = if off + 24 <= data.len() { u64::from_le_bytes(data[off + 16..off + 24].try_into().unwrap_or([0; 8])) } else { 0 };
            list.push(IrqResource { vector: alloc as i32, affinity: aff, group: 0, message: alloc & 0x8000_0000 != 0, kind: IrqKind::Isr });
            off += 24;
        }
        list
    }

    /// Raw IRQ descriptor data of a device (tests).
    pub fn resource(instance: &str) -> Option<Vec<u8>> {
        RESOURCE_HOOK.get().and_then(|h| h(instance))
    }

    // ---- facts (section 20): read-only diagnostics, used by the Report only ------------------------------------

    pub fn state_path() -> Result<PathBuf, String> {
        if let Some(h) = STATE_PATH_HOOK.get() {
            return Ok(h());
        }
        Ok(store_dir()?.join("devices-state.json"))
    }

    fn read_state() -> IndexMap<String, DateTime> {
        let r = (|| -> Option<IndexMap<String, DateTime>> {
            let p = Self::state_path().ok()?;
            if !p.is_file() {
                return None;
            }
            let v: serde_json::Value = serde_json::from_str(&read_all_text(&p).ok()?).ok()?;
            let mut m = IndexMap::new();
            match v {
                serde_json::Value::Object(o) => {
                    for (k, x) in o {
                        m.insert(k, parse_stj_date(x.as_str()?)?);
                    }
                }
                _ => return None,
            }
            Some(m)
        })();
        r.unwrap_or_default()
    }

    fn mark_restarted(pdo: &str) {
        let _ = (|| -> Result<(), String> {
            let mut st = Self::read_state();
            st.insert(pdo.to_string(), DateTime::utc_now());
            let p = Self::state_path()?;
            create_parent(&p).map_err(|e| e.to_string())?;
            let mut o = serde_json::Map::new();
            for (k, v) in &st {
                o.insert(k.clone(), serde_json::Value::String(stj_date(*v)));
            }
            write_all_text(&p, &serde_json::Value::Object(o).to_string()).map_err(|e| e.to_string())
        })();
    }

    fn driver_file_of(service: &str) -> String {
        if service.is_empty() {
            return String::new();
        }
        #[cfg(windows)]
        {
            use crate::native::reg::{Hive, Key, RegValue};
            let Some(k) = Key::open(Hive::LocalMachine, &format!(r"SYSTEM\CurrentControlSet\Services\{}", service), false) else { return String::new() };
            match k.get("ImagePath") {
                Some(RegValue::Sz(p)) | Some(RegValue::ExpandSz(p)) => {
                    let p = p.trim_matches('"');
                    let name = p.rsplit(['\\', '/']).next().unwrap_or("");
                    // "C:file" (no separator): the name after the drive.
                    let b = name.as_bytes();
                    if p == name && b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() { name[2..].to_string() } else { name.to_string() }
                }
                _ => String::new(),
            }
        }
        #[cfg(not(windows))]
        {
            String::new()
        }
    }

    pub fn facts(dev: &PciDevice, all_pins: Option<&[(String, u64)]>) -> DeviceFacts {
        let mut f = DeviceFacts { driver_file: Self::driver_file_of(&dev.service), ..Default::default() };
        f.boot = Reservation::boot_utc();
        if let Some(t) = Self::read_state().get(&dev.pdo) {
            f.restarted = *t;
        }
        f.resources = match Self::resource(&dev.pdo) {
            Some(raw) => Self::parse_irq(Some(&raw)),
            None => Self::resources(dev.dev_inst),
        };
        f.others = all_pins.unwrap_or(&[]).iter().filter(|p| p.0 != dev.name).cloned().collect();
        f
    }

    // ---- writing (manual only) -----------------------------------------------------------------------------

    /// 2.1.1-test1: the manual write may delete the device's DevicePriority (pure): only when the backup of its first
    /// change says the value did not exist then, i.e. an older version of the program wrote it. A value the device
    /// had before stays.
    pub fn drop_own_priority(vals: Option<&IndexMap<String, Option<String>>>) -> bool {
        vals.and_then(|v| v.get("DevicePriority")).is_some_and(|e| e.as_deref().unwrap_or("").is_empty())
    }

    /// One device of the backup may be restored (pure): a PCI instance ID and, for every value, a name and range this
    /// program writes (`IrqAuto.ValidIrqValue`).
    pub fn valid_backup_device(pdo: &str, vals: Option<&IndexMap<String, Option<String>>>) -> bool {
        let Some(vals) = vals else { return false };
        ci::starts_with(pdo, "PCI\\")
            && instance_rx(pdo)
            && vals.iter().all(|(k, v)| BACKED_UP_NAMES.contains(&k.as_str()) && crate::etw::IrqAuto::valid_irq_value(k, v.as_deref().unwrap_or("")))
    }

    fn clean(b: Option<Backup>, mut dropped: Option<&mut Vec<String>>) -> Backup {
        let mut c = Backup::default();
        for (pdo, vals) in b.map(|x| x.devices).unwrap_or_default() {
            if Self::valid_backup_device(&pdo, vals.as_ref()) {
                c.devices.insert(pdo, vals);
            } else if let Some(d) = dropped.as_deref_mut() {
                d.push(pdo);
            }
        }
        c
    }

    /// The backup and the entries in it that are not values this program writes. Err: the file is there and cannot be
    /// read (it is kept, and nothing may be written as if there were no backup).
    fn load_backup() -> Result<(Backup, Vec<String>), String> {
        let p = Self::backup_path()?;
        if !p.is_file() {
            return Ok((Backup::default(), Vec::new()));
        }
        let why = |e: String| lf!("the backup {0} cannot be read ({1})", Self::BACKUP_NAME, e);
        let mut dropped = Vec::new();
        let raw = parse_backup(&read_all_text(&p).map_err(|e| why(e.to_string()))?).map_err(why)?;
        let pins = raw.as_ref().map(|b| b.pins.clone()).unwrap_or_default();
        let mut b = Self::clean(raw, Some(&mut dropped));
        b.pins = pins;
        Ok((b, dropped))
    }

    fn save_backup(b: &Backup) -> Result<(), String> {
        let io = |e: std::io::Error| if e.kind() == std::io::ErrorKind::PermissionDenied { L::t("Access denied: run as administrator").to_string() } else { e.to_string() };
        let p = Self::backup_path()?;
        create_parent(&p).map_err(io)?;
        let tmp = PathBuf::from(format!("{}.tmp", p.display()));
        write_all_text(&tmp, &backup_json(b)).map_err(io)?;
        move_overwrite(&tmp, &p).map_err(io)
    }

    /// Takes over the manual device backup of an older version: only valid devices; None when none is left.
    pub fn import_backup(json: &str, existing: Option<&str>, dropped: Option<&mut Vec<String>>) -> Result<Option<String>, String> {
        let b = Self::clean(parse_backup(json)?, dropped);
        let mut cur = match existing {
            None => Backup::default(),
            Some(e) => Self::clean(parse_backup(e)?, None),
        };
        for (k, v) in b.devices {
            cur.devices.entry(k).or_insert(v);
        }
        Ok(if cur.devices.is_empty() { None } else { Some(backup_json(&cur)) })
    }

    /// `Devices.WriteCalls`.
    pub fn write_calls() -> i32 {
        WRITE_CALLS.load(Ordering::SeqCst)
    }

    /// Writes a device's interrupt policy: backup -> values -> device restart -> read-back; on a mismatch the backup is
    /// put back. Returns an error text, None on success.
    pub fn write(dev: Option<&PciDevice>, want: &IrqConfig) -> Option<String> {
        Self::write_with(dev, want, true)
    }

    /// restart = false: only the registry is written (and read back); the policy starts at the next start of Windows.
    pub fn write_with(dev: Option<&PciDevice>, want: &IrqConfig, restart: bool) -> Option<String> {
        WRITE_CALLS.fetch_add(1, Ordering::SeqCst);
        if Flags::refuse(Flags::DEVICES_WRITE, L::t("Device policy write")) {
            return Some(L::t("The feature flag devices-write is closed").to_string());
        }
        let Some(dev) = dev.filter(|d| !d.pdo.is_empty()) else { return Some(L::t("No device").to_string()) };
        if Self::is_storage(Some(dev)) {
            return Some(L::t("Storage controllers are never changed: a wrong value there can stop Windows from starting").to_string());
        }
        match Self::write_in(&*irq_store(), dev, want, restart) {
            Ok(r) => r,
            Err(e) => Some(e),
        }
    }

    fn write_in(st: &dyn IIrqStore, dev: &PciDevice, want: &IrqConfig, restart: bool) -> Result<Option<String>, String> {
        let (mut bk, dropped) = Self::load_backup()?;
        if !dropped.is_empty() {
            // The original of one of them would be lost under our own value: the user puts everything back first.
            return Err(lf!("Nothing was written: the backup holds entries this version cannot use ({0}). \"Put all back\" first.", dropped.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
        }
        // The original values, kept from the first change.
        if !bk.devices.contains_key(&dev.pdo) {
            let mut vals = IndexMap::new();
            for n in BACKED_UP_NAMES {
                let e = IrqValue::enc(st.get("HKLM", &Self::key_of(&dev.pdo, n), n)?.as_ref()).and_then(|e| {
                    if crate::etw::IrqAuto::valid_irq_value(n, &e) { Ok(e) } else { Err(lf!("{0} has a type or size this program cannot put back", n)) }
                });
                vals.insert(n.to_string(), Some(e.map_err(|e| lf!("Nothing was written: {0}", e))?));
            }
            if !Self::valid_backup_device(&dev.pdo, Some(&vals)) {
                return Err(lf!("Nothing was written: {0}", lf!("{0} has a type or size this program cannot put back", dev.pdo.as_str())));
            }
            bk.devices.insert(dev.pdo.clone(), Some(vals));
            Self::save_backup(&bk)?;
        }
        // The boot guard's marker before the first registry value: Windows that does not start fine afterwards gets the
        // backup back.
        BootGuard::mark_pending().map_err(|e| lf!("Nothing was written: the safety marker could not be saved ({0})", e))?;
        let vals = bk.devices.get(&dev.pdo).cloned().flatten();
        let mut forget_pin = || {
            if bk.pins.shift_remove(&dev.pdo).is_some() {
                let _ = Self::save_backup(&bk);
            }
        };
        if let Err(e) = Self::write_values(st, &dev.pdo, want, Self::drop_own_priority(vals.as_ref())) {
            forget_pin();
            return Err(match Self::restore_values(st, &dev.pdo, vals.as_ref()) {
                Ok(_) => lf!("{0}; the values of the backup were put back", e),
                Err(e2) => lf!("{0}; the values of the backup could not be put back ({1}): use \"Put all back\"", e, e2),
            });
        }
        let restarted = if restart { Self::restart(st, dev) } else { None };
        let got = Self::read_irq_in(st, &dev.pdo);
        if got.assign.unwrap_or(0) != want.assign.unwrap_or(0) || got.msi != want.msi || got.msg_limit != want.msg_limit {
            forget_pin();
            Self::restore_values(st, &dev.pdo, vals.as_ref())?;
            if restart {
                Self::restart(st, dev);
            }
            Self::after_restarts();
            return Ok(Some(L::t("The values did not stick: the backup was put back").to_string()));
        }
        match want.assign.filter(|a| *a != 0) {
            Some(a) => bk.pins.insert(dev.pdo.clone(), a),
            None => bk.pins.shift_remove(&dev.pdo),
        };
        if let Err(e) = Self::save_backup(&bk) {
            AppLog::add_sev(lf!("Devices: {0}", e), Sev::Warn);
        }
        Self::after_restarts();
        Ok(restarted)
    }

    /// The registry key a backed-up value lives in.
    fn key_of(pdo: &str, name: &str) -> String {
        format!("{}{}{}", ENUM_ROOT, pdo, if matches!(name, "MSISupported" | "MessageNumberLimit") { MSI_SUB } else { POLICY_SUB })
    }

    fn write_values(st: &dyn IIrqStore, pdo: &str, want: &IrqConfig, drop_priority: bool) -> Result<(), String> {
        let set = |n: &str, v: IrqValue| st.set("HKLM", &Self::key_of(pdo, n), n, &v);
        let del = |n: &str| st.delete("HKLM", &Self::key_of(pdo, n), n);
        match want.assign.filter(|a| *a != 0) {
            Some(a) => {
                set("AssignmentSetOverride", IrqValue::Binary(a.to_le_bytes().to_vec()))?;
                set("DevicePolicy", IrqValue::Dword(4))?; // IrqPolicySpecifiedProcessors
            }
            None => {
                del("AssignmentSetOverride")?;
                del("DevicePolicy")?;
            }
        }
        // 2.1.1-test1: DevicePriority is never written (acpi.sys overwrites it before the vectors are chosen: no effect);
        // only a value an older version wrote where the device had none is deleted. Undo still puts the backed-up value
        // back.
        if drop_priority {
            del("DevicePriority")?;
        }
        set("MSISupported", IrqValue::Dword(want.msi as u32))?;
        if want.msg_limit > 0 { set("MessageNumberLimit", IrqValue::Dword(want.msg_limit as u32)) } else { del("MessageNumberLimit") }
    }

    /// A storage controller or disk (never written; see `IrqAuto.IsStorage`).
    pub fn is_storage(dev: Option<&PciDevice>) -> bool {
        dev.map(|d| irq_is_storage(&d.class, &d.name, &d.service)).unwrap_or(false)
    }

    /// Puts every backed-up device back and removes the backup (and the boot guard's marker). One device that cannot be
    /// put back does not stop the others: it stays in the backup, the marker stays too, and the text says which.
    pub fn revert_all() -> Option<String> {
        let mut errors = Vec::new();
        if let Some(h) = deps::IRQ_AUTO_REVERT_EXTRAS.get() {
            if let Err(e) = h() {
                errors.push(e);
            }
        }
        if Self::has_backup() {
            if let Err(e) = Self::revert_manual(&*irq_store()) {
                errors.push(e);
            }
            Self::after_restarts();
        }
        if errors.is_empty() {
            BootGuard::clear();
            return None;
        }
        BootGuard::mark_revert_failed();
        Some(errors.join("; "))
    }

    fn revert_manual(st: &dyn IIrqStore) -> Result<(), String> {
        let (mut bk, dropped) = Self::load_backup()?;
        let path = Self::backup_path()?;
        let mut errors = Vec::new();
        if !dropped.is_empty() {
            // Never written back (the backup does not say what to write with administrator rights), never thrown away.
            let bad = PathBuf::from(format!("{}.bad", path.display()));
            std::fs::copy(&path, &bad).map_err(|e| e.to_string())?;
            errors.push(lf!("entries of the backup that are not values the program writes were not put back: {0} (kept in {1})", dropped.iter().take(5).cloned().collect::<Vec<_>>().join(", "), format!("{}.bad", Self::BACKUP_NAME)));
        }
        let mut devs: CiMap<PciDevice> = CiMap::new();
        for d in Self::list() {
            // ToDictionary: a duplicate instance id would throw; SetupAPI lists each device once.
            if !devs.ci_contains(&d.pdo) {
                let k = d.pdo.clone();
                devs.ci_insert(&k, d);
            }
        }
        let mut back = Vec::new();
        for (pdo, vals) in bk.devices.clone() {
            let name = devs.ci_get(&pdo).map(|d| d.name.clone()).unwrap_or_else(|| pdo.clone());
            match Self::restore_values(st, &pdo, vals.as_ref()) {
                Ok(there) => {
                    bk.devices.shift_remove(&pdo);
                    bk.pins.shift_remove(&pdo);
                    if there {
                        back.push(pdo);
                    }
                }
                Err(e) => errors.push(format!("{}: {}", name, e)),
            }
        }
        // The file first (a device restart can take the screen away), then the restarts.
        let left = if bk.devices.is_empty() { std::fs::remove_file(&path).map_err(|e| e.to_string()) } else { Self::save_backup(&bk) };
        if let Err(e) = left {
            errors.push(e);
        }
        for d in back.iter().filter_map(|pdo| devs.ci_get(pdo)) {
            if let Some(e) = Self::restart(st, d) {
                AppLog::add(format!("{}: {}", d.name, e));
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    /// The values of one device as the backup has them. Ok(false): Windows no longer knows this device (its Enum key is
    /// gone, for example after the card was replaced): there is nothing to put back.
    fn restore_values(st: &dyn IIrqStore, pdo: &str, vals: Option<&IndexMap<String, Option<String>>>) -> Result<bool, String> {
        let Some(vals) = vals.filter(|v| Self::valid_backup_device(pdo, Some(v))) else {
            return Err(lf!("Device backup: {0} holds values the program does not write; it was not restored", pdo));
        };
        if !st.has_key("HKLM", &format!("{}{}", ENUM_ROOT, pdo))? {
            AppLog::add(lf!("Device backup: {0} is no longer in this PC: nothing to put back", pdo));
            return Ok(false);
        }
        // Every value is tried, the first error is reported.
        let mut err = None;
        for n in BACKED_UP_NAMES {
            let enc = vals.get(n).cloned().flatten().unwrap_or_default();
            if let Err(e) = st.put("HKLM", &Self::key_of(pdo, n), n, &enc) {
                err.get_or_insert(e);
            }
        }
        match err {
            Some(e) => Err(e),
            None => Ok(true),
        }
    }

    /// Restarts a device so the interrupt policy takes effect (DIF_PROPERTYCHANGE / DICS_PROPCHANGE).
    fn restart(st: &dyn IIrqStore, dev: &PciDevice) -> Option<String> {
        let card = ci::eq(&dev.class, "Display");
        if card {
            crate::gpu::tdr::expect_restart(); // the events of our own restart are no driver reset
        }
        let r = st.restart(dev);
        if card {
            CARD_RESTARTED.store(true, Ordering::SeqCst);
        }
        if r.is_none() {
            Self::mark_restarted(&dev.pdo);
        }
        r
    }

    /// Whether a graphics card was restarted since the last call (the window names a lost overclock profile).
    pub fn take_card_restarted() -> bool {
        CARD_AT_STOCK.swap(false, Ordering::SeqCst)
    }

    /// A restarted graphics card is back at stock: the undervolt mode writes its confirmed values again.
    fn after_restarts() {
        if CARD_RESTARTED.swap(false, Ordering::SeqCst) {
            CARD_AT_STOCK.store(true, Ordering::SeqCst);
            for (line, sev) in crate::gpu::undervolt::Undervolt::after_card_restart() {
                AppLog::add_sev(line, sev);
            }
        }
    }

    // ---- a pin that is gone (2.1.1-test7) --------------------------------------------------------------------

    /// Graphics cards whose interrupt pin written by this program is no longer there: (name, the processors it was
    /// pinned to (0: written by an older version, not known), the processors now). A driver update writes the device's
    /// keys anew. Read only: nothing is ever pinned again by itself.
    pub fn lost_card_pins() -> Vec<(String, u64, u64)> {
        let Ok((bk, _)) = Self::load_backup() else { return Vec::new() };
        if bk.devices.is_empty() {
            return Vec::new();
        }
        let mut v = Vec::new();
        for d in Self::list().into_iter().filter(|d| ci::eq(&d.class, "Display")) {
            if !bk.devices.keys().any(|k| ci::eq(k, &d.pdo)) {
                continue;
            }
            let want = bk.pins.iter().find(|(k, _)| ci::eq(k, &d.pdo)).map(|(_, m)| *m).unwrap_or(0);
            let now = Self::read_irq(&d.pdo).assign.unwrap_or(0);
            if if want != 0 { now != want } else { now == 0 } {
                v.push((d.name, want, now));
            }
        }
        v
    }

    /// The sentence for the window and the journal; None when no pin is missing.
    pub fn pin_warning() -> Option<String> {
        let (name, want, now) = Self::lost_card_pins().into_iter().next()?;
        let text = |m: u64| if m == 0 { L::t("any").to_string() } else { crate::topo::Masks::ranges(m) };
        Some(if want != 0 {
            lf!("The interrupt pin of {0} is gone: it was written for processor {1}, now: {2}. A driver update usually resets it. Nothing is written by itself: choose the core and press Write if you want it back.", name, text(want), text(now))
        } else {
            lf!("The interrupt pin of {0} is gone. A driver update usually resets it. Nothing is written by itself: choose the core and press Write if you want it back.", name)
        })
    }
}

#[cfg(windows)]
pub(super) mod win {
    use super::*;
    use crate::native::win::wide;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;

    const INVALID: isize = -1;
    const SPDRP_DEVICEDESC: u32 = 0x0;
    const SPDRP_SERVICE: u32 = 0x4;
    const SPDRP_CLASS: u32 = 0x7;
    const SPDRP_DRIVER: u32 = 0x9;
    const SPDRP_FRIENDLYNAME: u32 = 0xC;
    const SPDRP_LOCATION_INFORMATION: u32 = 0xD;
    const CR_SUCCESS: u32 = 0;

    fn new_data() -> SP_DEVINFO_DATA {
        let mut d: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        d
    }

    fn prop(set: HDEVINFO, d: &SP_DEVINFO_DATA, p: u32) -> String {
        let mut buf = vec![0u8; 1024];
        let mut need: u32 = 0;
        if unsafe { SetupDiGetDeviceRegistryPropertyW(set, d, p, std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, &mut need) } == 0 {
            return String::new();
        }
        let n = (need as usize).min(buf.len());
        let w: Vec<u16> = buf[..n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let s = String::from_utf16_lossy(&w);
        s.trim_end_matches('\0').split('\0').next().unwrap_or("").to_string()
    }

    fn class_devs() -> HDEVINFO {
        let pci = wide("PCI");
        unsafe { SetupDiGetClassDevsW(std::ptr::null(), pci.as_ptr(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES) }
    }

    pub fn list() -> Vec<PciDevice> {
        let mut list = Vec::new();
        let set = class_devs();
        if set == INVALID || set == 0 {
            return list;
        }
        let mut d = new_data();
        let mut i = 0u32;
        while unsafe { SetupDiEnumDeviceInfo(set, i, &mut d) } != 0 {
            i += 1;
            let mut id = vec![0u16; 512];
            if unsafe { SetupDiGetDeviceInstanceIdW(set, &d, id.as_mut_ptr(), id.len() as u32, std::ptr::null_mut()) } == 0 {
                continue;
            }
            let id = crate::native::win::from_wide(&id);
            let mut name = prop(set, &d, SPDRP_FRIENDLYNAME);
            if name.is_empty() {
                name = prop(set, &d, SPDRP_DEVICEDESC);
            }
            if name.is_empty() || id.is_empty() {
                continue;
            }
            list.push(PciDevice {
                name,
                pdo: id,
                service: prop(set, &d, SPDRP_SERVICE),
                driver_key: prop(set, &d, SPDRP_DRIVER),
                dev_inst: d.DevInst,
                location: prop(set, &d, SPDRP_LOCATION_INFORMATION),
                class: prop(set, &d, SPDRP_CLASS),
            });
            d.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        }
        unsafe { SetupDiDestroyDeviceInfoList(set) };
        list
    }

    pub fn resources(dev_inst: u32) -> Vec<IrqResource> {
        let mut list = Vec::new();
        let mut conf: usize = 0;
        if unsafe { CM_Get_First_Log_Conf(&mut conf, dev_inst, ALLOC_LOG_CONF) } != CR_SUCCESS {
            return list;
        }
        let mut cur = conf;
        loop {
            let mut rd: usize = 0;
            if unsafe { CM_Get_Next_Res_Des(&mut rd, cur, ResType_IRQ, std::ptr::null_mut(), 0) } != CR_SUCCESS {
                break;
            }
            let mut size: u32 = 0;
            if unsafe { CM_Get_Res_Des_Data_Size(&mut size, rd, 0) } == CR_SUCCESS && size >= 16 {
                let mut data = vec![0u8; size as usize];
                if unsafe { CM_Get_Res_Des_Data(rd, data.as_mut_ptr() as *mut core::ffi::c_void, size, 0) } == CR_SUCCESS {
                    list.extend(Devices::parse_irq(Some(&data)));
                }
            }
            if cur != conf {
                unsafe { CM_Free_Res_Des_Handle(cur) };
            }
            cur = rd;
        }
        if cur != conf {
            unsafe { CM_Free_Res_Des_Handle(cur) };
        }
        unsafe { CM_Free_Log_Conf_Handle(conf) };
        list
    }

    /// SetupAPI took the request but only a restart of the PC completes it (DI_NEEDREBOOT / DI_NEEDRESTART).
    fn needs_reboot(set: HDEVINFO, d: &SP_DEVINFO_DATA) -> bool {
        let mut p: SP_DEVINSTALL_PARAMS_W = unsafe { std::mem::zeroed() };
        p.cbSize = std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32;
        // SAFETY: the set and the element of the call before, a zeroed block with its size set.
        unsafe { SetupDiGetDeviceInstallParamsW(set, d, &mut p) != 0 && (p.Flags as u32 & (DI_NEEDREBOOT as u32 | DI_NEEDRESTART as u32)) != 0 }
    }

    pub fn restart(dev: &PciDevice) -> Option<String> {
        let set = class_devs();
        if set == INVALID || set == 0 {
            return Some(L::t("Device list unavailable").to_string());
        }
        let mut d = new_data();
        let mut i = 0u32;
        let mut result = Some(L::t("The device was not found for a restart").to_string());
        while unsafe { SetupDiEnumDeviceInfo(set, i, &mut d) } != 0 {
            i += 1;
            if d.DevInst != dev.dev_inst {
                continue;
            }
            let p = SP_PROPCHANGE_PARAMS {
                ClassInstallHeader: SP_CLASSINSTALL_HEADER { cbSize: std::mem::size_of::<SP_CLASSINSTALL_HEADER>() as u32, InstallFunction: DIF_PROPERTYCHANGE },
                StateChange: DICS_PROPCHANGE,
                Scope: DICS_FLAG_CONFIGSPECIFIC,
                HwProfile: 0,
            };
            let ok = unsafe { SetupDiSetClassInstallParamsW(set, &d, &p.ClassInstallHeader, std::mem::size_of::<SP_PROPCHANGE_PARAMS>() as u32) } != 0
                && unsafe { SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set, &d) } != 0;
            result = if !ok {
                Some(lf!("The device did not restart (error {0}): the change applies after a reboot", crate::native::win::last_error()))
            } else if needs_reboot(set, &d) {
                Some(L::t("Windows asks for a restart of the PC for this device: the change applies after it").to_string())
            } else {
                None
            };
            break;
        }
        unsafe { SetupDiDestroyDeviceInfoList(set) };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::settings::{MemorySettingsBackend, Settings};
    use crate::base::state_dir::STORE_DIR_HOOK;
    use crate::base::time::Kind;
    use crate::system::irq_store::{MemIrqStore, IRQ_STORE_HOOK};
    use std::sync::Arc;

    /// DevicesTests.PinnedIrqsTakeNonZeroOverrides
    #[test]
    fn pinned_irqs_take_non_zero_overrides() {
        let _g = static_hooks();
        LIST_HOOK.set(Some(Arc::new(|| {
            ["GPU", "NIC", "USB"].iter().map(|n| PciDevice { name: n.to_string(), pdo: format!("PCI\\{}", n), ..Default::default() }).collect()
        })));
        READ_HOOK.set(Some(Arc::new(|id: &str| match id {
            "PCI\\GPU" => IrqConfig { assign: Some(0x10), ..Default::default() },
            "PCI\\NIC" => IrqConfig { assign: Some(0), ..Default::default() },
            _ => IrqConfig::default(),
        })));
        let p = Devices::pinned_irqs();
        LIST_HOOK.set(None);
        READ_HOOK.set(None);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, "GPU");
        assert_eq!(p[0].1, 0x10);
    }

    /// DevicesTests.ParseIrqDescriptor
    #[test]
    fn parse_irq_descriptor() {
        let mut d = vec![0u8; 48];
        d[12..16].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        d[16..24].copy_from_slice(&0x30u64.to_le_bytes());
        d[36..40].copy_from_slice(&16u32.to_le_bytes());
        let r = Devices::parse_irq(Some(&d));
        assert_eq!(r.len(), 2);
        assert!(r[0].message);
        assert_eq!(r[0].affinity, 0x30);
        assert!(!r[1].message);
        assert_eq!(r[1].vector, 16);
        assert!(r.iter().all(|x| x.kind == IrqKind::Isr));
    }

    /// DevicesTests.FactsReadRestartFromTheStateFile
    #[test]
    fn facts_read_restart_from_the_state_file() {
        let _g = static_hooks();
        let dir = std::env::temp_dir().join(format!("ds-dev-{}", super::super::util::guid_n()));
        std::fs::create_dir_all(&dir).unwrap();
        let d2 = dir.clone();
        STATE_PATH_HOOK.set(Some(Arc::new(move || d2.join("state.json"))));
        RESOURCE_HOOK.set(Some(Arc::new(|_: &str| {
            let mut d = vec![0u8; 24];
            d[12..16].copy_from_slice(&0x8000_0010u32.to_le_bytes());
            Some(d)
        })));
        let at = DateTime::from_parts(2026, 5, 1, 10, 0, 0, Kind::Utc).unwrap();
        std::fs::write(Devices::state_path().unwrap(), r#"{"PCI\\GPU":"2026-05-01T10:00:00Z"}"#).unwrap();
        let f = Devices::facts(&PciDevice { name: "GPU".into(), pdo: "PCI\\GPU".into(), ..Default::default() }, Some(&[("GPU".into(), 0x10), ("NIC".into(), 0x20)]));
        STATE_PATH_HOOK.set(None);
        RESOURCE_HOOK.set(None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(f.restarted, at);
        assert!(f.resources[0].message);
        assert_eq!(f.others.len(), 1);
        assert_eq!(f.others[0].0, "NIC");
    }

    /// FuzzTests.InterruptAndCpuSetBuffersNeverThrow (the Devices part)
    #[test]
    fn interrupt_buffers_never_throw() {
        let mut r = crate::base::testrand::Rand::new(1603);
        for _ in 0..crate::base::testrand::iterations() {
            Devices::parse_irq(Some(&r.bytes(600)));
        }
        assert!(Devices::parse_irq(None).is_empty());
    }

    /// SafetyTests.StorageControllersAreNeverTouched (IrqAuto.IsStorage cases and the Devices part)
    #[test]
    fn storage_controllers_are_never_touched() {
        assert!(irq_is_storage("SCSIAdapter", "Standard NVM Express Controller", "stornvme"));
        assert!(irq_is_storage("HDC", "Standard SATA AHCI Controller", "storahci"));
        assert!(irq_is_storage("System", "Intel(R) RST VMD Controller", "iaStorVD"));
        assert!(irq_is_storage("", "AMD-RAID Bottom Device", "rcbottom"));
        assert!(irq_is_storage("", "Samsung NVMe Controller", ""));
        assert!(irq_is_storage("", "x", "secnvme"));
        assert!(!irq_is_storage("Display", "NVIDIA GeForce RTX 5060", "nvlddmkm"));
        assert!(!irq_is_storage("USB", "AMD USB 3.10 eXtensible Host Controller - 1.10 (Microsoft)", "USBXHCI"));
        assert!(!irq_is_storage("Net", "Realtek PCIe 2.5GbE Family Controller", "rt25cx21x64"));
        assert!(!irq_is_storage("MEDIA", "Realtek(R) Audio", "IntcAzAudAddService"));
        assert!(Devices::is_storage(Some(&PciDevice { class: "SCSIAdapter".into(), name: "Standard NVM Express Controller".into(), ..Default::default() })));
        assert!(stor_name("NVM   express x") && !stor_name("Ideal") && stor_name("IDE Channel"));
    }

    fn vals(list: &[(&str, &str)]) -> IndexMap<String, Option<String>> {
        list.iter().map(|(k, v)| (k.to_string(), Some(v.to_string()))).collect()
    }

    /// 2.1.1-test1: DevicePriority is never written; the manual write deletes it only when the backup says the device
    /// had none (an older version wrote it). A value the device had before stays; the backup still restores it.
    #[test]
    fn manual_write_drops_only_a_device_priority_the_program_wrote() {
        assert!(Devices::drop_own_priority(Some(&vals(&[("DevicePolicy", "d:4"), ("DevicePriority", "")]))));
        let mut null = IndexMap::new();
        null.insert("DevicePriority".to_string(), None);
        assert!(Devices::drop_own_priority(Some(&null)));
        assert!(!Devices::drop_own_priority(Some(&vals(&[("DevicePriority", "d:3")]))));
        assert!(!Devices::drop_own_priority(Some(&vals(&[("DevicePolicy", "d:4")]))));
        assert!(!Devices::drop_own_priority(None));
        // backups that hold a DevicePriority stay valid, so Undo can put the old value back
        let pdo = r"PCI\VEN_10DE&DEV_2D04&SUBSYS_00000000&REV_A1\4&2f9a8b1&0&0008";
        assert!(Devices::valid_backup_device(pdo, Some(&vals(&[("DevicePriority", "d:3")]))));
        assert!(Devices::valid_backup_device(pdo, Some(&vals(&[("DevicePriority", "")]))));
    }

    const CARD: &str = r"PCI\VEN_10DE&DEV_2D04&SUBSYS_00000000&REV_A1\4&2f9a8b1&0&0008";
    const USB: &str = r"PCI\VEN_1022&DEV_43F7&SUBSYS_00000000&REV_01\4&11&0&0010";

    /// A PC with a graphics card and a USB controller, its registry in memory, the state folder in %TEMP%.
    struct Pc {
        st: Arc<MemIrqStore>,
        dir: PathBuf,
        _b: crate::base::settings::BackendGuard,
        _g: std::sync::MutexGuard<'static, ()>,
    }

    fn dev(pdo: &str) -> PciDevice {
        let card = pdo == CARD;
        PciDevice { name: if card { "Card" } else { "USB" }.into(), pdo: pdo.into(), class: if card { "Display" } else { "USB" }.into(), ..Default::default() }
    }
    fn pol(pdo: &str) -> String {
        format!("{}{}{}", ENUM_ROOT, pdo, POLICY_SUB)
    }
    fn msi(pdo: &str) -> String {
        format!("{}{}{}", ENUM_ROOT, pdo, MSI_SUB)
    }
    fn pin(lp: u32) -> IrqConfig {
        IrqConfig { assign: Some(1 << lp), msi: true, ..Default::default() }
    }

    impl Pc {
        fn new() -> Pc {
            let g = static_hooks();
            let b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
            let _ = Flags::set(Flags::DEVICES_WRITE, true);
            let dir = std::env::temp_dir().join(format!("ds-irq-{}", super::super::util::guid_n()));
            std::fs::create_dir_all(&dir).unwrap();
            let d2 = dir.clone();
            STORE_DIR_HOOK.set(Some(Arc::new(move || d2.clone())));
            let st = Arc::new(MemIrqStore::default());
            for p in [CARD, USB] {
                st.create_key("HKLM", &format!("{}{}", ENUM_ROOT, p)).unwrap();
                st.set("HKLM", &msi(p), "MSISupported", &IrqValue::Dword(1)).unwrap();
            }
            IRQ_STORE_HOOK.set(Some(st.clone()));
            LIST_HOOK.set(Some(Arc::new(|| vec![dev(CARD), dev(USB)])));
            Pc { st, dir, _b: b, _g: g }
        }
        fn assign(&self, pdo: &str) -> Option<IrqValue> {
            self.st.value(&pol(pdo), "AssignmentSetOverride")
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            STORE_DIR_HOOK.set(None);
            IRQ_STORE_HOOK.set(None);
            LIST_HOOK.set(None);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// 2.1.1-test7: the write path as a whole: backup and marker first, the values, the restart, and back to exactly
    /// what was there, in its own registry type.
    #[test]
    fn a_pin_is_written_with_a_backup_and_goes_back_exactly() {
        let pc = Pc::new();
        pc.st.set("HKLM", &pol(CARD), "AssignmentSetOverride", &IrqValue::Dword(0x10)).unwrap();
        pc.st.set("HKLM", &pol(USB), "AssignmentSetOverride", &IrqValue::Qword(0x20)).unwrap();
        pc.st.set("HKLM", &pol(USB), "DevicePolicy", &IrqValue::Dword(4)).unwrap();
        assert_eq!((Some(0x10), Some(0x20)), (Devices::read_irq(CARD).assign, Devices::read_irq(USB).assign)); // shown as a pin
        for p in [CARD, USB] {
            assert_eq!(None, Devices::write(Some(&dev(p)), &pin(14)));
            assert_eq!(Some(IrqValue::Binary((1u64 << 14).to_le_bytes().to_vec())), pc.assign(p));
            assert_eq!(Some(IrqValue::Dword(4)), pc.st.value(&pol(p), "DevicePolicy"));
        }
        assert!(BootGuard::load().unwrap().pending);
        assert_eq!(None, Devices::write(Some(&dev(USB)), &pin(12))); // a second write keeps the first original
        assert_eq!(None, Devices::revert_all());
        assert_eq!((Some(IrqValue::Dword(0x10)), Some(IrqValue::Qword(0x20))), (pc.assign(CARD), pc.assign(USB)));
        assert_eq!((None, Some(IrqValue::Dword(4))), (pc.st.value(&pol(CARD), "DevicePolicy"), pc.st.value(&pol(USB), "DevicePolicy")));
        let mut r = crate::base::hooks::lock(&pc.st.restarts).clone();
        r.sort();
        assert_eq!(vec![USB, USB, USB, CARD, CARD], r); // every write and the undo restart the device once
        assert!(!Devices::has_backup() && BootGuard::load().is_none());
    }

    /// 2.1.1-test7: one device that refuses does not stop the others; it stays in the backup with the marker, and the
    /// next try finishes the job.
    #[test]
    fn one_failing_device_does_not_stop_the_undo() {
        let pc = Pc::new();
        for p in [CARD, USB] {
            assert_eq!(None, Devices::write(Some(&dev(p)), &pin(14)));
        }
        *crate::base::hooks::lock(&pc.st.denied) = vec![pol(CARD)];
        let e = Devices::revert_all().unwrap();
        assert!(e.contains("Card") && e.contains("denied") && !e.contains("USB"), "{}", e);
        assert!(pc.assign(CARD).is_some() && pc.assign(USB).is_none());
        assert!(Devices::has_backup() && BootGuard::load().unwrap().pending);
        crate::base::hooks::lock(&pc.st.denied).clear();
        assert_eq!(None, Devices::revert_all());
        assert!(pc.assign(CARD).is_none() && !Devices::has_backup() && BootGuard::load().is_none());
    }

    /// 2.1.1-test7: a device Windows no longer knows (the card was replaced and its keys cleaned) is dropped from the
    /// backup; its Enum key is never created again.
    #[test]
    fn a_device_that_is_gone_is_dropped_from_the_backup() {
        let pc = Pc::new();
        for p in [CARD, USB] {
            assert_eq!(None, Devices::write(Some(&dev(p)), &pin(14)));
        }
        let gone = format!("hklm|{}{}", ENUM_ROOT, CARD).to_lowercase();
        crate::base::hooks::lock(&pc.st.keys).retain(|k| !k.starts_with(&gone));
        crate::base::hooks::lock(&pc.st.values).retain(|k, _| !k.0.starts_with(&gone));
        assert_eq!(None, Devices::revert_all());
        assert!(pc.assign(USB).is_none() && !Devices::has_backup());
        assert!(!pc.st.has_key("HKLM", &format!("{}{}", ENUM_ROOT, CARD)).unwrap());
    }

    /// 2.1.1-test7: a backup that cannot be read, or holds an entry the program does not write, is never "no backup":
    /// nothing is written over it and nothing is deleted.
    #[test]
    fn an_unreadable_device_backup_stops_the_write_and_is_kept() {
        let pc = Pc::new();
        std::fs::write(Devices::backup_path().unwrap(), "{ broken").unwrap();
        assert!(Devices::write(Some(&dev(CARD)), &pin(14)).unwrap().contains(Devices::BACKUP_NAME));
        assert!(Devices::revert_all().unwrap().contains(Devices::BACKUP_NAME));
        assert_eq!("{ broken", std::fs::read_to_string(Devices::backup_path().unwrap()).unwrap());
        assert!(pc.assign(CARD).is_none() && crate::base::hooks::lock(&pc.st.restarts).is_empty());
        // an entry of another program's making
        let j = format!(r#"{{"Devices":{{"{}":{{"DevicePolicy":"s:x"}}}}}}"#, CARD.replace('\\', "\\\\"));
        std::fs::write(Devices::backup_path().unwrap(), &j).unwrap();
        assert!(Devices::write(Some(&dev(USB)), &pin(14)).unwrap().contains("Nothing was written"));
        assert!(Devices::revert_all().is_some()); // said once, the file is kept aside
        assert_eq!(j, std::fs::read_to_string(format!("{}.bad", Devices::backup_path().unwrap().display())).unwrap());
        assert_eq!(None, Devices::revert_all());
    }

    /// 2.1.1-test7: a refused value in the middle, a value that does not stick and an original of a type the backup
    /// cannot hold: the device is as it was.
    #[test]
    fn a_failed_write_puts_the_device_back() {
        let pc = Pc::new();
        pc.st.set("HKLM", &pol(CARD), "AssignmentSetOverride", &IrqValue::Binary(vec![4])).unwrap();
        *crate::base::hooks::lock(&pc.st.denied) = vec![msi(CARD)];
        assert!(Devices::write(Some(&dev(CARD)), &pin(14)).is_some());
        assert_eq!(Some(IrqValue::Binary(vec![4])), pc.assign(CARD));
        crate::base::hooks::lock(&pc.st.denied).clear();
        *crate::base::hooks::lock(&pc.st.drops) = vec!["DevicePolicy".into(), "MessageNumberLimit".into()];
        let w = IrqConfig { msg_limit: 2, ..pin(14) };
        assert!(Devices::write(Some(&dev(CARD)), &w).unwrap().contains("did not stick"));
        assert_eq!(Some(IrqValue::Binary(vec![4])), pc.assign(CARD));
        pc.st.set("HKLM", &pol(USB), "AssignmentSetOverride", &IrqValue::Other(7)).unwrap();
        assert!(Devices::write(Some(&dev(USB)), &pin(14)).unwrap().contains("Nothing was written"));
        assert_eq!(Some(IrqValue::Other(7)), pc.assign(USB));
    }

    /// 2.1.1-test7: the pin of the graphics card that a driver update took away is named, and nothing is written.
    #[test]
    fn a_lost_card_pin_is_only_named() {
        let pc = Pc::new();
        assert_eq!(None, Devices::pin_warning());
        for p in [CARD, USB] {
            assert_eq!(None, Devices::write(Some(&dev(p)), &pin(14)));
        }
        assert_eq!(None, Devices::pin_warning());
        // the driver update wrote the keys anew, for both devices
        for p in [CARD, USB] {
            pc.st.delete("HKLM", &pol(p), "AssignmentSetOverride").unwrap();
        }
        let w = Devices::pin_warning().unwrap();
        assert!(w.contains("Card") && w.contains("14"), "{}", w);
        assert_eq!(vec![("Card".to_string(), 1 << 14, 0)], Devices::lost_card_pins());
        assert_eq!(None, pc.assign(CARD));
        assert_eq!(None, Devices::revert_all());
        assert_eq!(None, Devices::pin_warning());
    }

    /// SecurityTests.DeviceLayoutBackupAcceptsOnlyWhatTheLayoutWrites (the manual device backup part; the IrqAuto
    /// entries belong to the etw area)
    #[test]
    fn device_backup_accepts_only_what_the_program_writes() {
        let pdo = r"PCI\VEN_10DE&DEV_2D04&SUBSYS_00000000&REV_A1\4&2f9a8b1&0&0008";
        assert!(Devices::valid_backup_device(pdo, Some(&vals(&[("DevicePolicy", "d:4"), ("AssignmentSetOverride", "b:04"), ("MSISupported", "")]))));
        assert!(!Devices::valid_backup_device(pdo, Some(&vals(&[("ImagePath", "s:x")]))));
        assert!(!Devices::valid_backup_device(pdo, Some(&vals(&[("DevicePriority", "s:7")]))));
        assert!(!Devices::valid_backup_device(r"ROOT\LEGACY_EVIL\0000", Some(&vals(&[("DevicePolicy", "d:4")]))));
        let mut dropped = Vec::new();
        let j = Devices::import_backup(
            &format!(r#"{{"Devices":{{"{}":{{"DevicePolicy":"d:4"}},"PCI\\A|B":{{"DevicePolicy":"d:4"}}}}}}"#, pdo.replace('\\', "\\\\")),
            None,
            Some(&mut dropped),
        )
        .unwrap()
        .unwrap();
        assert!(j.contains("DevicePolicy"));
        assert_eq!(dropped, vec!["PCI\\A|B".to_string()]);
    }

    /// RoadmapTests.ClosedFlagsRefuseTheirActionsAndOnlyCoreDevicesAndGpuAreOpenByDefault (the Devices part)
    #[test]
    fn closed_flag_refuses_the_device_write() {
        let _g = static_hooks();
        let _b = Settings::scoped_backend(Arc::new(MemorySettingsBackend::new()));
        AppLog::clear();
        Flags::set(Flags::DEVICES_WRITE, false).unwrap();
        let calls = Devices::write_calls();
        let err = Devices::write(Some(&PciDevice { name: "NIC".into(), pdo: r"PCI\VEN_1".into(), ..Default::default() }), &IrqConfig { assign: Some(4), ..Default::default() });
        assert!(err.unwrap().contains("devices-write"));
        assert_eq!(calls + 1, Devices::write_calls());
        assert!(AppLog::tail(500).iter().any(|e| e.sev == Sev::Warn && e.msg.contains("devices-write")));
    }

    #[test]
    fn state_file_dates_round_trip() {
        assert!(instance_rx(r"PCI\VEN_8086&DEV_7AE0\3&11583659&0&A0") && !instance_rx(r"PCI\A\B\C") && !instance_rx(r"PCI\A|B\C"));
        assert!(stor_service("iaStorVD") && stor_service("nvme_x") && !stor_service("nvme-x") && stor_service("disk\n"));
    }
}
