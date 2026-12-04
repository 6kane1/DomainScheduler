//! Finds the games installed on this PC by what the launchers write about them: Steam, Epic, GOG, EA, Ubisoft,
//! Battle.net, Riot and the Xbox app. Only those records and the folders they name are read, the disk is never searched
//! as a whole; nothing is written and no game is opened. A game under an anti-cheat (by name, or an anti-cheat folder
//! next to it) is shown with the reason and can never be chosen: the Toolbox does not touch it.

use crate::base::ci;
use crate::base::hooks::lock;
use crate::base::l::L;
use crate::engine::guard::{Guard, Op, NO_RUNNING};
use crate::lf;
use std::collections::HashSet;
use std::sync::Mutex;

/// What the search reads. The real one is the registry and the disk; the tests describe a PC in memory.
pub trait GameEnv {
    /// A text value; `hklm` false = HKCU.
    fn reg(&self, hklm: bool, path: &str, name: &str) -> Option<String>;
    fn reg_keys(&self, hklm: bool, path: &str) -> Vec<String>;
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    /// (name, is a folder, size); links are left out.
    fn list(&self, path: &str) -> Vec<(String, bool, u64)>;
    /// "C:\", "D:\" ...
    fn drives(&self) -> Vec<String>;
    fn program_data(&self) -> String;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub exe: String,
    pub folder: String,
    pub source: &'static str,
    /// Why it is never changed ("" = it may be chosen).
    pub protected: String,
}

/// The last search: protected names are refused by "Add a game" too.
static LAST: Mutex<Vec<Found>> = Mutex::new(Vec::new());

pub struct GameFind;

/// Programs that come with a game and are not the game.
const NOT_GAME: [&str; 40] = [
    "unins", "setup", "install", "redist", "vcredist", "vc_redist", "dxsetup", "dotnet", "crash", "reporter", "report", "handler", "launcher", "updater", "update",
    "patch", "helper", "config", "settings", "editor", "server", "dedicated", "benchmark", "cleanup", "touchup", "easyanticheat", "eac", "battleye", "beservice",
    "beclient", "anticheat", "start_protected", "overlay", "webhelper", "cefprocess", "subprocess", "activation", "prereq", "tool", "ffmpeg",
];
/// Folders never looked into.
const SKIP_DIR: [&str; 14] = [
    "_commonredist", "commonredist", "redist", "redistributables", "__installer", "directx", "support", "easyanticheat", "battleye", "engine", "dotnet", "installers", "docs", "mono",
];
const AC_DIR: [&str; 9] = ["easyanticheat", "battleye", "gameguard", "vanguard", "xigncode", "ricochet", "punkbuster", "anticheatexpert", "nprotect"];
/// Steam entries that are not games.
const STEAM_SKIP: [&str; 6] = ["228980", "250820", "1070560", "1391110", "1628350", "431960"];
const MAX_DEPTH: usize = 5;
const MAX_ENTRIES: usize = 6000;

fn join(a: &str, b: &str) -> String {
    format!("{}\\{}", a.trim_end_matches(['\\', '/']), b.trim_start_matches(['\\', '/']).replace('/', "\\"))
}
fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}
fn base(p: &str) -> &str {
    p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("")
}

/// `"key"  "value"` pairs of a Valve text file, in order.
fn vdf(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut v: Vec<String> = Vec::new();
        let (mut cur, mut on, mut esc) = (String::new(), false, false);
        for ch in line.chars() {
            if on && esc {
                cur.push(ch);
                esc = false;
            } else if on && ch == '\\' {
                esc = true;
            } else if ch == '"' {
                if on {
                    v.push(std::mem::take(&mut cur));
                }
                on = !on;
            } else if on {
                cur.push(ch);
            }
        }
        if v.len() >= 2 {
            out.push((v[0].to_lowercase(), v[1].clone()));
        }
    }
    out
}

fn attr(xml: &str, tag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml[from..].find(&format!("<{tag}")) {
        let s = from + i + tag.len() + 1;
        let e = s + xml[s..].find('>')?;
        let body = &xml[s..e];
        if let Some(a) = body.find(&format!("{name}=\"")) {
            let b = &body[a + name.len() + 2..];
            return Some(b[..b.find('"')?].to_string());
        }
        from = e;
    }
    None
}

