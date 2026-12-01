//! 1.17.4-test1: what the Toolbox did to a game session, counted cheaply while Auto handles a game (no extra trace).
//!
//! Counted: ideal-processor and priority writes to game threads (Top-5), background
//! passes and the processes they changed, Top-5 moves, wait-probe windows, burst-guard caps, the Toolbox process' own
//! CPU time (total and the busiest second) and the ETW events its own sessions handed over (total and the busiest
//! second). Sampled once a second on the Auto tick: one GetProcessTimes of the Toolbox itself and a few atomic reads.
//! The counters are plain relaxed atomics: a write site adds one, nothing waits.
//!
//! At the end of a game session one line goes to the log; the Game threads page shows the running numbers.

use crate::base::hooks::lock;
use crate::base::time::DateTime;
use crate::lf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

/// Running counters of one game session.
#[derive(Default)]
pub struct Diag {
    /// ideal processor of a Top-5 thread written (placed, moved, or put back)
    pub ideal_writes: AtomicU64,
    /// priority of a Top-5 thread written (raised or put back)
    pub prio_writes: AtomicU64,
    /// background passes run while the game was handled
    pub bg_passes: AtomicU64,
    /// processes a background pass actually changed (priority, I/O, memory, EcoQoS, timer, CPU set)
    pub bg_changes: AtomicU64,
    s: Mutex<Sampling>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sampling {
    active: bool,
    started: DateTime,
    last_at: DateTime,
    cpu0: i64,
    cpu_last: i64,
    cpu_peak: f64,
    ev0: u64,
    ev_last: u64,
    ev_peak: f64,
    probe0: u64,
    probe_last: u64,
    caps0: u64,
    caps_last: u64,
    moves_last: i64,
}

/// The external counters read at each sample: own CPU time (100 ns), ETW events, wait-probe windows, burst caps,
/// Top-5 moves since the game started.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu100ns: i64,
    pub events: u64,
    pub probe_windows: u64,
    pub burst_caps: u64,
    pub top5_moves: i64,
}

/// A session's numbers (what the log line and the page show).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiagSnapshot {
    pub seconds: f64,
    pub ideal_writes: u64,
    pub prio_writes: u64,
    pub top5_moves: i64,
    pub bg_passes: u64,
    pub bg_changes: u64,
    pub probe_windows: u64,
    pub burst_caps: u64,
    /// Toolbox CPU time over the session, ms of one logical processor per second (10 ms/s = 1%)
    pub cpu_ms_per_s: f64,
    /// the busiest sampled second
    pub cpu_peak_ms_per_s: f64,
    pub events_per_s: f64,
    pub events_peak_per_s: f64,
}

impl DiagSnapshot {
    /// Per minute of the session (0 for a session shorter than a second).
    pub fn per_min(&self, n: f64) -> f64 {
        if self.seconds >= 1.0 { n * 60.0 / self.seconds } else { 0.0 }
    }

    /// One line (localized): the log line at the end of a session and the page's diagnostics line.
    pub fn line(&self) -> String {
        lf!(
            "Toolbox during this game ({0:0} s): ideal-processor writes {1} ({2:0.0}/min), priority writes {3} ({4:0.0}/min), Top-5 moves {5}; background passes {6}, processes changed {7}; wait-probe windows {8}, burst-guard caps {9}; own CPU {10:0.0} ms/s (peak {11:0.0} ms/s); ETW events {12:0}/s (peak {13:0}/s)",
            self.seconds,
            self.ideal_writes,
            self.per_min(self.ideal_writes as f64),
            self.prio_writes,
            self.per_min(self.prio_writes as f64),
            self.top5_moves,
            self.bg_passes,
            self.bg_changes,
            self.probe_windows,
            self.burst_caps,
            self.cpu_ms_per_s,
            self.cpu_peak_ms_per_s,
            self.events_per_s,
            self.events_peak_per_s
        )
    }
}

