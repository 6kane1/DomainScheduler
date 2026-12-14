//! Driver resets of the graphics card (2.1.1-test2, the undervolt mode's watch), read from the System event log.
//!
//! Two kinds of events (2.1.1-test7):
//! - `Kind::Reset`: the driver was reset: Display 4101 ("Display driver stopped responding and has successfully
//!   recovered", a TDR) and nvlddmkm 153;
//! - `Kind::Error`: any other event of nvlddmkm of level critical or error (13, 14, 109 ...). Those are often the fault
//!   of an application: they stop a value that is being tried, never one that was confirmed.
//!
//! `since(utc, kind)` asks the log once (at the start of Toolbox: did the card reset while Toolbox was not running?);
//! `watch(f)` subscribes to new events, so nothing is polled. One reset writes several events within seconds: the first
//! one opens a group, the callback runs once `GROUP_WAIT` later (the driver is back by then), and what still arrives in
//! the `GROUP_TAIL` after it belongs to the same group. Tests replace the log through `SINCE_HOOK`.

use crate::base::hooks::{lock, Hook};
use crate::base::time::DateTime;
use crate::system::event_log;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Error,
    Reset,
}

/// Tests: the log query (applied time, kind -> one was logged since; Err: the log cannot be read).
pub static SINCE_HOOK: Hook<dyn Fn(DateTime, Kind) -> Result<bool, String> + Send + Sync> = Hook::new();

/// The XPath of the events, with an optional time condition. `Kind::Error` names the resets too (they are errors).
pub fn query(kind: Kind, since: Option<DateTime>) -> String {
    let what = match kind {
        Kind::Reset => "((Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='nvlddmkm'] and EventID=153))",
        Kind::Error => "((Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='nvlddmkm'] and (EventID=153 or Level=1 or Level=2)))",
    };
    match since {
        Some(utc) => {
            let t = utc.to_universal().format("yyyy-MM-ddTHH:mm:ss.fffZ", &crate::base::fmt::Culture::invariant());
            format!("*[System[{} and TimeCreated[@SystemTime>='{}']]]", what, t)
        }
        None => format!("*[System[{}]]", what),
    }
}

/// Whether an event of that kind (for `Kind::Error`: or a reset) was logged after the given time.
pub fn since(utc: DateTime, kind: Kind) -> Result<bool, String> {
    if let Some(h) = SINCE_HOOK.get() {
        return h(utc, kind);
    }
    event_log::any(&query(kind, Some(utc)))
}

/// From the first event of a group to its handling.
pub const GROUP_WAIT: Duration = Duration::from_secs(5);
/// Events this long after the handling still belong to the group.
pub const GROUP_TAIL: Duration = Duration::from_secs(10);

/// The events of one reset as one (pure).
#[derive(Debug, Default)]
pub struct Group {
    open: Option<Kind>,
    handled: Option<(Instant, Kind)>,
    /// Events before this time come from a restart of the card this program asked for.
    quiet_until: Option<Instant>,
}

impl Group {
    pub const fn new() -> Group {
        Group { open: None, handled: None, quiet_until: None }
    }

    /// An event arrived: true when it opens a group (the caller handles it `GROUP_WAIT` later), false when it joins one.
    pub fn arrived(&mut self, kind: Kind, now: Instant) -> bool {
        if self.quiet_until.is_some_and(|t| now < t) {
            return false;
        }
        if let Some(k) = self.open {
            self.open = Some(k.max(kind));
            return false;
        }
        // the tail of the group handled last; a reset after a mere error is news
        if self.handled.is_some_and(|(at, k)| now.duration_since(at) < GROUP_TAIL && kind <= k) {
            return false;
        }
        self.open = Some(kind);
        true
    }

    /// The group is complete: what it was.
    pub fn close(&mut self, now: Instant) -> Option<Kind> {
        let k = self.open.take()?;
        self.handled = Some((now, k));
        Some(k)
    }
}

type Callback = Arc<dyn Fn(Kind) + Send + Sync>;
static CALLBACK: Mutex<Option<Callback>> = Mutex::new(None);
static SUBSCRIBED: Mutex<bool> = Mutex::new(false);
static GROUP: Mutex<Group> = Mutex::new(Group::new());