impl GameFind {
    /// The program of a game folder that looks most like the game, and whether an anti-cheat folder is inside.
    fn scan(env: &dyn GameEnv, root: &str, name: &str) -> (Option<String>, bool) {
        let want = letters(name);
        let dir_name = letters(base(root));
        let mut best: Option<(i64, String)> = None;
        let (mut ac, mut seen) = (false, 0usize);
        let mut todo = vec![(root.to_string(), 0usize)];
        while let Some((dir, depth)) = todo.pop() {
            let list = env.list(&dir);
            let dirs: HashSet<String> = list.iter().filter(|x| x.1).map(|x| x.0.to_lowercase()).collect();
            for (n, is_dir, size) in &list {
                seen += 1;
                if seen > MAX_ENTRIES {
                    return (best.map(|b| b.1), ac);
                }
                let low = n.to_lowercase();
                if AC_DIR.iter().any(|a| low.starts_with(a)) && (*is_dir || low.ends_with(".exe") || low.ends_with(".dll") || low.ends_with(".sys")) {
                    ac = true;
                }
                if *is_dir {
                    if depth < MAX_DEPTH && !SKIP_DIR.contains(&low.as_str()) && !low.ends_with("_data") {
                        todo.push((join(&dir, n), depth + 1));
                    }
                    continue;
                }
                let Some(stem) = low.strip_suffix(".exe") else { continue };
                let s = letters(stem);
                let exact = !s.is_empty() && (s == want || s == dir_name);
                if !exact && NOT_GAME.iter().any(|x| s.contains(&letters(x))) {
                    continue;
                }
                let mut k = -(depth as i64) * 3 + ((*size / (1 << 20)) as i64).min(60) / 4;
                if exact {
                    k += 60;
                } else if s.len() >= 3 && (want.contains(&s) || s.contains(&want) && !want.is_empty() || dir_name.contains(&s)) {
                    k += 30;
                }
                if low.ends_with("-shipping.exe") {
                    k += 100; // Unreal: the program beside it only starts this one
                }
                if dirs.contains(&format!("{stem}_data")) {
                    k += 80; // Unity
                }
                if let Some(d) = base(&dir).to_lowercase().strip_prefix("win") {
                    if d.starts_with("64") {
                        k += 25;
                    }
                }
                if best.as_ref().map(|b| k > b.0).unwrap_or(true) {
                    best = Some((k, n.clone()));
                }
            }
        }
        (best.map(|b| b.1), ac)
    }

    fn add(env: &dyn GameEnv, out: &mut Vec<Found>, source: &'static str, name: &str, folder: &str, exe: Option<&str>) {
        let folder = folder.trim().trim_end_matches(['\\', '/']).replace('/', "\\");
        // a whole drive or a share is never walked
        if folder.len() < 4 || folder.starts_with("\\\\") || folder.contains("..") {
            return;
        }
        let name = name.replace(['™', '®'], "").trim().to_string();
        let name = if name.is_empty() { base(&folder).to_string() } else { name };
        let (best, ac) = Self::scan(env, &folder, &name);
        // the launcher's own answer wins, unless it names a starter of the real program
        let told = exe.map(|e| base(e).to_string()).filter(|e| e.to_lowercase().ends_with(".exe"));
        let starter = told.as_ref().map(|t| { let s = letters(t); NOT_GAME.iter().any(|x| s.contains(&letters(x))) }).unwrap_or(true);
        let pick = match (told, best) {
            (Some(t), Some(b)) if starter || b.to_lowercase().ends_with("-shipping.exe") => if b.is_empty() { t } else { b },
            (Some(t), _) => t,
            (None, Some(b)) => b,
            _ => return,
        };
        if out.iter().any(|f| ci::eq(&f.exe, &pick) && ci::eq(&f.folder, &folder)) {
            return;
        }
        let mut why = Guard::gate_with(&pick, Op::Process, false, NO_RUNNING, true).unwrap_or_default();
        if why.is_empty() && ac {
            why = lf!("{0} runs under {1}", &pick, L::t("an anti-cheat"));
        }
        out.push(Found { name, exe: pick, folder, source, protected: why });
    }

    /// The search itself.
    pub fn find(env: &dyn GameEnv) -> Vec<Found> {
        let mut out = Vec::new();
        Self::steam(env, &mut out);
        Self::epic(env, &mut out);
        Self::gog(env, &mut out);
        Self::ea(env, &mut out);
        Self::ubisoft(env, &mut out);
        Self::battlenet(env, &mut out);
        Self::riot(env, &mut out);
        Self::xbox(env, &mut out);
        out.sort_by_key(|f| (!f.protected.is_empty(), ci::upper(&f.name)));
        out
    }

