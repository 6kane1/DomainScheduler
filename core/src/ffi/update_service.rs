//! Port of UpdateService.cs (and the decisions of its UpdateCard): update checks one minute after start and then
//! once a day (an hour after a failed check), only while the setting "CheckUpdates" is on (default on). Nothing is
//! installed by itself: the home page and the About page show a card, the tray says it once per version, and the
//! person presses "Update". While a game is running (Auto active) nothing is shown or installed.
//! C# ran the state on the UI thread; here it is one lock, and `Changed` is a state version bump.

use super::state;
use crate::base::app_log::{AppLog, Sev};
use crate::base::hooks::lock;
use crate::base::l::L;
use crate::base::settings::Settings;
use crate::base::time::{DateTime, TimeSpan};
use crate::lf;
use crate::system::updater::{AppVersion, TesterKey, UpdateCheck, UpdateFile, Updater};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The playbook's download page on the website (the language Toolbox speaks).
pub const SITE_EN: &str = "https://6kane1.github.io/DomainOS/index.html#download";
pub const SITE_RU: &str = "https://6kane1.github.io/DomainOS/ru/index.html#download";

/// `App.InstallUpdate(content, version, failed)`.
pub type InstallFn = dyn Fn(Vec<u8>, String, Box<dyn Fn(String) + Send + Sync>) + Send + Sync;

#[derive(Default)]
struct St {
    last: Option<UpdateCheck>,
    last_at: Option<DateTime>,
    checking: bool,
    busy: Option<String>,
    error: Option<String>,
    playbook_file: Option<String>,
    poked_in_game: bool,
    /// The download that runs now (`cancel`).
    cancel: Option<Arc<AtomicBool>>,
}

pub struct UpdateService {
    st: Mutex<St>,
    in_game: Arc<dyn Fn() -> bool + Send + Sync>,
    notice: Arc<dyn Fn(&str) + Send + Sync>,
    install: Arc<InstallFn>,
}

static INSTANCE: OnceLock<Arc<UpdateService>> = OnceLock::new();

fn fire() {
    state::bump();
}

impl UpdateService {
    /// `UpdateService.Instance`.
    pub fn instance() -> Option<Arc<UpdateService>> {
        INSTANCE.get().cloned()
    }

    pub fn enabled() -> bool {
        Settings::get_bool_or("CheckUpdates", true)
    }

    /// Creates the instance and its timer (first tick after a minute, then every 10 minutes).
    pub fn new(in_game: Arc<dyn Fn() -> bool + Send + Sync>, notice: Arc<dyn Fn(&str) + Send + Sync>, install: Arc<InstallFn>, start_timer: bool) -> Arc<UpdateService> {
        let s = Arc::new(UpdateService { st: Mutex::new(St::default()), in_game, notice, install });
        let _ = INSTANCE.set(s.clone());
        if start_timer {
            if let Ok(exe) = std::env::current_exe() {
                Updater::clean_new(&exe); // of an update that was cut off
            }
            let me = Arc::downgrade(&s);
            let _ = std::thread::Builder::new().name("update-timer".into()).spawn(move || {
                crate::native::self_threads::SelfThreads::register(crate::base::l::L::n("update timer"));
                let mut every = Duration::from_secs(60);
                loop {
                    std::thread::sleep(every);
                    every = Duration::from_secs(600);
                    let Some(s) = me.upgrade() else { return };
                    s.tick();
                }
            });
        }
        s
    }

    pub fn in_game(&self) -> bool {
        (self.in_game)()
    }

    pub fn checking(&self) -> bool {
        lock(&self.st).checking
    }

    fn tick(self: &Arc<Self>) {
        if !Self::enabled() || self.checking() {
            return;
        }
        // A failed check (no network yet, the site down) is tried again after an hour, not a day.
        let (due, _) = {
            let st = lock(&self.st);
            let every = if st.last.as_ref().and_then(|l| l.error.as_ref()).is_some() { TimeSpan::from_hours(1.0) } else { TimeSpan::from_hours(24.0) };
            let due = match st.last_at {
                None => true,
                Some(at) => DateTime::now() - at >= every,
            };
            (due, ())
        };
        if due {
            self.check_now();
        } else {
            self.notify_if_due();
        }
    }

