//! NVIDIA driver profiles (the "NVIDIA driver" tool, the Profile Inspector part of Toolbox, 2.1.0).
//!
//! The driver keeps its 3D settings in profiles: the base profile (all games) and one profile per program. They are
//! read and written through NVAPI's DRS calls in nvapi64.dll, the way NVIDIA Profile Inspector does it. Nothing here
//! touches a game process, so it works the same for games under an anti-cheat.
//!
//! Safety (owner's rule: never break the system):
//!  - before the first change of a setting its original state is written to a backup file (state folder), the first
//!    original wins, so "Restore backup" always returns the state before Toolbox touched it;
//!  - only DWORD settings are written; every write is read back, a mismatch puts the touched settings back;
//!  - nothing is written by itself: only on the user's Apply / Import / Restore.
//!
//! The catalog (res/nvidia/settings.json): our sections, names and descriptions; the setting ids and value lists
//! come from NVIDIA Profile Inspector (MIT, Orbmu2k).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The DRS name of the base profile (also the ProfileName of the base profile in a .nip file).
pub const BASE_NAME: &str = "Base Profile";

/// Which profile: the base one or the profile of a program (by its exe name).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Target {
    Base,
    App(String),
}

impl Target {
    /// "base" or the exe name in lower case: the key in the backup and in the UI.
    pub fn key(&self) -> String {
        match self {
            Target::Base => "base".into(),
            Target::App(e) => e.to_lowercase(),
        }
    }
    pub fn from_key(k: &str) -> Target {
        let k = k.trim();
        if k.is_empty() || k.eq_ignore_ascii_case("base") {
            Target::Base
        } else {
            Target::App(k.to_lowercase())
        }
    }
}

/// One setting as the driver holds it in a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    /// The current value (DWORD settings; 0 for other types).
    pub value: u32,
    /// True when the user (or a program) set it; false when it is NVIDIA's predefined value.
    pub user: bool,
    /// NVDRS_SETTING_TYPE: 0 = DWORD, 1 = binary, 2/3 = string. The combos edit DWORD settings; the other types
    /// are written by a .nip import and put back by Restore backup.
    pub kind: u32,
    /// The value of a binary setting (its bytes) or a string setting (UTF-16LE, no terminator); empty for DWORD.
    pub raw: Vec<u8>,
    /// NVDRS_SETTING_LOCATION of the value: 0 this profile, 1 the global profile, 2 the base profile, 3 the driver default.
    pub location: u32,
}

impl Item {
    /// The value lives in this profile (not inherited from the global profile or the driver).
    pub fn here(&self) -> bool {
        self.location == 0
    }
}

/// A setting value of any type the driver keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Val {
    Dword(u32),
    Bin(Vec<u8>),
    /// (2 = ANSI string, 3 = wide string, as NVDRS_SETTING_TYPE), the text
    Str(u32, String),
}

impl Val {
    pub fn of(i: &Item) -> Val {
        match i.kind {
            0 => Val::Dword(i.value),
            1 => Val::Bin(i.raw.clone()),
            k => Val::Str(k, utf16le(&i.raw)),
        }
    }
    pub fn op(&self) -> Op {
        match self {
            Val::Dword(v) => Op::Set(*v),
            Val::Bin(b) => Op::SetRaw(1, b.clone()),
            Val::Str(k, t) => Op::SetRaw(*k, t.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()),
        }
    }
}

pub fn utf16le(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&u)
}