    fn text(env: &dyn GameEnv, path: &str) -> Option<String> {
        let b = env.read(path)?;
        if b.len() > 8 << 20 {
            return None;
        }
        Some(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string())
    }

    fn steam(env: &dyn GameEnv, out: &mut Vec<Found>) {
        let root = env
            .reg(false, "Software\\Valve\\Steam", "SteamPath")
            .or_else(|| env.reg(true, "SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath"))
            .or_else(|| env.reg(true, "SOFTWARE\\Valve\\Steam", "InstallPath"));
        let Some(root) = root else { return };
        let root = root.replace('/', "\\");
        let mut libs = vec![root.clone()];
        for f in ["steamapps\\libraryfolders.vdf", "config\\libraryfolders.vdf"] {
            for (k, v) in Self::text(env, &join(&root, f)).map(|t| vdf(&t)).unwrap_or_default() {
                if k == "path" && !libs.iter().any(|l| ci::eq(l, &v)) {
                    libs.push(v);
                }
            }
        }
        for lib in libs {
            let apps = join(&lib, "steamapps");
            for (n, dir, _) in env.list(&apps) {
                let low = n.to_lowercase();
                if dir || !low.starts_with("appmanifest_") || !low.ends_with(".acf") {
                    continue;
                }
                let kv = Self::text(env, &join(&apps, &n)).map(|t| vdf(&t)).unwrap_or_default();
                let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
                let (id, name, inst) = (get("appid"), get("name"), get("installdir"));
                let tool = name.starts_with("Proton") || name.starts_with("Steam Linux Runtime") || name.contains("Redistributable") || name.contains("Dedicated Server");
                if inst.is_empty() || inst.contains(['\\', '/', ':']) || tool || STEAM_SKIP.contains(&id.as_str()) {
                    continue;
                }
                let exe = if id == "730" { Some("cs2.exe") } else { None };
                let folder = join(&join(&apps, "common"), &inst);
                if !env.list(&folder).is_empty() {
                    Self::add(env, out, "Steam", &name, &folder, exe);
                }
            }
        }
    }