    pub fn check_now(self: &Arc<Self>) {
        {
            let mut st = lock(&self.st);
            if st.checking {
                return;
            }
            st.checking = true;
            st.error = None;
        }
        fire();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            let r = Updater::check();
            {
                let mut st = lock(&me.st);
                st.checking = false;
                st.last_at = Some(DateTime::now());
                if let Some(e) = &r.error {
                    st.error = Some(e.clone());
                    AppLog::add_sev(lf!("Update check: {0}", e), Sev::Info);
                }
                st.last = Some(r);
            }
            fire();
            me.notify_if_due();
        });
    }

    /// The tray says it once per version (Toolbox and the playbook each), and never during a game.
    fn notify_if_due(&self) {
        if self.in_game() {
            return;
        }
        let (t, p) = {
            let st = lock(&self.st);
            (st.last.as_ref().and_then(|l| l.toolbox.clone()), st.last.as_ref().and_then(|l| l.playbook.clone()))
        };
        if let Some(t) = t {
            if Settings::get("UpdateNotified") != t.version {
                let _ = Settings::set("UpdateNotified", &t.version);
                (self.notice)(&lf!("Toolbox {0} is available. Open the program to see what is new.", AppVersion::describe(Some(&t.version))));
            }
        }
        if let Some(p) = p {
            if Settings::get("PlaybookNotified") != p.version {
                let _ = Settings::set("PlaybookNotified", &p.version);
                (self.notice)(&lf!("Domain OS playbook {0} is out. Download it from the website or from Toolbox's home page.", &p.version));
            }
        }
    }

    /// The "Cancel" of a running download: the card is free at once, the worker stops at its next chunk (at the latest
    /// after `Updater::STALL`) and changes nothing. False when no download runs.
    pub fn cancel(&self) -> bool {
        let mut st = lock(&self.st);
        let Some(c) = st.cancel.take() else { return false };
        c.store(true, Ordering::SeqCst);
        st.busy = None;
        st.error = None;
        drop(st);
        fire();
        true
    }

    /// A download begins: its cancel flag, and the progress callback that goes silent once it is cancelled.
    fn begin_download(self: &Arc<Self>, st: &mut St) -> (Arc<AtomicBool>, impl Fn(f64)) {
        let cancel = Arc::new(AtomicBool::new(false));
        st.cancel = Some(cancel.clone());
        st.busy = Some(L::t("Downloading…").to_string());
        st.error = None;
        let (me, c) = (self.clone(), cancel.clone());
        (cancel, move |p: f64| {
            let mut st = lock(&me.st);
            if !c.load(Ordering::SeqCst) {
                st.busy = Some(lf!("Downloading {0} %", (p * 100.0) as i32));
                drop(st);
                fire();
            }
        })
    }

    /// The bytes are there: from here on nothing can be cancelled. False: it was cancelled in the meantime.
    fn end_download(&self, cancel: &AtomicBool) -> bool {
        let mut st = lock(&self.st);
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        st.cancel = None;
        true
    }

    fn close_game_first() -> String {
        L::t("Close the game first: Toolbox does not update while a game is running.").to_string()
    }

    pub fn install_toolbox(self: &Arc<Self>) {
        let t = {
            let st = lock(&self.st);
            let t = st.last.as_ref().and_then(|l| l.toolbox.clone());
            if t.is_none() || st.busy.is_some() {
                return;
            }
            t
        };
        let Some(t) = t else { return };
        if self.in_game() {
            lock(&self.st).error = Some(Self::close_game_first());
            fire();
            return;
        }
        let (cancel, progress) = self.begin_download(&mut lock(&self.st));
        fire();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("update-download".into()).spawn(move || {
            // Checked in memory; these exact bytes become the program file (nothing is read back from disk).
            let r = Updater::download_with(&t, Some(&progress), Some(&cancel));
            if !me.end_download(&cancel) {
                return;
            }
            match r {
                Ok(content) => {
                    if me.in_game() {
                        let mut st = lock(&me.st);
                        st.busy = None;
                        st.error = Some(Self::close_game_first());
                        drop(st);
                        fire();
                        return;
                    }
                    lock(&me.st).busy = Some(L::t("Installing…").to_string());
                    fire();
                    let m3 = me.clone();
                    (me.install)(
                        content,
                        t.version.clone(),
                        Box::new(move |err: String| {
                            let mut st = lock(&m3.st);
                            st.busy = None;
                            st.error = Some(err);
                            drop(st);
                            fire();
                        }),
                    );
                }
                Err(e) => {
                    {
                        let mut st = lock(&me.st);
                        st.busy = None;
                        st.error = Some(e.clone());
                    }
                    AppLog::add_sev(lf!("Update: {0}", e), Sev::Warn);
                    fire();
                }
            }
        });
    }

    /// Domain OS is downloaded and checked. 2.1.2: it is Domain OS Setup, started from the state folder (administrators
    /// only) after the SHA-256 check; Setup shows the update and installs it with the options of last time. An old
    /// .apbx entry is shown in Explorer for AME Wizard.
    pub fn download_playbook(self: &Arc<Self>) {
        let p = {
            let st = lock(&self.st);
            let p = st.last.as_ref().and_then(|l| l.playbook.clone());
            if p.is_none() || st.busy.is_some() {
                return;
            }
            p
        };
        let Some(p) = p else { return };
        let (cancel, progress) = self.begin_download(&mut lock(&self.st));
        fire();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("playbook-download".into()).spawn(move || {
            let r = Updater::download_with(&p, Some(&progress), Some(&cancel));
            if !me.end_download(&cancel) {
                return;
            }
            let name = if p.setup { "DomainOS-Setup.exe".to_string() } else { format!("Domain-OS-{}.apbx", p.version) };
            let r = r.and_then(|data| Updater::write_new(&data, &name, None).map_err(|e| e.message().to_string()));
            match r {
                Ok(file) => {
                    // 1.17.3: the checked file stays in the state folder (Updates, hidden); a copy goes to the user's
                    // Downloads, where people look for it and AME Wizard can open it. Nothing in Downloads is deleted or
                    // overwritten: a name already taken by another file gets " (2)", " (3)"...
                    let f = Self::copy_to_downloads(&file, &name).unwrap_or_else(|| file.to_string_lossy().into_owned());
                    {
                        let mut st = lock(&me.st);
                        st.busy = None;
                        st.playbook_file = Some(f.clone());
                    }
                    fire();
                    if p.setup {
                        // the checked copy in the state folder, not the one in Downloads
                        if let Err(e) = super::win::shell_open(&file.to_string_lossy(), None) {
                            AppLog::add_sev(lf!("Update: Domain OS Setup did not start ({0})", e), Sev::Warn);
                            Self::show_file(&f);
                        }
                    } else {
                        Self::show_file(&f);
                    }
                }
                Err(e) => {
                    let mut st = lock(&me.st);
                    st.busy = None;
                    st.error = Some(e);
                    drop(st);
                    fire();
                }
            }
        });
    }

    pub fn show_file(file: &str) {
        super::win::show_in_explorer(file);
    }

    /// Copies the downloaded playbook to Downloads; the path of the copy, None when Downloads is not available or the
    /// copy failed (then the state-folder file is shown). A file with the same name and the same bytes is reused.
    fn copy_to_downloads(src: &std::path::Path, name: &str) -> Option<String> {
        let data = std::fs::read(src).ok()?;
        Self::put_in_downloads(name, &data)
    }

    /// Writes `data` as a new file `name` in the user's Downloads (a file with the same name and the same bytes is
    /// reused, another one gets " (2)", " (3)" ...); the path, None when Downloads is missing, is a link or the write
    /// failed. 2.1.1-test5: also the settings file of Toolbox (pages::transfer).
    pub fn put_in_downloads(name: &str, data: &[u8]) -> Option<String> {
        let dir = super::win::downloads_dir();
        if dir.is_empty() {
            return None;
        }
        Self::put_in(std::path::Path::new(&dir), name, data)
    }

    /// `put_in_downloads` for a given folder of the user.
    pub fn put_in(dir: &std::path::Path, name: &str, data: &[u8]) -> Option<String> {
        if !dir.is_dir() {
            return None;
        }
        // Toolbox runs as administrator and Downloads belongs to the standard user (THREATMODEL T1): a Downloads that is
        // a link (symlink or junction) to somewhere else is not written to; CREATE_NEW below never follows a planted
        // link at the file name either.
        let md = std::fs::symlink_metadata(dir).ok()?;
        if md.file_type().is_symlink() {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if md.file_attributes() & 0x400 != 0 {
                return None; // FILE_ATTRIBUTE_REPARSE_POINT
            }
        }
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        for i in 1..100 {
            let n = if i == 1 { name.to_string() } else { format!("{} ({}).{}", stem, i, ext) };
            let t = dir.join(&n);
            match std::fs::read(&t) {
                Ok(old) if old == *data => return Some(t.to_string_lossy().into_owned()),
                Ok(_) => continue,
                Err(_) => {}
            }
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&t).ok()?;
            use std::io::Write;
            if f.write_all(data).and_then(|_| f.sync_all()).is_err() {
                drop(f);
                let _ = std::fs::remove_file(&t);
                return None;
            }
            return Some(t.to_string_lossy().into_owned());
        }
        None
    }

    pub fn playbook_file(&self) -> Option<String> {
        lock(&self.st).playbook_file.clone()
    }

    /// Auto changed: the cards are redrawn only when a game started or ended (they hide or show the Update button).
    pub fn poke(&self) {
        let g = self.in_game();
        {
            let mut st = lock(&self.st);
            if g == st.poked_in_game {
                return;
            }
            st.poked_in_game = g;
        }
        fire();
    }

    fn notes(f: &UpdateFile) -> String {
        let n = if L::lang() == "ru" && !f.notes_ru.is_empty() { &f.notes_ru } else { &f.notes_en };
        let chars: Vec<char> = n.chars().collect();
        // C# n[..600] counts UTF-16 units; the notes are plain text where both agree.
        if n.encode_utf16().count() > 600 {
            let mut out = String::new();
            let mut units = 0;
            for c in chars {
                if units + c.len_utf16() > 600 {
                    break;
                }
                units += c.len_utf16();
                out.push(c);
            }
            out + "…"
        } else {
            n.clone()
        }
    }

    /// UpdateCard.Refresh as data (see dos_core.h, get "update"). `prev`: the ".prev" file exists.
    pub fn card(&self, prev: bool) -> Value {
        let in_game = self.in_game();
        let st = lock(&self.st);
        let t = st.last.as_ref().and_then(|l| l.toolbox.clone());
        let p = st.last.as_ref().and_then(|l| l.playbook.clone());
        let chan = if AppVersion::is_test() { L::t("Test: every new test build and every stable release") } else { L::t("Stable: only checked releases") };
        let toolbox = t.as_ref().map(|t| {
            json!({
                "title": lf!("Toolbox {0} is available", AppVersion::describe(Some(&t.version))),
                "notes": Self::notes(t),
                "can_update": st.busy.is_none() && !in_game,
                "note": if in_game { Self::close_game_first() } else { L::t("Toolbox puts back what it changed, closes and starts the new version. If the new one does not start, the previous version comes back by itself.").to_string() },
            })
        });
        let playbook = p.as_ref().map(|p| {
            json!({
                "title": if p.setup { lf!("Domain OS {0} is available", &p.version) } else { lf!("Domain OS playbook {0} is available", &p.version) },
                "notes": Self::notes(p),
                "setup": p.setup,
                "file": st.playbook_file,
                "note": if p.setup && st.playbook_file.is_some() {
                    L::t("Downloaded and checked. Domain OS Setup is open: press Update there, your options stay.")
                } else if p.setup {
                    L::t("Toolbox downloads Domain OS Setup, checks it and starts it. Setup installs the update with your options.")
                } else if st.playbook_file.is_some() {
                    L::t("Downloaded and checked. Open it with AME Wizard and press Install, the same way as the first time.")
                } else {
                    L::t("The playbook is not installed by Toolbox: download the file here (it is checked) or from the website, then install it with AME Wizard.")
                },
            })
        });
        let when = if st.checking {
            L::t("Checking…").to_string()
        } else {
            match st.last_at {
                None => L::t("Not checked yet").to_string(),
                Some(at) => {
                    if t.is_none() && p.is_none() && st.error.is_none() {
                        lf!("Up to date · checked {0:t}", at)
                    } else {
                        lf!("Checked {0:t}", at)
                    }
                }
            }
        };
        json!({
            "installed": AppVersion::display(),
            "available": t.as_ref().map(|t| AppVersion::describe(Some(&t.version))).unwrap_or_default(),
            "playbook_available": p.as_ref().map(|p| p.version.clone()).unwrap_or_default(),
            "show_home": (t.is_some() || p.is_some()) && !in_game,
            "this_text": lf!("This is {0} · channel {1}", AppVersion::display(), chan),
            "toolbox": toolbox,
            "playbook": playbook,
            "busy": st.busy,
            // 2.1.1-test7: do "update_cancel" stops the download that runs
            "can_cancel": st.cancel.is_some(),
            "error": st.error.as_ref().map(|e| L::t(e).to_string()),
            "when": when,
            "prev": prev,
            "in_game": in_game,
            "enabled": Self::enabled(),
        })
    }
}