/// The label of any value: the catalog's name of a DWORD value, the text of a string, the bytes of a binary value.
pub fn val_label(id: u32, v: &Val, ru: bool) -> String {
    match v {
        Val::Dword(x) => value_label(id, *x, ru),
        Val::Str(_, t) => format!("\"{}\"", t),
        Val::Bin(b) => {
            let h: String = b.iter().take(16).map(|x| format!("{:02X}", x)).collect::<Vec<_>>().join(" ");
            if b.len() > 16 { format!("{} \u{2026} ({} B)", h, b.len()) } else { h }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProfileRead {
    /// False when the program has no profile of its own yet (it is created on the first write).
    pub exists: bool,
    pub name: String,
    pub items: Vec<Item>,
}

/// One change of a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Set(u32),
    /// A binary (kind 1) or string (kind 2/3, UTF-16LE bytes) value.
    SetRaw(u32, Vec<u8>),
    /// Remove the user's value (the setting comes from the base profile / the driver again).
    Delete,
    /// Back to NVIDIA's predefined value of this profile.
    RestoreDefault,
}

/// The driver calls behind the logic, so the logic can be tested with a fake.
pub trait Backend: Send {
    fn read(&mut self, t: &Target) -> Result<ProfileRead, String>;
    /// Applies the changes in one session and saves; creates the program's profile when it is missing.
    /// Returns the ids the driver does not know (NVAPI_SETTING_NOT_FOUND on a write): skipped, the rest is saved.
    fn write(&mut self, t: &Target, ch: &[(u32, Op)]) -> Result<Vec<u32>, String>;
    /// The driver version text ("591.44"), empty when unknown.
    fn driver(&mut self) -> String {
        String::new()
    }
    /// Every setting id this driver knows (NvAPI_DRS_EnumAvailableSettingIds); None when it cannot say.
    fn known_ids(&mut self) -> Option<Vec<u32>> {
        None
    }
}

static BACKEND: Mutex<Option<Box<dyn Backend>>> = Mutex::new(None);

/// Tests: replace the driver with a fake (None = the real driver again).
pub fn set_backend(b: Option<Box<dyn Backend>>) {
    *BACKEND.lock().unwrap_or_else(|e| e.into_inner()) = b;
}

fn with_backend<R>(f: impl FnOnce(&mut dyn Backend) -> R) -> R {
    let mut g = BACKEND.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some(Box::new(real::Nvapi));
    }
    f(g.as_mut().unwrap().as_mut())
}

// ---------------------------------------------------------------------------------------------------- the catalog

#[derive(Clone, Debug, Deserialize)]
pub struct CatValue {
    pub v: u32,
    pub en: String,
    pub ru: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CatSetting {
    pub id: String,
    pub section: String,
    pub level: String,
    pub name_en: String,
    pub name_ru: String,
    pub desc_en: String,
    pub desc_ru: String,
    #[serde(default)]
    pub values: Vec<CatValue>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CatSection {
    pub key: String,
    pub en: String,
    pub ru: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CatHidden {
    pub id: String,
    pub group: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Catalog {
    pub sections: Vec<CatSection>,
    pub settings: Vec<CatSetting>,
    pub hidden: Vec<CatHidden>,
}

impl CatSetting {
    pub fn id_u32(&self) -> u32 {
        parse_hex(&self.id).unwrap_or(0)
    }
}

pub fn parse_hex(s: &str) -> Option<u32> {
    let t = s.trim();
    let h = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?;
    u32::from_str_radix(h, 16).ok()
}

pub fn catalog() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("../../res/nvidia/settings.json")).expect("res/nvidia/settings.json"))
}

fn cat_by_id() -> &'static BTreeMap<u32, usize> {
    static M: OnceLock<BTreeMap<u32, usize>> = OnceLock::new();
    M.get_or_init(|| catalog().settings.iter().enumerate().map(|(i, s)| (s.id_u32(), i)).collect())
}

fn hidden_name(id: u32) -> Option<String> {
    catalog().hidden.iter().find(|h| parse_hex(&h.id) == Some(id)).map(|h| h.name.clone())
}

/// The name of a setting (catalog, then the hidden list, then the hex id).
pub fn setting_name(id: u32, ru: bool) -> String {
    if let Some(&i) = cat_by_id().get(&id) {
        let s = &catalog().settings[i];
        return if ru { s.name_ru.clone() } else { s.name_en.clone() };
    }
    hidden_name(id).unwrap_or_else(|| format!("0x{:08X}", id))
}

/// The label of a value of a setting ("Off", "1"…), or the hex value when the catalog does not name it.
pub fn value_label(id: u32, v: u32, ru: bool) -> String {
    if let Some(&i) = cat_by_id().get(&id) {
        if let Some(x) = catalog().settings[i].values.iter().find(|x| x.v == v) {
            return if ru { x.ru.clone() } else { x.en.clone() };
        }
    }
    format!("0x{:08X}", v)
}

// ---------------------------------------------------------------------------------------------------- the backup

/// What a setting was before Toolbox changed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orig {
    /// Not in the profile (or the program had no profile).
    Absent,
    /// NVIDIA's predefined value.
    Predefined(u32),
    /// A value the user (or another program) had set.
    User(u32),
    /// A binary or string value the user had set: (kind, bytes).
    UserRaw(u32, Vec<u8>),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Backup {
    pub when: String,
    /// target key -> setting id -> original
    pub entries: BTreeMap<String, BTreeMap<u32, Orig>>,
}

impl Backup {
    pub fn count(&self) -> usize {
        self.entries.values().map(|m| m.len()).sum()
    }
}

pub const BACKUP_NAME: &str = "nvidia-backup.json";
static BACKUP_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Tests: where the backup file lives (None = the state folder).
pub fn set_backup_dir(p: Option<PathBuf>) {
    *BACKUP_DIR.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

fn backup_path() -> Result<PathBuf, String> {
    if let Some(p) = BACKUP_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(p.join(BACKUP_NAME));
    }
    Ok(crate::base::state_dir::store_dir()?.join(BACKUP_NAME))
}

/// The backup for the window (its count and date); an unreadable one shows as none. Nothing is written on this.
pub fn load_backup() -> Backup {
    try_load_backup().unwrap_or_default()
}

/// Err: the file is there and cannot be read: it holds the only originals, so nothing is written to the driver then.
fn try_load_backup() -> Result<Backup, String> {
    let p = backup_path()?;
    if !p.is_file() {
        return Ok(Backup::default());
    }
    let bad = |e: String| crate::system::util::unreadable(BACKUP_NAME, &e);
    serde_json::from_str(&std::fs::read_to_string(&p).map_err(|e| bad(e.to_string()))?).map_err(|e| bad(e.to_string()))
}

fn save_backup(b: &Backup) -> Result<(), String> {
    let p = backup_path()?;
    if b.count() == 0 {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(b).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn orig_of(r: &ProfileRead, id: u32) -> Orig {
    match r.items.iter().find(|i| i.id == id && i.here()) {
        None => Orig::Absent,
        Some(i) if i.user && i.kind != 0 => Orig::UserRaw(i.kind, i.raw.clone()),
        Some(i) if i.user => Orig::User(i.value),
        Some(i) => Orig::Predefined(i.value),
    }
}

fn op_back(o: &Orig) -> Op {
    match o {
        Orig::Absent => Op::Delete,
        Orig::Predefined(_) => Op::RestoreDefault,
        Orig::User(v) => Op::Set(*v),
        Orig::UserRaw(k, b) => Op::SetRaw(*k, b.clone()),
    }
}

// ---------------------------------------------------------------------------------------------------- the logic

pub fn read(t: &Target) -> Result<ProfileRead, String> {
    with_backend(|b| b.read(t))
}

pub fn driver_version() -> String {
    with_backend(|b| b.driver())
}

pub fn known_ids() -> Option<Vec<u32>> {
    with_backend(|b| b.known_ids())
}

/// What a write did: how many settings were written, and the ids this driver does not know (left out).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub written: usize,
    pub unknown: Vec<u32>,
}

/// Writes changes to one profile: the originals go to the backup first, then the write, then a read-back. A setting
/// that did not take the value is put back and reported; a setting this driver does not know is left out and named.
pub fn apply(t: &Target, changes: &[(u32, Op)], now: &str) -> Result<Applied, String> {
    if changes.is_empty() {
        return Ok(Applied::default());
    }
    with_backend(|b| {
        let before = b.read(t)?;
        let mut bk = try_load_backup()?;
        if bk.count() == 0 {
            bk.when = now.to_string();
        }
        {
            let e = bk.entries.entry(t.key()).or_default();
            for (id, _) in changes {
                e.entry(*id).or_insert_with(|| orig_of(&before, *id));
            }
        }
        save_backup(&bk)?;
        let unknown = b.write(t, changes)?;
        if !unknown.is_empty() {
            // nothing was written for them: they leave the backup again (only if this call put them there)
            let mut bk = try_load_backup()?;
            if let Some(e) = bk.entries.get_mut(&t.key()) {
                for id in &unknown {
                    if e.get(id) == Some(&orig_of(&before, *id)) && before.items.iter().all(|i| i.id != *id) {
                        e.remove(id);
                    }
                }
                if e.is_empty() {
                    bk.entries.remove(&t.key());
                }
            }
            save_backup(&bk)?;
        }
        let after = b.read(t)?;
        let bad: Vec<u32> = changes
            .iter()
            .filter(|(id, _)| !unknown.contains(id))
            .filter(|(id, op)| match op {
                Op::Set(v) => !after.items.iter().any(|i| i.id == *id && i.here() && i.kind == 0 && i.value == *v),
                Op::SetRaw(k, b) => !after.items.iter().any(|i| i.id == *id && i.here() && i.kind == *k && i.raw == *b),
                _ => false,
            })
            .map(|(id, _)| *id)
            .collect();
        if !bad.is_empty() {
            let back: Vec<(u32, Op)> = bad.iter().map(|id| (*id, op_back(&orig_of(&before, *id)))).collect();
            let _ = b.write(t, &back);
            return Err(crate::lf!("The driver did not keep {0} of the values; they were put back", bad.len()));
        }
        Ok(Applied { written: changes.len() - unknown.len(), unknown })
    })
}

/// Puts every setting in the backup back to its original state; the backup is removed when all went back.
pub fn restore() -> Result<usize, String> {
    let bk = try_load_backup()?;
    if bk.count() == 0 {
        return Ok(0);
    }
    let mut left = bk.clone();
    let mut done = 0;
    let mut errors = Vec::new();
    with_backend(|b| {
        for (k, m) in &bk.entries {
            let t = Target::from_key(k);
            let ch: Vec<(u32, Op)> = m.iter().map(|(id, o)| (*id, op_back(o))).collect();
            match b.write(&t, &ch) {
                Ok(_) => {
                    done += ch.len();
                    left.entries.remove(k);
                }
                Err(e) => errors.push(e),
            }
        }
    });
    save_backup(&left)?;
    if errors.is_empty() {
        Ok(done)
    } else {
        Err(errors.join("; "))
    }
}

// ---------------------------------------------------------------------------------------------------- .nip files

/// One profile of a .nip file (NVIDIA Profile Inspector's export format).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NipProfile {
    pub name: String,
    pub exes: Vec<String>,
    /// (setting id, value, value type as written in the file: "Dword", "String", …)
    pub settings: Vec<(u32, String, String)>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The text of a .nip file: UTF-16 with a BOM (Inspector writes UTF-16) or UTF-8.
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(b).into_owned()
}

/// Every `<tag>…</tag>` block inside `s`, in order (no nesting of the same tag in this format).
fn blocks<'a>(s: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{}>", tag), format!("</{}>", tag));
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(a) = rest.find(&open) {
        let after = &rest[a + open.len()..];
        let Some(b) = after.find(&close) else { break };
        out.push(&after[..b]);
        rest = &after[b + close.len()..];
    }
    out
}

fn field(s: &str, tag: &str) -> String {
    blocks(s, tag).first().map(|x| xml_unescape(x.trim())).unwrap_or_default()
}

pub fn parse_nip(text: &str) -> Result<Vec<NipProfile>, String> {
    if !text.contains("<Profile>") {
        return Err("This is not a profile file of NVIDIA Profile Inspector".into());
    }
    let mut out = Vec::new();
    for p in blocks(text, "Profile") {
        let mut np = NipProfile { name: field(p, "ProfileName"), ..Default::default() };
        for ex in blocks(p, "Executeables") {
            for s in blocks(ex, "string") {
                let e = xml_unescape(s.trim());
                if !e.is_empty() {
                    np.exes.push(e);
                }
            }
        }
        for ps in blocks(p, "ProfileSetting") {
            let id: u32 = field(ps, "SettingID").parse().map_err(|_| "A setting has no valid SettingID".to_string())?;
            let ty = field(ps, "ValueType");
            np.settings.push((id, field(ps, "SettingValue"), if ty.is_empty() { "Dword".into() } else { ty }));
        }
        out.push(np);
    }
    Ok(out)
}