    fn epic(env: &dyn GameEnv, out: &mut Vec<Found>) {
        let dir = join(&env.program_data(), "Epic\\EpicGamesLauncher\\Data\\Manifests");
        for (n, d, _) in env.list(&dir) {
            if d || !n.to_lowercase().ends_with(".item") {
                continue;
            }
            let Some(j) = Self::text(env, &join(&dir, &n)).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
            let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
            let cats: Vec<&str> = j["AppCategories"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            if (!cats.is_empty() && !cats.contains(&"games")) || s("InstallLocation").is_empty() {
                continue;
            }
            Self::add(env, out, "Epic Games", &s("DisplayName"), &s("InstallLocation"), Some(&s("LaunchExecutable")));
        }
    }

    fn gog(env: &dyn GameEnv, out: &mut Vec<Found>) {
        let k = "SOFTWARE\\WOW6432Node\\GOG.com\\Games";
        for id in env.reg_keys(true, k) {
            let p = format!("{k}\\{id}");
            let g = |n: &str| env.reg(true, &p, n).unwrap_or_default();
            if g("dependsOn").is_empty() && !g("path").is_empty() {
                Self::add(env, out, "GOG", &g("gameName"), &g("path"), Some(&g("exe")));
            }
        }
    }

    fn ea(env: &dyn GameEnv, out: &mut Vec<Found>) {
        for k in ["SOFTWARE\\WOW6432Node\\EA Games", "SOFTWARE\\EA Games"] {
            for id in env.reg_keys(true, k) {
                let p = format!("{k}\\{id}");
                if let Some(dir) = env.reg(true, &p, "Install Dir").filter(|d| !d.is_empty()) {
                    let name = env.reg(true, &p, "DisplayName").unwrap_or_else(|| id.clone());
                    Self::add(env, out, "EA", &name, &dir, None);
                }
            }
        }
    }

    fn ubisoft(env: &dyn GameEnv, out: &mut Vec<Found>) {
        let k = "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs";
        for id in env.reg_keys(true, k) {
            if let Some(dir) = env.reg(true, &format!("{k}\\{id}"), "InstallDir").filter(|d| !d.is_empty()) {
                let name = base(&dir).to_string();
                Self::add(env, out, "Ubisoft", &name, &dir, None);
            }
        }
    }

    fn battlenet(env: &dyn GameEnv, out: &mut Vec<Found>) {
        for k in ["SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall", "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"] {
            for id in env.reg_keys(true, k) {
                let p = format!("{k}\\{id}");
                let g = |n: &str| env.reg(true, &p, n).unwrap_or_default();
                let (name, dir) = (g("DisplayName"), g("InstallLocation"));
                let blizzard = g("Publisher").contains("Blizzard") || g("UninstallString").contains("Battle.net");
                if blizzard && !dir.is_empty() && !ci::eq(&name, "Battle.net") {
                    Self::add(env, out, "Battle.net", &name, &dir, None);
                }
            }
        }
    }

    fn riot(env: &dyn GameEnv, out: &mut Vec<Found>) {
        let dir = join(&env.program_data(), "Riot Games\\Metadata");
        for (n, d, _) in env.list(&dir) {
            let (name, exe) = match n.to_lowercase().as_str() {
                "valorant.live" => ("VALORANT", "VALORANT-Win64-Shipping.exe"),
                "league_of_legends.live" => ("League of Legends", "League of Legends.exe"),
                _ => continue,
            };
            if !d {
                continue;
            }
            let sub = join(&dir, &n);
            let Some(t) = Self::text(env, &join(&sub, &format!("{n}.product_settings.yaml"))) else { continue };
            let path = t.lines().find_map(|l| l.trim().strip_prefix("product_install_full_path:")).map(|v| v.trim().trim_matches('"').to_string());
            if let Some(p) = path.filter(|p| !p.is_empty()) {
                Self::add(env, out, "Riot", name, &p, Some(exe));
            }
        }
    }

    fn xbox(env: &dyn GameEnv, out: &mut Vec<Found>) {
        for d in env.drives() {
            let Some(b) = env.read(&join(&d, ".GamingRoot")) else { continue };
            if b.len() < 10 || &b[0..4] != b"RGBX" {
                continue;
            }
            let w: Vec<u16> = b[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            for part in w.split(|c| *c == 0).filter(|p| !p.is_empty()) {
                let rel = String::from_utf16_lossy(part);
                if rel.contains(':') || rel.contains("..") {
                    continue;
                }
                let root = join(&d, &rel);
                for (n, dir, _) in env.list(&root) {
                    let game = join(&join(&root, &n), "Content");
                    if !dir {
                        continue;
                    }
                    let Some(xml) = Self::text(env, &join(&game, "MicrosoftGame.config")) else { continue };
                    let title = attr(&xml, "ShellVisuals", "DefaultDisplayName").filter(|t| !t.starts_with("ms-resource")).unwrap_or_else(|| n.clone());
                    let exe = attr(&xml, "Executable", "Name");
                    Self::add(env, out, "Xbox", &title, &game, exe.as_deref());
                }
            }
        }
    }

    /// Searches this PC and keeps the result.
    pub fn run() -> Vec<Found> {
        let v = Self::find(&RealEnv);
        *lock(&LAST) = v.clone();
        v
    }

    #[cfg(test)]
    pub fn set_last(v: Vec<Found>) {
        *lock(&LAST) = v;
    }

    /// Why a program name may not be put on the game list: an anti-cheat game by name or by the last search.
    pub fn refused(exe: &str) -> Option<String> {
        if Guard::guarded_ok(exe) {
            return None; // the user's own consent
        }
        if let Some(why) = Guard::gate_with(exe, Op::Process, false, NO_RUNNING, true) {
            return Some(why);
        }
        let last = lock(&LAST);
        // two games can share a program name: protected wins
        last.iter().find(|f| !f.protected.is_empty() && ci::eq(&f.exe, exe)).map(|f| f.protected.clone())
    }
}

struct RealEnv;

#[cfg(windows)]
impl GameEnv for RealEnv {
    fn reg(&self, hklm: bool, path: &str, name: &str) -> Option<String> {
        use crate::native::reg::{Hive, Key};
        Key::open(if hklm { Hive::LocalMachine } else { Hive::CurrentUser }, path, false)?.get_string(name).filter(|s| !s.trim().is_empty())
    }
    fn reg_keys(&self, hklm: bool, path: &str) -> Vec<String> {
        use crate::native::reg::{Hive, Key};
        Key::open(if hklm { Hive::LocalMachine } else { Hive::CurrentUser }, path, false).map(|k| k.subkey_names()).unwrap_or_default()
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let m = std::fs::metadata(path).ok()?;
        if !m.is_file() || m.len() > 8 << 20 {
            return None;
        }
        std::fs::read(path).ok()
    }
    fn list(&self, path: &str) -> Vec<(String, bool, u64)> {
        use std::os::windows::fs::MetadataExt;
        let mut v = Vec::new();
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_attributes() & 0x400 != 0 && m.is_dir() {
                continue; // a junction or a link: it can lead anywhere
            }
            v.push((e.file_name().to_string_lossy().into_owned(), m.is_dir(), m.len()));
        }
        v
    }
    fn drives(&self) -> Vec<String> {
        (b'C'..=b'Z').map(|c| format!("{}:\\", c as char)).filter(|d| std::path::Path::new(d).exists()).collect()
    }
    fn program_data(&self) -> String {
        std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())
    }
}