/// Calls f (on its own thread) once for every group of new events. Subscribed once per run; a later call only replaces
/// the callback. False when the log cannot be watched.
pub fn watch(f: Callback) -> bool {
    *lock(&CALLBACK) = Some(f);
    let mut s = lock(&SUBSCRIBED);
    if *s {
        return true;
    }
    // Two subscriptions, so the kind is known without reading the event: the second one also names every reset, which
    // then only joins the group the first one opened.
    *s = event_log::subscribe(&query(Kind::Reset, None), || fire(Kind::Reset)) && event_log::subscribe(&query(Kind::Error, None), || fire(Kind::Error));
    *s
}

/// This program restarts the graphics card now (a new interrupt pin): what the driver logs in the next seconds is not a
/// driver reset.
pub fn expect_restart() {
    lock(&GROUP).quiet_until = Some(Instant::now() + Duration::from_secs(30));
}

fn fire(kind: Kind) {
    fire_after(kind, GROUP_WAIT);
}

fn fire_after(kind: Kind, wait: Duration) {
    if !lock(&GROUP).arrived(kind, Instant::now()) {
        return;
    }
    let _ = std::thread::Builder::new().name("gpu-tdr".into()).spawn(move || {
        std::thread::sleep(wait);
        let Some(k) = lock(&GROUP).close(Instant::now()) else { return };
        let f = lock(&CALLBACK).clone();
        if let Some(f) = f {
            f(k);
        }
        // the handling itself takes a moment: the tail counts from its end
        if let Some(h) = lock(&GROUP).handled.as_mut() {
            h.0 = Instant::now();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hooks::static_hooks;
    use crate::base::time::Kind as TimeKind;

    #[test]
    fn the_query_names_the_display_reset_and_nvidia_errors() {
        let at = DateTime::from_parts(2026, 12, 10, 18, 5, 0, TimeKind::Utc).unwrap();
        let q = query(Kind::Error, Some(at));
        assert!(q.contains("Provider[@Name='Display'] and EventID=4101"), "{}", q);
        assert!(q.contains("Provider[@Name='nvlddmkm'] and (EventID=153 or Level=1 or Level=2)"), "{}", q);
        assert!(q.contains("TimeCreated[@SystemTime>='2026-12-10T18:05:00.000Z']"), "{}", q);
        assert!(!query(Kind::Error, None).contains("TimeCreated"));
        // a reset is only 4101 and 153: an error of an application (13, 109) is not one
        let q = query(Kind::Reset, None);
        assert!(q.contains("4101") && q.contains("EventID=153") && !q.contains("Level"), "{}", q);
    }

    /// 2.1.1-test7: the 3-4 events of one driver reset are one group, also the ones that arrive after the handling.
    #[test]
    fn the_events_of_one_reset_are_one_group() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut g = Group::new();
        assert!(g.arrived(Kind::Error, t0)); // nvlddmkm 13 first
        assert!(!g.arrived(Kind::Reset, t0)); // 153 and 4101 of the same reset
        assert!(!g.arrived(Kind::Error, s(1)));
        assert_eq!(Some(Kind::Reset), g.close(s(5))); // handled once, as what it was
        assert_eq!(None, g.close(s(5)));
        assert!(!g.arrived(Kind::Reset, s(8))); // its tail
        assert!(g.arrived(Kind::Reset, s(30))); // a new reset
        assert_eq!(Some(Kind::Reset), g.close(s(35)));
        // an error was handled, the reset follows within the tail: that is news
        let mut g = Group::new();
        assert!(g.arrived(Kind::Error, t0));
        assert_eq!(Some(Kind::Error), g.close(s(5)));
        assert!(!g.arrived(Kind::Error, s(6)));
        assert!(g.arrived(Kind::Reset, s(7)));
        // a restart of the card by this program
        let mut g = Group::new();
        g.quiet_until = Some(s(30));
        assert!(!g.arrived(Kind::Reset, s(29)));
        assert!(g.arrived(Kind::Reset, s(30)));
    }

    #[test]
    fn the_callback_runs_once_for_several_events() {
        let _g = static_hooks();
        *lock(&GROUP) = Group::new();
        let seen: Arc<Mutex<Vec<Kind>>> = Default::default();
        let s2 = seen.clone();
        *lock(&CALLBACK) = Some(Arc::new(move |k| lock(&s2).push(k)));
        for k in [Kind::Error, Kind::Reset, Kind::Reset, Kind::Error] {
            fire_after(k, Duration::from_millis(60));
        }
        std::thread::sleep(Duration::from_millis(300));
        fire_after(Kind::Reset, Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(100));
        *lock(&CALLBACK) = None;
        *lock(&GROUP) = Group::new();
        assert_eq!(vec![Kind::Reset], *lock(&seen));
    }
}