/// The .nip text of profiles (UTF-8 here; `nip_bytes` gives the file as Inspector writes it).
pub fn write_nip(profiles: &[NipProfile]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n<ArrayOfProfile>\r\n");
    for p in profiles {
        s += "  <Profile>\r\n";
        s += &format!("    <ProfileName>{}</ProfileName>\r\n", xml_escape(&p.name));
        if p.exes.is_empty() {
            s += "    <Executeables />\r\n";
        } else {
            s += "    <Executeables>\r\n";
            for e in &p.exes {
                s += &format!("      <string>{}</string>\r\n", xml_escape(e));
            }
            s += "    </Executeables>\r\n";
        }
        s += "    <Settings>\r\n";
        for (id, v, ty) in &p.settings {
            s += "      <ProfileSetting>\r\n";
            s += &format!("        <SettingNameInfo>{}</SettingNameInfo>\r\n", xml_escape(&setting_name(*id, false)));
            s += &format!("        <SettingID>{}</SettingID>\r\n", id);
            s += &format!("        <SettingValue>{}</SettingValue>\r\n", xml_escape(v));
            s += &format!("        <ValueType>{}</ValueType>\r\n", ty);
            s += "      </ProfileSetting>\r\n";
        }
        s += "    </Settings>\r\n  </Profile>\r\n";
    }
    s += "</ArrayOfProfile>\r\n";
    s
}