/// UpdatePage.TesterCard's Show(): the key, the channel and the state text.
pub fn tester_json() -> Value {
    let key = TesterKey::current().is_some();
    let on = AppVersion::channel() == "test";
    let state = if on {
        L::t("Test channel on: this PC receives the test builds.")
    } else if key {
        L::t("Key saved, stable releases only: test builds are not offered. A test build already installed stays until a newer stable release comes out.")
    } else {
        L::t("No key: stable channel.")
    };
    json!({
        "key": key,
        "on": on,
        "state": state,
        "channel_visible": key,
        "channel_button": if on { L::t("Stable releases only") } else { L::t("Receive test builds") },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::system::http::{HttpError, Response, Transport, TRANSPORT_HOOK};

    /// A server that gives its bytes only once it is told to.
    struct Slow(Arc<AtomicBool>, usize);
    impl std::io::Read for Slow {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            while !self.0.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let n = b.len().min(self.1);
            b[..n].fill(7);
            self.1 -= n;
            Ok(n)
        }
    }
    impl Transport for Slow {
        fn send(&self, _u: &str, _h: &[(&str, &str)], _f: bool, t: TimeSpan, _a: &str) -> Result<Response, HttpError> {
            assert_eq!(Updater::STALL, t); // a dead connection ends in 30 seconds, not in 30 minutes
            Ok(Response { status: 200, reason: String::new(), content_length: None, location: None, body: Box::new(Slow(self.0.clone(), self.1)) })
        }
    }

    /// 2.1.1-test7: "Cancel" frees the card at once, nothing is installed, and the next download starts anew.
    #[test]
    fn a_running_download_can_be_cancelled() {
        let _g = static_hooks();
        let go = Arc::new(AtomicBool::new(false));
        TRANSPORT_HOOK.set(Some(Arc::new(Slow(go.clone(), 200_000))));
        let installed = Arc::new(AtomicBool::new(false));
        let i2 = installed.clone();
        let s = Arc::new(UpdateService {
            st: Mutex::new(St::default()),
            in_game: Arc::new(|| false),
            notice: Arc::new(|_| {}),
            install: Arc::new(move |_, _, _| i2.store(true, Ordering::SeqCst)),
        });
        assert!(!s.cancel()); // nothing runs
        let data = vec![7u8; 200_000];
        let f = UpdateFile::new("9.9.9", "https://x/y", &Updater::sha256(&data), data.len() as i64, "", "");
        lock(&s.st).last = Some(UpdateCheck { toolbox: Some(f), ..Default::default() });
        s.install_toolbox();
        assert_eq!((json!(true), true), (s.card(false)["can_cancel"].clone(), s.card(false)["busy"].is_string()));
        assert!(s.cancel());
        assert_eq!((json!(false), Value::Null), (s.card(false)["can_cancel"].clone(), s.card(false)["busy"].clone()));
        go.store(true, Ordering::SeqCst); // the old worker gets its data now
        std::thread::sleep(Duration::from_millis(150));
        assert!(!installed.load(Ordering::SeqCst) && s.card(false)["busy"].is_null() && s.card(false)["error"].is_null());
        s.install_toolbox();
        for _ in 0..200 {
            if installed.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        TRANSPORT_HOOK.set(None);
        assert!(installed.load(Ordering::SeqCst));
        assert!(!s.cancel()); // installing cannot be cancelled any more
    }
}