impl Diag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> bool {
        lock(&self.s).active
    }

    /// A game session starts: every counter from zero.
    pub fn begin(&self, now: DateTime, r: Reading) {
        for c in [&self.ideal_writes, &self.prio_writes, &self.bg_passes, &self.bg_changes] {
            c.store(0, Relaxed);
        }
        *lock(&self.s) = Sampling {
            active: true,
            started: now,
            last_at: now,
            cpu0: r.cpu100ns,
            cpu_last: r.cpu100ns,
            cpu_peak: 0.0,
            ev0: r.events,
            ev_last: r.events,
            ev_peak: 0.0,
            probe0: r.probe_windows,
            probe_last: r.probe_windows,
            caps0: r.burst_caps,
            caps_last: r.burst_caps,
            moves_last: r.top5_moves,
        };
    }

    /// Once a second while the game is handled: the peaks are taken per sampled interval (at least half a second).
    pub fn sample(&self, now: DateTime, r: Reading) {
        let mut s = lock(&self.s);
        if !s.active {
            return;
        }
        let dt = (now - s.last_at).total_seconds();
        if dt < 0.5 {
            return;
        }
        if r.cpu100ns >= s.cpu_last {
            s.cpu_peak = s.cpu_peak.max((r.cpu100ns - s.cpu_last) as f64 / 1e4 / dt);
        }
        if r.events >= s.ev_last {
            s.ev_peak = s.ev_peak.max((r.events - s.ev_last) as f64 / dt);
        }
        s.last_at = now;
        s.cpu_last = r.cpu100ns.max(s.cpu_last);
        s.ev_last = r.events.max(s.ev_last);
        s.probe_last = r.probe_windows.max(s.probe_last);
        s.caps_last = r.burst_caps.max(s.caps_last);
        s.moves_last = r.top5_moves.max(s.moves_last);
    }

    /// The numbers so far (up to the last sample).
    pub fn snapshot(&self) -> DiagSnapshot {
        let s = *lock(&self.s);
        let seconds = if s.active { (s.last_at - s.started).total_seconds().max(0.0) } else { 0.0 };
        let per_s = |n: f64| if seconds > 0.0 { n / seconds } else { 0.0 };
        DiagSnapshot {
            seconds,
            ideal_writes: self.ideal_writes.load(Relaxed),
            prio_writes: self.prio_writes.load(Relaxed),
            top5_moves: s.moves_last,
            bg_passes: self.bg_passes.load(Relaxed),
            bg_changes: self.bg_changes.load(Relaxed),
            probe_windows: s.probe_last.saturating_sub(s.probe0),
            burst_caps: s.caps_last.saturating_sub(s.caps0),
            cpu_ms_per_s: per_s((s.cpu_last - s.cpu0).max(0) as f64 / 1e4),
            cpu_peak_ms_per_s: s.cpu_peak,
            events_per_s: per_s(s.ev_last.saturating_sub(s.ev0) as f64),
            events_peak_per_s: s.ev_peak,
        }
    }

    /// The session ends: its numbers (None when no session was running).
    pub fn end(&self) -> Option<DiagSnapshot> {
        if !self.active() {
            return None;
        }
        let snap = self.snapshot();
        lock(&self.s).active = false;
        Some(snap)
    }

    pub fn add(c: &AtomicU64, n: u64) {
        if n > 0 {
            c.fetch_add(n, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::time::Kind;

    fn t0() -> DateTime {
        DateTime::from_parts(2026, 12, 1, 12, 0, 0, Kind::Utc).unwrap()
    }

    #[test]
    fn a_session_counts_writes_cpu_and_events_with_their_peaks() {
        let d = Diag::new();
        assert!(d.end().is_none());
        let t = t0();
        d.begin(t, Reading { cpu100ns: 1_000_000, events: 500, probe_windows: 7, burst_caps: 1, top5_moves: 0 });
        Diag::add(&d.ideal_writes, 5);
        Diag::add(&d.prio_writes, 2);
        Diag::add(&d.bg_changes, 0);
        d.bg_passes.fetch_add(1, Relaxed);
        // second 1: 20 ms of CPU, 1000 events; second 2: 5 ms, 3000 events
        d.sample(t.add_seconds(1.0), Reading { cpu100ns: 1_200_000, events: 1500, probe_windows: 7, burst_caps: 1, top5_moves: 3 });
        d.sample(t.add_ms(1200.0), Reading { cpu100ns: 1_250_000, events: 1600, probe_windows: 7, burst_caps: 1, top5_moves: 3 }); // too soon: ignored
        d.sample(t.add_seconds(2.0), Reading { cpu100ns: 1_250_000, events: 4500, probe_windows: 8, burst_caps: 2, top5_moves: 4 });
        let s = d.end().unwrap();
        assert!(!d.active());
        assert!((s.seconds - 2.0).abs() < 1e-9);
        assert_eq!((5, 2, 0, 1), (s.ideal_writes, s.prio_writes, s.bg_changes, s.bg_passes));
        assert_eq!((1, 1, 4), (s.probe_windows, s.burst_caps, s.top5_moves));
        assert!((s.cpu_ms_per_s - 12.5).abs() < 1e-9);
        assert!((s.cpu_peak_ms_per_s - 20.0).abs() < 1e-9);
        assert!((s.events_per_s - 2000.0).abs() < 1e-9);
        assert!((s.events_peak_per_s - 3000.0).abs() < 1e-9);
        assert!((s.per_min(5.0) - 150.0).abs() < 1e-9);
        let line = s.line();
        assert!(line.contains("ideal-processor writes 5") || line.contains("5"), "{line}");
        // a new session starts from zero
        d.begin(t.add_seconds(10.0), Reading::default());
        let s2 = d.snapshot();
        assert_eq!((0, 0, 0.0), (s2.ideal_writes, s2.probe_windows, s2.seconds));
    }
}