/// UTF-16 LE with a BOM, as Inspector writes and reads it.
pub fn nip_bytes(text: &str) -> Vec<u8> {
    let mut b = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// Which of our profiles a .nip profile goes to.
/// A profile without programs (any name, or none, as hand-made files have) goes to the base profile.
pub fn nip_target(p: &NipProfile) -> Option<Target> {
    match p.exes.first() {
        Some(e) => Some(Target::App(e.to_lowercase())),
        None => Some(Target::Base),
    }
}

/// One line of an import preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportLine {
    pub target: Target,
    pub id: u32,
    pub known: bool,
    pub now: Option<Val>,
    pub new: Val,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPlan {
    pub profiles: usize,
    pub lines: Vec<ImportLine>,
    /// Settings with a value type that cannot be written (QWORD, or a value that does not parse): left out, counted here.
    pub skipped: usize,
    /// Their ids, to name them in the preview.
    pub skipped_ids: Vec<u32>,
    /// Names of profiles without programs that go to the base profile ("" for a profile without a name).
    pub to_base: Vec<String>,
}

impl ImportPlan {
    pub fn unknown(&self) -> usize {
        self.lines.iter().filter(|l| !l.known).count()
    }
    pub fn changes(&self) -> usize {
        self.lines.iter().filter(|l| l.now.as_ref() != Some(&l.new)).count()
    }
}

pub fn import_plan(text: &str) -> Result<ImportPlan, String> {
    let profiles = parse_nip(text)?;
    let mut plan = ImportPlan { profiles: profiles.len(), ..Default::default() };
    let mut reads: BTreeMap<Target, ProfileRead> = BTreeMap::new();
    for p in &profiles {
        let Some(t) = nip_target(p) else {
            plan.skipped += p.settings.len();
            continue;
        };
        if t == Target::Base && !p.name.eq_ignore_ascii_case(BASE_NAME) {
            plan.to_base.push(p.name.clone());
        }
        if !reads.contains_key(&t) {
            reads.insert(t.clone(), read(&t)?);
        }
        let r = &reads[&t];
        for (id, v, ty) in &p.settings {
            let val = match ty.to_ascii_lowercase().as_str() {
                "dword" => v.trim().parse::<u32>().ok().map(Val::Dword),
                "binary" => {
                    use base64::Engine;
                    base64::engine::general_purpose::STANDARD.decode(v.trim()).ok().filter(|b| b.len() <= 4096).map(Val::Bin)
                }
                "string" => (v.encode_utf16().count() < 2048).then(|| Val::Str(3, v.clone())),
                "ansistring" => (v.len() < 2048).then(|| Val::Str(2, v.clone())),
                _ => None,
            };
            let Some(val) = val else {
                plan.skipped += 1;
                plan.skipped_ids.push(*id);
                continue;
            };
            let now = r.items.iter().find(|i| i.id == *id && i.here()).map(Val::of);
            plan.lines.push(ImportLine { target: t.clone(), id: *id, known: cat_by_id().contains_key(id), now, new: val });
        }
    }
    Ok(plan)
}

pub fn import_apply(plan: &ImportPlan, now: &str) -> Result<Applied, String> {
    // one change per setting and profile (the last one in the file wins, as when Inspector imports it)
    let mut by: BTreeMap<Target, BTreeMap<u32, Val>> = BTreeMap::new();
    for l in &plan.lines {
        by.entry(l.target.clone()).or_default().insert(l.id, l.new.clone());
    }
    let by: BTreeMap<Target, Vec<(u32, Op)>> = by
        .into_iter()
        .map(|(t, m)| {
            let now: BTreeMap<u32, Option<Val>> = plan.lines.iter().filter(|l| l.target == t).map(|l| (l.id, l.now.clone())).collect();
            let ch = m.into_iter().filter(|(id, v)| now.get(id).cloned().flatten().as_ref() != Some(v)).map(|(id, v)| (id, v.op())).collect();
            (t, ch)
        })
        .collect();
    let mut all = Applied::default();
    for (t, ch) in by {
        let a = apply(&t, &ch, now)?;
        all.written += a.written;
        all.unknown.extend(a.unknown);
    }
    Ok(all)
}

/// The .nip profile of what a profile holds now (every DWORD setting the user set; with `all`, the predefined too).
pub fn export_profile(t: &Target, all: bool) -> Result<NipProfile, String> {
    let r = read(t)?;
    let (name, exes) = match t {
        Target::Base => (BASE_NAME.to_string(), Vec::new()),
        Target::App(e) => (if r.name.is_empty() { e.clone() } else { r.name.clone() }, vec![e.clone()]),
    };
    let settings = r
        .items
        .iter()
        .filter(|i| i.here() && (all || i.user))
        .filter_map(|i| match i.kind {
            0 => Some((i.id, i.value.to_string(), "Dword".to_string())),
            1 => {
                use base64::Engine;
                Some((i.id, base64::engine::general_purpose::STANDARD.encode(&i.raw), "Binary".to_string()))
            }
            2 => Some((i.id, utf16le(&i.raw), "AnsiString".to_string())),
            3 => Some((i.id, utf16le(&i.raw), "String".to_string())),
            _ => None,
        })
        .collect();
    Ok(NipProfile { name, exes, settings })
}

pub fn nip_files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.to_lowercase().ends_with(".nip").then_some(n)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

// ---------------------------------------------------------------------------------------------------- the state

/// The tool's state for the UI: every catalog setting with its value in the profile, the extra settings of the profile.
pub fn state_json(t: &Target, ru: bool) -> Value {
    let cat = catalog();
    let r = match read(t) {
        Ok(r) => r,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let by: BTreeMap<u32, &Item> = r.items.iter().filter(|i| i.here()).map(|i| (i.id, i)).collect();
    let inh: BTreeMap<u32, &Item> = r.items.iter().filter(|i| !i.here()).map(|i| (i.id, i)).collect();
    let known: Option<std::collections::BTreeSet<u32>> = known_ids().map(|v| v.into_iter().collect());
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let settings: Vec<Value> = cat
        .settings
        .iter()
        .map(|s| {
            *counts.entry(s.section.clone()).or_default() += 1;
            let id = s.id_u32();
            let cur = by.get(&id);
            json!({
                "id": format!("0x{:08X}", id), "section": s.section, "level": s.level,
                "name": if ru { &s.name_ru } else { &s.name_en }, "inspector": s.name_en,
                "desc": if ru { &s.desc_ru } else { &s.desc_en },
                "values": s.values.iter().map(|v| json!({"v": v.v, "label": if ru { &v.ru } else { &v.en }})).collect::<Vec<_>>(),
                "set": cur.is_some(), "user": cur.map(|c| c.user).unwrap_or(false),
                // 2.1.0-test7: the driver's own list (EnumAvailableSettingIds) leaves out settings it still keeps (for
                // example Ultra Low Latency - CPL State), so it only informs; nothing is locked by it. A setting the
                // driver really does not know is found at Apply (NVAPI_SETTING_NOT_FOUND) and named then.
                "listed": known.as_ref().map(|k| k.contains(&id)).unwrap_or(true) || cur.is_some(),
                "editable": cur.map(|c| c.kind == 0).unwrap_or(true),
                "value": cur.map(|c| c.value), "label": cur.map(|c| value_label(id, c.value, ru)),
                "inherited": inh.get(&id).map(|c| val_label(id, &Val::of(c), ru)),
                "from": inh.get(&id).map(|c| match c.location { 1 | 2 => "global", _ => "driver" }),
            })
        })
        .collect();
    let extra: Vec<Value> = r
        .items
        .iter()
        .filter(|i| i.here() && !cat_by_id().contains_key(&i.id))
        .map(|i| json!({"id": format!("0x{:08X}", i.id), "name": setting_name(i.id, ru), "value": format!("0x{:08X}", i.value), "user": i.user, "kind": i.kind}))
        .collect();
    let bk = load_backup();
    json!({
        "ok": true,
        "target": t.key(),
        "exists": r.exists,
        "profile": r.name,
        "sections": cat.sections.iter().filter(|s| s.key != "hidden").map(|s| json!({"key": s.key, "name": if ru { &s.ru } else { &s.en }, "count": counts.get(&s.key).copied().unwrap_or(0)})).collect::<Vec<_>>(),
        "settings": settings,
        "extra": extra,
        "hidden_total": cat.hidden.len(),
        "backup_count": bk.count(),
        "backup_when": bk.when,
    })
}

// ---------------------------------------------------------------------------------------------------- the driver

/// NVAPI DRS through nvapi64.dll (Windows; elsewhere every call says the driver is missing).
mod real {
    use super::*;

    pub struct Nvapi;

    #[cfg(not(windows))]
    impl Backend for Nvapi {
        fn read(&mut self, _t: &Target) -> Result<ProfileRead, String> {
            Err("No NVIDIA driver was found".into())
        }
        fn write(&mut self, _t: &Target, _ch: &[(u32, Op)]) -> Result<Vec<u32>, String> {
            Err("No NVIDIA driver was found".into())
        }
    }

    #[cfg(windows)]
    impl Backend for Nvapi {
        fn read(&mut self, t: &Target) -> Result<ProfileRead, String> {
            win::read(t)
        }
        fn write(&mut self, t: &Target, ch: &[(u32, Op)]) -> Result<Vec<u32>, String> {
            win::write(t, ch)
        }
        fn driver(&mut self) -> String {
            win::driver().unwrap_or_default()
        }
        fn known_ids(&mut self) -> Option<Vec<u32>> {
            win::known_ids()
        }
    }

    #[cfg(windows)]
    #[allow(unused_unsafe)]
    mod win {
        use super::super::*;
        use std::ffi::c_void;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        // nvapi_interface.h
        const ID_INIT: u32 = 0x0150_E828;
        const ID_DRIVER: u32 = 0x2926_AAAD;
        const ID_CREATE: u32 = 0x0694_D52E;
        const ID_DESTROY: u32 = 0xDAD9_CFF8;
        const ID_LOAD: u32 = 0x375D_BD6B;
        const ID_SAVE: u32 = 0xFCBC_7E14;
        const ID_BASE: u32 = 0xDA84_66A0;
        const ID_FIND_APP: u32 = 0xEEE5_66B2;
        const ID_FIND_PROFILE: u32 = 0x7E4A_9A0B;
        const ID_CREATE_PROFILE: u32 = 0xCC17_6068;
        const ID_CREATE_APP: u32 = 0x4347_A9DE;
        const ID_PROFILE_INFO: u32 = 0x61CD_6FD6;
        const ID_ENUM: u32 = 0xAE30_39DA;
        const ID_SET: u32 = 0x577D_D202;
        // NVIDIA Profile Inspector's entry points (NvapiDrsWrapper.cs): the driver's own variants of Set/Get/Enum/Delete/
        // Restore, which also take the settings the public NVAPI does not expose; the public ids are the fallback.
        const ID_SET_X: u32 = 0x8A2C_F5F5;          // (session, profile, setting*, 0, 0)
        const ID_GET_X: u32 = 0xEA99_498D;          // (session, profile, id, setting*, u32*)
        const ID_GET: u32 = 0x73BF_8338;
        const ID_ENUM_X: u32 = 0xCFD6_983E;
        const ID_DELETE_X: u32 = 0xD20D_29DF;
        const ID_RESTORE_DEFAULT_X: u32 = 0x7DD5_B261;
        const ID_AVAILABLE_IDS_X: u32 = 0xE5DE_48E5;
        const ID_GLOBAL: u32 = 0x617B_FF9F;         // GetCurrentGlobalProfile: the profile the driver applies to all programs
        const ID_DELETE: u32 = 0xE4A2_6362;
        const ID_RESTORE_DEFAULT: u32 = 0x53F0_381E;
        const ID_AVAILABLE_IDS: u32 = 0xF020_614A;

        // nvapi_lite_common.h
        const NVAPI_OK: i32 = 0;
        const NVAPI_NVIDIA_DEVICE_NOT_FOUND: i32 = -6;
        const NVAPI_INVALID_USER_PRIVILEGE: i32 = -137;
        const NVAPI_SETTING_NOT_FOUND: i32 = -160;
        const NVAPI_PROFILE_NOT_FOUND: i32 = -163;
        const NVAPI_EXECUTABLE_NOT_FOUND: i32 = -166;

        // nvapi.h: NvAPI_UnicodeString = NvU16[2048]; NVDRS_BINARY_SETTING = 4 + 4096 bytes
        const USTR: usize = 4096;
        const SETTING_SIZE: usize = 4 + USTR + 4 * 5 + 4100 + 4100; // NVDRS_SETTING_V1 = 12320
        const SETTING_VER: u32 = SETTING_SIZE as u32 | (1 << 16);
        const OFF_ID: usize = 4 + USTR;
        const OFF_TYPE: usize = OFF_ID + 4;
        const OFF_LOCATION: usize = OFF_ID + 8;
        const OFF_CUR_PREDEF: usize = OFF_ID + 12;
        const OFF_PREDEF_VALID: usize = OFF_ID + 16;
        const OFF_PREDEF: usize = OFF_ID + 20;
        const OFF_CURRENT: usize = OFF_ID + 20 + 4100;
        const APP_SIZE: usize = 8 + 3 * USTR; // NVDRS_APPLICATION_V1 = 12296
        const APP_VER: u32 = APP_SIZE as u32 | (1 << 16);
        const PROFILE_SIZE: usize = 4 + USTR + 16; // NVDRS_PROFILE_V1 = 4116
        const PROFILE_VER: u32 = PROFILE_SIZE as u32 | (1 << 16);
        const OFF_NUM_SETTINGS: usize = 4 + USTR + 12;

        type QueryFn = unsafe extern "C" fn(u32) -> *mut c_void;
        type F0 = unsafe extern "C" fn() -> i32;
        type FPtr = unsafe extern "C" fn(*mut c_void) -> i32;
        type FH = unsafe extern "C" fn(isize) -> i32;
        type FHPtr = unsafe extern "C" fn(isize, *mut c_void) -> i32;
        type FHPtrPtr = unsafe extern "C" fn(isize, *mut c_void, *mut c_void) -> i32;
        type FHStrPtrPtr = unsafe extern "C" fn(isize, *const u16, *mut c_void, *mut c_void) -> i32;
        type FHStrPtr = unsafe extern "C" fn(isize, *const u16, *mut c_void) -> i32;
        type FHHPtr = unsafe extern "C" fn(isize, isize, *mut c_void) -> i32;
        type FHHId = unsafe extern "C" fn(isize, isize, u32) -> i32;
        type FEnum = unsafe extern "C" fn(isize, isize, u32, *mut u32, *mut c_void) -> i32;
        type FSetX = unsafe extern "C" fn(isize, isize, *mut c_void, u32, u32) -> i32;
        type FGetX = unsafe extern "C" fn(isize, isize, u32, *mut c_void, *mut u32) -> i32;
        type FDriver = unsafe extern "C" fn(*mut u32, *mut u8) -> i32;

        fn q(id: u32) -> Result<usize, String> {
            static QUERY: OnceLock<usize> = OnceLock::new();
            let qf = match QUERY.get() {
                Some(&p) => p,
                None => {
                    let name = crate::native::win::wide("nvapi64.dll");
                    // SAFETY: a NUL-terminated wide string.
                    let lib = unsafe { LoadLibraryW(name.as_ptr()) };
                    if lib.is_null() {
                        return Err("No NVIDIA driver was found".into());
                    }
                    // SAFETY: lib is a loaded module; the name is NUL-terminated.
                    let p = unsafe { GetProcAddress(lib, b"nvapi_QueryInterface\0".as_ptr()) }.ok_or("The NVIDIA driver has no NVAPI")?;
                    let _ = QUERY.set(p as usize);
                    p as usize
                }
            };
            // SAFETY: qf is nvapi_QueryInterface.
            let p = unsafe { std::mem::transmute::<usize, QueryFn>(qf)(id) };
            if p.is_null() {
                return Err(format!("The driver does not offer the call 0x{:08X}", id));
            }
            Ok(p as usize)
        }

        macro_rules! f {
            ($t:ty, $id:expr) => {{
                let p = q($id)?;
                // SAFETY: the id asked for has this signature (nvapi.h).
                unsafe { std::mem::transmute::<usize, $t>(p) }
            }};
            ($t:ty, $id:expr, $fallback:expr) => {{
                let p = q($id).or_else(|_| q($fallback))?;
                // SAFETY: both ids have this signature (Inspector calls the public one with the same arguments).
                unsafe { std::mem::transmute::<usize, $t>(p) }
            }};
        }

        fn st(rc: i32, what: &str) -> Result<(), String> {
            match rc {
                NVAPI_OK => Ok(()),
                NVAPI_NVIDIA_DEVICE_NOT_FOUND => Err("No NVIDIA graphics card was found".into()),
                NVAPI_INVALID_USER_PRIVILEGE => Err("The driver needs administrator rights for this".into()),
                _ => Err(crate::lf!("{0} failed (NVAPI {1})", crate::base::l::L::t(what).to_string(), rc)),
            }
        }

        fn ustr(s: &str) -> Vec<u16> {
            let mut v: Vec<u16> = s.encode_utf16().take(2047).collect();
            v.resize(2048, 0);
            v
        }

        fn rd32(b: &[u8], o: usize) -> u32 {
            u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
        }

        fn ustr_at(b: &[u8], o: usize) -> String {
            let u: Vec<u16> = b[o..o + USTR].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            String::from_utf16_lossy(&u)
        }

        /// A loaded DRS session, destroyed on drop.
        struct Session(isize);

        impl Session {
            fn open() -> Result<Session, String> {
                // SAFETY: NvAPI_Initialize takes no arguments; repeated calls are allowed.
                st(unsafe { f!(F0, ID_INIT)() }, "NVAPI start")?;
                let mut h: isize = 0;
                // SAFETY: an out pointer to a session handle.
                st(unsafe { f!(FPtr, ID_CREATE)(&mut h as *mut isize as *mut c_void) }, "Opening the driver settings")?;
                let s = Session(h);
                // SAFETY: a valid session.
                st(unsafe { f!(FH, ID_LOAD)(h) }, "Loading the driver settings")?;
                Ok(s)
            }

            /// The profile handle and its name; None when the program has no profile.
            fn profile(&self, t: &Target) -> Result<Option<(isize, String)>, String> {
                let mut p: isize = 0;
                match t {
                    Target::Base => {
                        // SAFETY: an out pointer to a profile handle. The current global profile, as Inspector and the NVIDIA
                        // panel use it; the base profile only when the driver cannot name the current one.
                        let rc = unsafe { f!(FHPtr, ID_GLOBAL, ID_BASE)(self.0, &mut p as *mut isize as *mut c_void) };
                        if rc != NVAPI_OK || p == 0 {
                            st(unsafe { f!(FHPtr, ID_BASE)(self.0, &mut p as *mut isize as *mut c_void) }, "Reading the base profile")?;
                        }
                    }
                    Target::App(exe) => {
                        let name = ustr(exe);
                        let mut app = vec![0u8; APP_SIZE];
                        app[..4].copy_from_slice(&APP_VER.to_le_bytes());
                        // SAFETY: a 2048-char name, an out handle, a version-stamped NVDRS_APPLICATION_V1 buffer.
                        let rc = unsafe { f!(FHStrPtrPtr, ID_FIND_APP)(self.0, name.as_ptr(), &mut p as *mut isize as *mut c_void, app.as_mut_ptr() as *mut c_void) };
                        if rc == NVAPI_EXECUTABLE_NOT_FOUND || rc == NVAPI_PROFILE_NOT_FOUND {
                            return Ok(None);
                        }
                        st(rc, "Finding the program's profile")?;
                    }
                }
                let mut info = vec![0u8; PROFILE_SIZE];
                info[..4].copy_from_slice(&PROFILE_VER.to_le_bytes());
                // SAFETY: a version-stamped NVDRS_PROFILE_V1 buffer.
                st(unsafe { f!(FHHPtr, ID_PROFILE_INFO)(self.0, p, info.as_mut_ptr() as *mut c_void) }, "Reading the profile")?;
                Ok(Some((p, ustr_at(&info, 4))))
            }

            fn settings(&self, p: isize) -> Result<Vec<Item>, String> {
                let mut info = vec![0u8; PROFILE_SIZE];
                info[..4].copy_from_slice(&PROFILE_VER.to_le_bytes());
                // SAFETY: as above.
                st(unsafe { f!(FHHPtr, ID_PROFILE_INFO)(self.0, p, info.as_mut_ptr() as *mut c_void) }, "Reading the profile")?;
                let n = rd32(&info, OFF_NUM_SETTINGS) as usize;
                if n == 0 {
                    return Ok(Vec::new());
                }
                let mut buf = vec![0u8; n * SETTING_SIZE];
                for i in 0..n {
                    let b = &mut buf[i * SETTING_SIZE..(i + 1) * SETTING_SIZE];
                    b[..4].copy_from_slice(&SETTING_VER.to_le_bytes());
                    // binary values are returned only into a buffer whose valueLength says its size
                    b[OFF_PREDEF..OFF_PREDEF + 4].copy_from_slice(&4096u32.to_le_bytes());
                    b[OFF_CURRENT..OFF_CURRENT + 4].copy_from_slice(&4096u32.to_le_bytes());
                }
                let mut count = n as u32;
                // SAFETY: count version-stamped NVDRS_SETTING_V1 structs.
                let rc = unsafe { f!(FEnum, ID_ENUM_X, ID_ENUM)(self.0, p, 0, &mut count, buf.as_mut_ptr() as *mut c_void) };
                if rc != NVAPI_OK && rc != -7 {
                    st(rc, "Reading the settings")?;
                }
                let mut out = Vec::new();
                for i in 0..(count as usize).min(n) {
                    out.push(parse_setting(&buf[i * SETTING_SIZE..(i + 1) * SETTING_SIZE]));
                }
                Ok(out)
            }

            /// One setting as the driver resolves it for this profile (Inspector's ReadSetting): its own value, or the
            /// one inherited from the global profile or the driver default (location says which); None = not known.
            fn get(&self, p: isize, id: u32) -> Option<Item> {
                let mut buf = vec![0u8; SETTING_SIZE];
                buf[..4].copy_from_slice(&SETTING_VER.to_le_bytes());
                buf[OFF_PREDEF..OFF_PREDEF + 4].copy_from_slice(&4096u32.to_le_bytes());
                buf[OFF_CURRENT..OFF_CURRENT + 4].copy_from_slice(&4096u32.to_le_bytes());
                let mut x: u32 = 0;
                let fget = (|| -> Result<FGetX, String> { Ok(f!(FGetX, ID_GET_X, ID_GET)) })().ok()?;
                // SAFETY: a version-stamped NVDRS_SETTING_V1 and the extra out DWORD Inspector passes.
                let rc = unsafe { fget(self.0, p, id, buf.as_mut_ptr() as *mut c_void, &mut x) };
                (rc == NVAPI_OK).then(|| parse_setting(&buf))
            }
        }

        /// A NVDRS_SETTING_V1 buffer read the way Inspector reads it: NVIDIA's predefined value when it is the current
        /// one (isCurrentPredefined and isPredefinedValid), otherwise the current value.
        fn parse_setting(s: &[u8]) -> Item {
            {
                {
                    let kind = rd32(s, OFF_TYPE);
                    let predefined = rd32(s, OFF_CUR_PREDEF) == 1 && rd32(s, OFF_PREDEF_VALID) == 1;
                    let at = if predefined { OFF_PREDEF } else { OFF_CURRENT };
                    let raw = match kind {
                        1 => {
                            let len = (rd32(s, at) as usize).min(4096);
                            s[at + 4..at + 4 + len].to_vec()
                        }
                        2 | 3 => {
                            let b = &s[at..at + USTR];
                            let n = b.chunks_exact(2).position(|c| c == [0, 0]).unwrap_or(USTR / 2);
                            b[..n * 2].to_vec()
                        }
                        _ => Vec::new(),
                    };
                    Item { id: rd32(s, OFF_ID), value: if kind == 0 { rd32(s, at) } else { 0 }, user: rd32(s, OFF_CUR_PREDEF) == 0, kind, raw, location: rd32(s, OFF_LOCATION) }
                }
            }
        }

        impl Session {

            /// The program's profile, created when missing (named after the exe, like Inspector does).
            fn profile_for_write(&self, t: &Target) -> Result<isize, String> {
                if let Some((p, _)) = self.profile(t)? {
                    return Ok(p);
                }
                let Target::App(exe) = t else { return Err("The base profile was not found".into()) };
                let pname = format!("Domain OS {}", exe);
                let wname = ustr(&pname);
                let mut p: isize = 0;
                // SAFETY: a 2048-char name and an out handle.
                let rc = unsafe { f!(FHStrPtr, ID_FIND_PROFILE)(self.0, wname.as_ptr(), &mut p as *mut isize as *mut c_void) };
                if rc != NVAPI_OK {
                    let mut info = vec![0u8; PROFILE_SIZE];
                    info[..4].copy_from_slice(&PROFILE_VER.to_le_bytes());
                    for (i, u) in wname.iter().enumerate() {
                        info[4 + i * 2..6 + i * 2].copy_from_slice(&u.to_le_bytes());
                    }
                    // SAFETY: a version-stamped NVDRS_PROFILE_V1 with the name; an out handle.
                    st(unsafe { f!(FHPtrPtr, ID_CREATE_PROFILE)(self.0, info.as_mut_ptr() as *mut c_void, &mut p as *mut isize as *mut c_void) }, "Creating the program's profile")?;
                }
                let mut app = vec![0u8; APP_SIZE];
                app[..4].copy_from_slice(&APP_VER.to_le_bytes());
                for (i, u) in ustr(exe).iter().enumerate() {
                    app[8 + i * 2..10 + i * 2].copy_from_slice(&u.to_le_bytes());
                }
                // SAFETY: a version-stamped NVDRS_APPLICATION_V1 with appName.
                st(unsafe { f!(FHHPtr, ID_CREATE_APP)(self.0, p, app.as_mut_ptr() as *mut c_void) }, "Adding the program to its profile")?;
                Ok(p)
            }

            /// Ok(false): this driver does not know the setting (NVAPI_SETTING_NOT_FOUND), nothing was written.
            fn set(&self, p: isize, id: u32, v: u32) -> Result<bool, String> {
                let mut s = vec![0u8; SETTING_SIZE];
                s[..4].copy_from_slice(&SETTING_VER.to_le_bytes());
                s[OFF_ID..OFF_ID + 4].copy_from_slice(&id.to_le_bytes());
                s[OFF_CURRENT..OFF_CURRENT + 4].copy_from_slice(&v.to_le_bytes());
                // SAFETY: a version-stamped NVDRS_SETTING_V1 with a DWORD value; Inspector's call with its two zero arguments.
                let rc = unsafe { f!(FSetX, ID_SET_X, ID_SET)(self.0, p, s.as_mut_ptr() as *mut c_void, 0, 0) };
                if rc == NVAPI_SETTING_NOT_FOUND {
                    return Ok(false);
                }
                st(rc, "Writing a setting").map(|_| true)
            }

            /// A binary (kind 1: valueLength + bytes) or string (kind 2/3: UTF-16, NUL-terminated) value.
            fn set_raw(&self, p: isize, id: u32, kind: u32, bytes: &[u8]) -> Result<bool, String> {
                let mut s = vec![0u8; SETTING_SIZE];
                s[..4].copy_from_slice(&SETTING_VER.to_le_bytes());
                s[OFF_ID..OFF_ID + 4].copy_from_slice(&id.to_le_bytes());
                s[OFF_TYPE..OFF_TYPE + 4].copy_from_slice(&kind.to_le_bytes());
                if kind == 1 {
                    let n = bytes.len().min(4096);
                    s[OFF_CURRENT..OFF_CURRENT + 4].copy_from_slice(&(n as u32).to_le_bytes());
                    s[OFF_CURRENT + 4..OFF_CURRENT + 4 + n].copy_from_slice(&bytes[..n]);
                } else {
                    let n = bytes.len().min(USTR - 2) & !1;
                    s[OFF_CURRENT..OFF_CURRENT + n].copy_from_slice(&bytes[..n]);
                }
                // SAFETY: a version-stamped NVDRS_SETTING_V1 with the type and value filled in; Inspector's call.
                let rc = unsafe { f!(FSetX, ID_SET_X, ID_SET)(self.0, p, s.as_mut_ptr() as *mut c_void, 0, 0) };
                if rc == NVAPI_SETTING_NOT_FOUND {
                    return Ok(false);
                }
                st(rc, "Writing a setting").map(|_| true)
            }

            fn delete(&self, p: isize, id: u32, default: bool) -> Result<(), String> {
                // SAFETY: session, profile and a setting id.
                let rc = unsafe { if default { f!(FHHId, ID_RESTORE_DEFAULT_X, ID_RESTORE_DEFAULT)(self.0, p, id) } else { f!(FHHId, ID_DELETE_X, ID_DELETE)(self.0, p, id) } };
                if rc == NVAPI_SETTING_NOT_FOUND {
                    return Ok(());
                }
                st(rc, "Removing a setting")
            }

            fn save(&self) -> Result<(), String> {
                // SAFETY: a valid session.
                st(unsafe { f!(FH, ID_SAVE)(self.0) }, "Saving the driver settings")
            }
        }

        impl Drop for Session {
            fn drop(&mut self) {
                if let Ok(p) = q(ID_DESTROY) {
                    // SAFETY: the session handle from CreateSession.
                    unsafe { std::mem::transmute::<usize, FH>(p)(self.0) };
                }
            }
        }

        pub fn read(t: &Target) -> Result<ProfileRead, String> {
            let s = Session::open()?;
            match s.profile(t)? {
                None => Ok(ProfileRead { exists: false, name: String::new(), items: Vec::new() }),
                Some((p, name)) => {
                    let mut items = s.settings(p)?;
                    // as Inspector lists a profile: every catalog setting, resolved by the driver (own, global or default)
                    for c in &catalog().settings {
                        let id = c.id_u32();
                        if items.iter().any(|i| i.id == id && i.here()) {
                            continue;
                        }
                        if let Some(it) = s.get(p, id) {
                            if !it.here() {
                                items.push(it);
                            }
                        }
                    }
                    Ok(ProfileRead { exists: true, name, items })
                }
            }
        }

        pub fn write(t: &Target, ch: &[(u32, Op)]) -> Result<Vec<u32>, String> {
            let s = Session::open()?;
            let only_removes = ch.iter().all(|(_, op)| matches!(op, Op::Delete | Op::RestoreDefault));
            let p = if only_removes {
                match s.profile(t)? {
                    Some((p, _)) => p,
                    None => return Ok(Vec::new()), // nothing to remove from a profile that is not there
                }
            } else {
                s.profile_for_write(t)?
            };
            let mut unknown = Vec::new();
            for (id, op) in ch {
                let known = match op {
                    Op::Set(v) => s.set(p, *id, *v)?,
                    Op::SetRaw(k, b) => s.set_raw(p, *id, *k, b)?,
                    Op::Delete => s.delete(p, *id, false).map(|_| true)?,
                    Op::RestoreDefault => s.delete(p, *id, true).map(|_| true)?,
                };
                if !known {
                    unknown.push(*id);
                }
            }
            s.save()?;
            Ok(unknown)
        }

        /// NvAPI_DRS_EnumAvailableSettingIds(NvU32 *pSettingIds, NvU32 *pMaxCount): every id the driver knows.
        pub fn known_ids() -> Option<Vec<u32>> {
            type FIds = unsafe extern "C" fn(*mut u32, *mut u32) -> i32;
            let r = (|| -> Result<Vec<u32>, String> {
                // SAFETY: NvAPI_Initialize takes no arguments.
                st(unsafe { f!(F0, ID_INIT)() }, "NVAPI start")?;
                let mut buf = vec![0u32; 16384];
                let mut n: u32 = buf.len() as u32;
                // SAFETY: a buffer of n DWORDs and its size, which the driver sets to the count written.
                st(unsafe { f!(FIds, ID_AVAILABLE_IDS_X, ID_AVAILABLE_IDS)(buf.as_mut_ptr(), &mut n) }, "Reading the driver's settings list")?;
                buf.truncate((n as usize).min(16384));
                Ok(buf)
            })();
            r.ok().filter(|v| !v.is_empty())
        }

        pub fn driver() -> Option<String> {
            let r = (|| -> Result<String, String> {
                let mut ver: u32 = 0;
                let mut branch = [0u8; 64];
                // SAFETY: NvAPI_Initialize, then an out DWORD and a 64-byte ASCII buffer.
                st(unsafe { f!(F0, ID_INIT)() }, "NVAPI start")?;
                st(unsafe { f!(FDriver, ID_DRIVER)(&mut ver, branch.as_mut_ptr()) }, "Reading the driver version")?;
                Ok(format!("{}.{:02}", ver / 100, ver % 100))
            })();
            r.ok()
        }
    }
}

// ---------------------------------------------------------------------------------------------------- a fake driver

/// A driver in memory for tests: profiles by target, predefined values, failures on demand.
#[derive(Clone, Debug, Default)]
pub struct FakeDrs {
    pub profiles: BTreeMap<Target, BTreeMap<u32, (u32, bool)>>,
    /// Predefined values by target (what RestoreDefault returns to).
    pub predefined: BTreeMap<Target, BTreeMap<u32, u32>>,
    /// Setting ids the driver silently refuses to keep.
    pub sticky: Vec<u32>,
    /// Binary / string values by (target, id): (kind, bytes).
    pub raws: BTreeMap<(Target, u32), (u32, Vec<u8>)>,
    pub fail_write: bool,
    /// Setting ids this fake driver does not know (a write of them is skipped and reported).
    pub unknown: Vec<u32>,
    /// The list EnumAvailableSettingIds would give (None = the driver cannot say).
    pub available: Option<Vec<u32>>,
    pub writes: usize,
}

impl FakeDrs {
    pub fn new() -> Self {
        let mut f = FakeDrs::default();
        f.profiles.insert(Target::Base, BTreeMap::new());
        f
    }
}

/// A FakeDrs shared with the test that installed it.
pub struct SharedFake(pub std::sync::Arc<Mutex<FakeDrs>>);

impl Backend for SharedFake {
    fn read(&mut self, t: &Target) -> Result<ProfileRead, String> {
        let f = self.0.lock().unwrap();
        Ok(match f.profiles.get(t) {
            None => ProfileRead::default(),
            Some(m) => ProfileRead {
                exists: true,
                name: match t {
                    Target::Base => BASE_NAME.into(),
                    Target::App(e) => e.clone(),
                },
                items: m
                    .iter()
                    .map(|(id, (v, user))| match f.raws.get(&(t.clone(), *id)) {
                        Some((k, b)) => Item { id: *id, value: 0, user: *user, kind: *k, raw: b.clone(), location: 0 },
                        None => Item { id: *id, value: *v, user: *user, kind: 0, raw: Vec::new(), location: 0 },
                    })
                    .collect(),
            },
        })
    }
    fn write(&mut self, t: &Target, ch: &[(u32, Op)]) -> Result<Vec<u32>, String> {
        let mut f = self.0.lock().unwrap();
        if f.fail_write {
            return Err("write failed".into());
        }
        let unknown: Vec<u32> = ch.iter().filter(|(id, op)| matches!(op, Op::Set(_) | Op::SetRaw(..)) && f.unknown.contains(id)).map(|(id, _)| *id).collect();
        let ch: Vec<(u32, Op)> = ch.iter().filter(|(id, _)| !unknown.contains(id)).cloned().collect();
        let ch = &ch[..];
        f.writes += 1;
        let sticky = f.sticky.clone();
        let pre = f.predefined.get(t).cloned().unwrap_or_default();
        for (id, op) in ch {
            match op {
                Op::SetRaw(k, b) => {
                    f.raws.insert((t.clone(), *id), (*k, b.clone()));
                }
                _ => {
                    f.raws.remove(&(t.clone(), *id));
                }
            }
        }
        let m = f.profiles.entry(t.clone()).or_default();
        for (id, op) in ch {
            match op {
                Op::SetRaw(_, _) => {
                    m.insert(*id, (0, true));
                }
                Op::Set(v) if !sticky.contains(id) => {
                    m.insert(*id, (*v, true));
                }
                Op::Set(_) => {}
                Op::Delete => {
                    m.remove(id);
                }
                Op::RestoreDefault => match pre.get(id) {
                    Some(v) => {
                        m.insert(*id, (*v, false));
                    }
                    None => {
                        m.remove(id);
                    }
                },
            }
        }
        Ok(unknown)
    }
    fn driver(&mut self) -> String {
        "591.44".into()
    }
    fn known_ids(&mut self) -> Option<Vec<u32>> {
        self.0.lock().unwrap().available.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn setup() -> (std::sync::MutexGuard<'static, ()>, Arc<Mutex<FakeDrs>>, PathBuf) {
        let g = crate::base::hooks::static_hooks(); // the factory reset tests use the same statics
        let f = Arc::new(Mutex::new(FakeDrs::new()));
        set_backend(Some(Box::new(SharedFake(f.clone()))));
        let dir = std::env::temp_dir().join(format!("dos-nvdrs-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        set_backup_dir(Some(dir.clone()));
        (g, f, dir)
    }

    const ULL: u32 = 0x1083_5000;
    const VSYNC: u32 = 0x00A8_79CF;

    #[test]
    fn catalog_has_every_setting_with_both_languages() {
        let c = catalog();
        assert_eq!(117, c.settings.len());
        assert!(c.hidden.len() > 700);
        for s in &c.settings {
            assert!(s.id_u32() != 0, "{}", s.id);
            assert!(!s.name_ru.is_empty() && !s.desc_ru.is_empty() && !s.desc_en.is_empty(), "{}", s.id);
            assert!(c.sections.iter().any(|x| x.key == s.section), "{}", s.section);
            assert!(["basic", "advanced", "service"].contains(&s.level.as_str()));
        }
        assert_eq!("Вкл", value_label(ULL, 1, true));
        assert_eq!("0x0000BEEF", value_label(ULL, 0xBEEF, false));
    }

    #[test]
    fn apply_keeps_the_first_original_and_restore_puts_it_back() {
        let (_g, f, _d) = setup();
        f.lock().unwrap().profiles.get_mut(&Target::Base).unwrap().insert(VSYNC, (0x6060_0001, false));
        f.lock().unwrap().predefined.entry(Target::Base).or_default().insert(VSYNC, 0x6060_0001);
        assert_eq!(2, apply(&Target::Base, &[(ULL, Op::Set(1)), (VSYNC, Op::Set(0x0800_0000))], "t1").unwrap().written);
        // a second change of the same setting does not replace the original
        apply(&Target::Base, &[(ULL, Op::Set(0))], "t2").unwrap();
        let b = load_backup();
        assert_eq!(2, b.count());
        assert_eq!("t1", b.when);
        assert_eq!(Some(&Orig::Absent), b.entries["base"].get(&ULL));
        assert_eq!(Some(&Orig::Predefined(0x6060_0001)), b.entries["base"].get(&VSYNC));
        assert_eq!(2, restore().unwrap());
        let m = &f.lock().unwrap().profiles[&Target::Base];
        assert!(!m.contains_key(&ULL));
        assert_eq!(Some(&(0x6060_0001, false)), m.get(&VSYNC));
        assert_eq!(0, load_backup().count());
    }

    /// 2.1.1-test7: a backup that cannot be read is never "no backup": the driver is not touched, the file stays.
    #[test]
    fn an_unreadable_backup_stops_every_write() {
        let (_g, f, d) = setup();
        std::fs::write(d.join(BACKUP_NAME), "{ broken").unwrap();
        assert!(apply(&Target::Base, &[(ULL, Op::Set(1))], "t").unwrap_err().contains(BACKUP_NAME));
        assert!(restore().is_err());
        assert_eq!(0, f.lock().unwrap().writes);
        assert_eq!("{ broken", std::fs::read_to_string(d.join(BACKUP_NAME)).unwrap());
    }

    #[test]
    fn a_program_profile_is_created_and_removed_settings_go_back() {
        let (_g, f, _d) = setup();
        let t = Target::App("cs2.exe".into());
        let st = state_json(&t, true);
        assert_eq!(false, st["exists"]);
        apply(&t, &[(ULL, Op::Set(1))], "t").unwrap();
        assert_eq!(Some(&(1, true)), f.lock().unwrap().profiles[&t].get(&ULL));
        let st = state_json(&t, true);
        let row = st["settings"].as_array().unwrap().iter().find(|x| x["id"] == "0x10835000").unwrap().clone();
        assert_eq!(true, row["set"]);
        assert_eq!("Вкл", row["label"]);
        restore().unwrap();
        assert!(f.lock().unwrap().profiles[&t].is_empty());
    }

    #[test]
    fn a_value_the_driver_does_not_keep_is_put_back_and_reported() {
        let (_g, f, _d) = setup();
        f.lock().unwrap().profiles.get_mut(&Target::Base).unwrap().insert(ULL, (0, true));
        f.lock().unwrap().sticky.push(VSYNC);
        let e = apply(&Target::Base, &[(ULL, Op::Set(1)), (VSYNC, Op::Set(1))], "t").unwrap_err();
        assert!(e.contains("1 of the values"), "{}", e);
        assert_eq!(Some(&(1, true)), f.lock().unwrap().profiles[&Target::Base].get(&ULL));
        assert!(!f.lock().unwrap().profiles[&Target::Base].contains_key(&VSYNC));
    }

    #[test]
    fn a_failed_write_changes_nothing_but_the_backup_is_kept() {
        let (_g, f, _d) = setup();
        f.lock().unwrap().fail_write = true;
        assert!(apply(&Target::Base, &[(ULL, Op::Set(1))], "t").is_err());
        assert!(f.lock().unwrap().profiles[&Target::Base].is_empty());
        assert!(restore().is_err());
        f.lock().unwrap().fail_write = false;
        assert_eq!(1, restore().unwrap());
    }

    #[test]
    fn nip_round_trip_in_utf16_like_inspector() {
        let p = vec![
            NipProfile { name: BASE_NAME.into(), exes: vec![], settings: vec![(ULL, "1".into(), "Dword".into())] },
            NipProfile { name: "Counter-strike 2".into(), exes: vec!["cs2.exe".into()], settings: vec![(VSYNC, "138504007".into(), "Dword".into()), (0x1234, "abc".into(), "String".into())] },
        ];
        let bytes = nip_bytes(&write_nip(&p));
        assert_eq!(&[0xFF, 0xFE], &bytes[..2]);
        let back = parse_nip(&decode_text(&bytes)).unwrap();
        assert_eq!(p, back);
        assert_eq!(Some(Target::Base), nip_target(&back[0]));
        assert_eq!(Some(Target::App("cs2.exe".into())), nip_target(&back[1]));
        assert!(parse_nip("hello").is_err());
    }

    #[test]
    fn import_plan_counts_known_unknown_and_skipped_then_applies() {
        let (_g, f, _d) = setup();
        let text = write_nip(&[
            NipProfile { name: BASE_NAME.into(), exes: vec![], settings: vec![(ULL, "1".into(), "Dword".into()), (0x10F9_DC81, "1".into(), "Dword".into())] },
            NipProfile { name: "cs2".into(), exes: vec!["cs2.exe".into()], settings: vec![(VSYNC, "8".into(), "Dword".into()), (0x1, "x".into(), "Binary".into())] },
            NipProfile { name: "No program".into(), exes: vec![], settings: vec![(ULL, "1".into(), "Dword".into())] },
        ]);
        let plan = import_plan(&text).unwrap();
        assert_eq!(3, plan.profiles);
        assert_eq!(4, plan.lines.len());
        assert_eq!(1, plan.unknown());
        assert_eq!(1, plan.skipped);
        assert_eq!(vec![0x1], plan.skipped_ids);
        assert_eq!(vec!["No program".to_string()], plan.to_base);
        assert_eq!(3, import_apply(&plan, "t").unwrap().written); // the second ULL line to base is the same change
        let fk = f.lock().unwrap();
        assert_eq!(Some(&(1, true)), fk.profiles[&Target::Base].get(&0x10F9_DC81));
        assert_eq!(Some(&(8, true)), fk.profiles[&Target::App("cs2.exe".into())].get(&VSYNC));
        drop(fk);
        // everything the import changed goes back
        assert_eq!(3, restore().unwrap());
        // a hand-made file: no ProfileName, no programs -> the base profile
        let raw = "<ArrayOfProfile><Profile><Executeables /><Settings><ProfileSetting><SettingID>390467</SettingID><SettingValue>0</SettingValue><ValueType>Dword</ValueType></ProfileSetting></Settings></Profile></ArrayOfProfile>";
        let p2 = import_plan(raw).unwrap();
        assert_eq!(1, p2.lines.len());
        assert_eq!(Target::Base, p2.lines[0].target);
        assert_eq!(vec![String::new()], p2.to_base);
    }

    #[test]
    fn binary_and_string_values_import_and_go_back() {
        let (_g, f, _d) = setup();
        let text = r#"<ArrayOfProfile><Profile><Executeables /><Settings>
<ProfileSetting><SettingID>983295</SettingID><SettingValue>AAAAQAAAAAA=</SettingValue><ValueType>Binary</ValueType></ProfileSetting>
<ProfileSetting><SettingID>271904760</SettingID><SettingValue>none</SettingValue><ValueType>String</ValueType></ProfileSetting>
<ProfileSetting><SettingID>1</SettingID><SettingValue>5</SettingValue><ValueType>Qword</ValueType></ProfileSetting>
</Settings></Profile></ArrayOfProfile>"#;
        let plan = import_plan(text).unwrap();
        assert_eq!(2, plan.lines.len());
        assert_eq!(vec![1], plan.skipped_ids);
        assert_eq!(Val::Bin(vec![0, 0, 0, 0x40, 0, 0, 0, 0]), plan.lines[0].new);
        assert_eq!("00 00 00 40 00 00 00 00", val_label(0xF00FF, &plan.lines[0].new, false));
        assert_eq!(2, import_apply(&plan, "t").unwrap().written);
        let r = read(&Target::Base).unwrap();
        let s = r.items.iter().find(|i| i.id == 271904760).unwrap();
        assert_eq!((3, "none".to_string()), (s.kind, utf16le(&s.raw)));
        // export writes them back in Inspector's types
        let e = export_profile(&Target::Base, false).unwrap();
        assert!(e.settings.contains(&(983295, "AAAAQAAAAAA=".into(), "Binary".into())));
        assert!(e.settings.contains(&(271904760, "none".into(), "String".into())));
        assert_eq!(2, restore().unwrap());
        assert!(f.lock().unwrap().profiles[&Target::Base].is_empty());
        assert!(f.lock().unwrap().raws.is_empty());
    }

    #[test]
    fn settings_the_driver_does_not_know_are_left_out_and_the_rest_is_written() {
        let (_g, f, _d) = setup();
        f.lock().unwrap().unknown.push(0x10F9_DC81);
        let a = apply(&Target::Base, &[(0x10F9_DC81, Op::Set(1)), (ULL, Op::Set(1))], "t").unwrap();
        assert_eq!(Applied { written: 1, unknown: vec![0x10F9_DC81] }, a);
        assert_eq!(Some(&(1, true)), f.lock().unwrap().profiles[&Target::Base].get(&ULL));
        // only the written one is in the backup
        assert_eq!(1, load_backup().count());
        assert_eq!(1, restore().unwrap());
    }

    #[test]
    fn settings_the_driver_does_not_list_stay_editable() {
        let (_g, f, _d) = setup();
        f.lock().unwrap().available = Some(vec![ULL]);
        let st = state_json(&Target::Base, false);
        let row = |id: &str| st["settings"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
        assert_eq!(true, row("0x10835000")["listed"]);
        assert_eq!(false, row("0x00A879CF")["listed"]);
        assert_eq!(true, row("0x00A879CF")["editable"]); // not listed is not locked: the list leaves out settings the driver keeps
        f.lock().unwrap().available = None;
        assert_eq!(true, state_json(&Target::Base, false)["settings"].as_array().unwrap().iter().find(|x| x["id"] == "0x00A879CF").unwrap()["listed"]);
    }

    #[test]
    fn export_takes_only_the_users_values_unless_all() {
        let (_g, f, _d) = setup();
        {
            let mut fk = f.lock().unwrap();
            let m = fk.profiles.get_mut(&Target::Base).unwrap();
            m.insert(ULL, (1, true));
            m.insert(VSYNC, (5, false));
        }
        assert_eq!(1, export_profile(&Target::Base, false).unwrap().settings.len());
        assert_eq!(2, export_profile(&Target::Base, true).unwrap().settings.len());
    }
}

/// Screenshots without a card (DOS_SHOT_NVD set): a fake driver with a few values, installed once.
pub fn demo_backend_if_asked() {
    static ONCE: OnceLock<()> = OnceLock::new();
    if std::env::var_os("DOS_SHOT_NVD").is_none() {
        return;
    }
    ONCE.get_or_init(|| {
        let mut f = FakeDrs::new();
        let b = f.profiles.get_mut(&Target::Base).unwrap();
        b.insert(0x0064_B541, (1, true)); // preferred refresh rate: highest
        b.insert(0x1057_EB71, (5, false)); // power: optimal (NVIDIA's)
        b.insert(0x00A8_79CF, (0x6092_5292, false));
        b.insert(0x00CE_2691, (0, false));
        b.insert(0x10F9_DC81, (1, true)); // a hidden one
        f.profiles.insert(Target::App("cs2.exe".into()), [(0x1083_5000u32, (1u32, true))].into_iter().collect());
        set_backend(Some(Box::new(SharedFake(std::sync::Arc::new(Mutex::new(f))))));
    });
}