#[cfg(not(windows))]
impl GameEnv for RealEnv {
    fn reg(&self, _: bool, _: &str, _: &str) -> Option<String> {
        None
    }
    fn reg_keys(&self, _: bool, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn read(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn list(&self, _: &str) -> Vec<(String, bool, u64)> {
        Vec::new()
    }
    fn drives(&self) -> Vec<String> {
        Vec::new()
    }
    fn program_data(&self) -> String {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Pc {
        files: BTreeMap<String, Vec<u8>>,
        sizes: BTreeMap<String, u64>,
        regs: BTreeMap<(bool, String, String), String>,
    }
    impl Pc {
        fn file(&mut self, p: &str, text: &str) {
            self.files.insert(p.into(), text.as_bytes().to_vec());
        }
        fn exe(&mut self, p: &str, mb: u64) {
            self.files.insert(p.into(), Vec::new());
            self.sizes.insert(p.into(), mb << 20);
        }
        fn val(&mut self, hklm: bool, k: &str, n: &str, v: &str) {
            self.regs.insert((hklm, k.into(), n.into()), v.into());
        }
    }
    impl GameEnv for Pc {
        fn reg(&self, hklm: bool, path: &str, name: &str) -> Option<String> {
            self.regs.get(&(hklm, path.into(), name.into())).cloned()
        }
        fn reg_keys(&self, hklm: bool, path: &str) -> Vec<String> {
            let pre = format!("{path}\\");
            let mut v: Vec<String> = self.regs.keys().filter(|k| k.0 == hklm).filter_map(|k| k.1.strip_prefix(&pre)).map(|s| s.split('\\').next().unwrap().to_string()).collect();
            v.dedup();
            v
        }
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.files.get(path).cloned()
        }
        fn list(&self, path: &str) -> Vec<(String, bool, u64)> {
            let pre = format!("{}\\", path.trim_end_matches('\\'));
            let mut v: Vec<(String, bool, u64)> = Vec::new();
            for (p, b) in &self.files {
                if let Some(rest) = p.strip_prefix(&pre) {
                    let mut it = rest.split('\\');
                    let n = it.next().unwrap().to_string();
                    let dir = it.next().is_some();
                    if !v.iter().any(|x| x.0 == n) {
                        v.push((n, dir, if dir { 0 } else { self.sizes.get(p).copied().unwrap_or(b.len() as u64) }));
                    }
                }
            }
            v
        }
        fn drives(&self) -> Vec<String> {
            vec!["C:\\".into(), "D:\\".into()]
        }
        fn program_data(&self) -> String {
            "C:\\ProgramData".into()
        }
    }

    fn pc() -> Pc {
        let mut p = Pc::default();
        // Steam with a second library on D:
        p.val(false, "Software\\Valve\\Steam", "SteamPath", "c:/steam");
        p.file("c:\\steam\\steamapps\\libraryfolders.vdf", "\"libraryfolders\"\n{\n \"0\" { }\n  \"path\"\t\t\"c:\\\\steam\"\n  \"path\"\t\t\"D:\\\\Games\\\\Steam\"\n}");
        let acf = |id: &str, n: &str, d: &str| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{n}\"\n\t\"installdir\"\t\t\"{d}\"\n}}");
        p.file("c:\\steam\\steamapps\\appmanifest_730.acf", &acf("730", "Counter-Strike 2", "Counter-Strike Global Offensive"));
        p.exe("c:\\steam\\steamapps\\common\\Counter-Strike Global Offensive\\game\\bin\\win64\\cs2.exe", 4);
        p.exe("c:\\steam\\steamapps\\common\\Counter-Strike Global Offensive\\game\\bin\\win64\\vconsole2.exe", 9);
        p.file("c:\\steam\\steamapps\\appmanifest_228980.acf", &acf("228980", "Steamworks Common Redistributables", "Steamworks Shared"));
        p.exe("c:\\steam\\steamapps\\common\\Steamworks Shared\\a.exe", 9);
        p.file("D:\\Games\\Steam\\steamapps\\appmanifest_1.acf", &acf("1", "Deep Rock", "Deep Rock"));
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Deep Rock\\FSD.exe", 1);
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Deep Rock\\FSD\\Binaries\\Win64\\FSD-Win64-Shipping.exe", 90);
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Deep Rock\\Engine\\CrashReportClient.exe", 20);
        p.file("D:\\Games\\Steam\\steamapps\\appmanifest_2.acf", &acf("2", "Hollow Knight", "Hollow Knight"));
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Hollow Knight\\hollow_knight.exe", 1);
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Hollow Knight\\UnityCrashHandler64.exe", 2);
        p.file("D:\\Games\\Steam\\steamapps\\common\\Hollow Knight\\hollow_knight_Data\\level0", "x");
        p.file("D:\\Games\\Steam\\steamapps\\appmanifest_3.acf", &acf("3", "Unknown Shooter", "Unknown Shooter"));
        p.exe("D:\\Games\\Steam\\steamapps\\common\\Unknown Shooter\\shooter.exe", 50);
        p.file("D:\\Games\\Steam\\steamapps\\common\\Unknown Shooter\\EasyAntiCheat\\EasyAntiCheat_EOS_Setup.exe", "x");
        p.file("D:\\Games\\Steam\\steamapps\\appmanifest_4.acf", &acf("4", "Removed", "Gone"));
        p.file("D:\\Games\\Steam\\steamapps\\appmanifest_5.acf", &acf("5", "Evil", "..\\\\..\\\\Windows"));
        // Epic: a game, and an editor that is not one
        p.file("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests\\A.item", r#"{"DisplayName":"Fortnite","InstallLocation":"C:\\Epic\\Fortnite","LaunchExecutable":"FortniteGame/Binaries/Win64/FortniteLauncher.exe","AppCategories":["public","games"]}"#);
        p.exe("C:\\Epic\\Fortnite\\FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe", 200);
        p.file("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests\\B.item", r#"{"DisplayName":"Alan","InstallLocation":"C:\\Epic\\Alan","LaunchExecutable":"Alan.exe","AppCategories":["public","games"]}"#);
        p.exe("C:\\Epic\\Alan\\Alan.exe", 30);
        p.file("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests\\C.item", r#"{"DisplayName":"Unreal Engine","InstallLocation":"C:\\Epic\\UE","LaunchExecutable":"UE.exe","AppCategories":["engines"]}"#);
        p.exe("C:\\Epic\\UE\\UE.exe", 30);
        p.file("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests\\D.item", "not json");
        // GOG: a game and its DLC
        let g = "SOFTWARE\\WOW6432Node\\GOG.com\\Games\\";
        for (n, v) in [("gameName", "The Witcher 3"), ("path", "D:\\GOG\\Witcher"), ("exe", "D:\\GOG\\Witcher\\bin\\x64\\witcher3.exe")] {
            p.val(true, &format!("{g}10"), n, v);
        }
        p.exe("D:\\GOG\\Witcher\\bin\\x64\\witcher3.exe", 50);
        for (n, v) in [("gameName", "DLC"), ("path", "D:\\GOG\\Witcher"), ("dependsOn", "10")] {
            p.val(true, &format!("{g}11"), n, v);
        }
        p.val(true, "SOFTWARE\\WOW6432Node\\EA Games\\Titan", "Install Dir", "D:\\EA\\Titan\\");
        p.exe("D:\\EA\\Titan\\Titan.exe", 50);
        p.exe("D:\\EA\\Titan\\__Installer\\Touchup.exe", 90);
        p.val(true, "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs\\5", "InstallDir", "D:/Ubi/Anno 1800/");
        p.exe("D:\\Ubi\\Anno 1800\\Bin\\Win64\\Anno1800.exe", 60);
        let u = "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";
        for (k, n, d, pb) in [("Diablo IV", "Diablo IV", "D:\\Diablo IV", "Blizzard Entertainment"), ("Battle.net", "Battle.net", "C:\\Battle.net", "Blizzard Entertainment"), ("Paint", "Paint", "C:\\Paint", "Someone")] {
            p.val(true, &format!("{u}{k}"), "DisplayName", n);
            p.val(true, &format!("{u}{k}"), "InstallLocation", d);
            p.val(true, &format!("{u}{k}"), "Publisher", pb);
            p.exe(&format!("{d}\\{n}.exe"), 40);
        }
        p.file("C:\\ProgramData\\Riot Games\\Metadata\\valorant.live\\valorant.live.product_settings.yaml", "x: 1\nproduct_install_full_path: \"C:/Riot Games/VALORANT/live\"\n");
        let mut root = b"RGBX\x01\x00\x00\x00".to_vec();
        root.extend("XboxGames\0".encode_utf16().flat_map(|c| c.to_le_bytes()));
        p.files.insert("D:\\.GamingRoot".into(), root);
        p.file("D:\\XboxGames\\Forza\\Content\\MicrosoftGame.config", "<Game><ExecutableList><Executable Name=\"forza_x64.exe\" Id=\"Game\"/></ExecutableList><ShellVisuals DefaultDisplayName=\"Forza\" /></Game>");
        p.exe("D:\\XboxGames\\Forza\\Content\\forza_x64.exe", 60);
        p
    }

    #[test]
    fn games_of_every_launcher_are_found_with_the_right_program() {
        let _g = crate::base::hooks::static_hooks();
        let v = GameFind::find(&pc());
        let mut got: Vec<(&str, &str, &str, bool)> = v.iter().map(|f| (f.source, f.name.as_str(), f.exe.as_str(), !f.protected.is_empty())).collect();
        got.sort();
        let mut want = vec![
            ("Steam", "Counter-Strike 2", "cs2.exe", false),
            ("Steam", "Deep Rock", "FSD-Win64-Shipping.exe", false),
            ("Steam", "Hollow Knight", "hollow_knight.exe", false),
            ("Steam", "Unknown Shooter", "shooter.exe", true),
            ("Epic Games", "Fortnite", "FortniteClient-Win64-Shipping.exe", true),
            ("Epic Games", "Alan", "Alan.exe", false),
            ("GOG", "The Witcher 3", "witcher3.exe", false),
            ("EA", "Titan", "Titan.exe", false),
            ("Ubisoft", "Anno 1800", "Anno1800.exe", false),
            ("Battle.net", "Diablo IV", "Diablo IV.exe", false),
            ("Riot", "VALORANT", "VALORANT-Win64-Shipping.exe", true),
            ("Xbox", "Forza", "forza_x64.exe", false),
        ];
        want.sort();
        assert_eq!(want, got);
        // the ones that cannot be chosen come last
        assert!(v.iter().rev().take(3).all(|f| !f.protected.is_empty()));
    }

    #[test]
    fn a_bare_pc_and_broken_records_give_nothing() {
        let _g = crate::base::hooks::static_hooks();
        assert!(GameFind::find(&Pc::default()).is_empty());
        let mut p = Pc::default();
        p.val(false, "Software\\Valve\\Steam", "SteamPath", "C:\\S");
        p.file("C:\\S\\steamapps\\libraryfolders.vdf", "\"path\" \"");
        p.file("C:\\S\\steamapps\\appmanifest_1.acf", "\u{0}\u{1}");
        p.files.insert("D:\\.GamingRoot".into(), b"RGBX".to_vec());
        p.val(true, "SOFTWARE\\EA Games\\X", "Install Dir", "C:\\");
        p.exe("C:\\x.exe", 9);
        assert!(GameFind::find(&p).is_empty(), "a whole drive is never walked");
    }

    #[test]
    fn an_anti_cheat_game_is_refused_by_name_and_by_its_folder() {
        let _g = crate::base::hooks::static_hooks();
        GameFind::set_last(GameFind::find(&pc()));
        assert!(GameFind::refused("shooter.exe").is_some());
        assert!(GameFind::refused("VALORANT-Win64-Shipping.exe").is_some());
        assert_eq!(None, GameFind::refused("hollow_knight.exe"));
        assert_eq!(None, GameFind::refused("cs2.exe"));
        GameFind::set_last(Vec::new());
        assert_eq!(None, GameFind::refused("shooter.exe"));
    }
}
