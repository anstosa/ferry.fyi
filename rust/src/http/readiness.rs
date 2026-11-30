//! Transport-independent web readiness. Scheduler ownership is not an input.

use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProbeId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Probe {
    pub id: ProbeId,
    pub deadline: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadinessPoll {
    Ready(bool),
    StartProbe(Probe),
    WaitForProbe(Probe),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lifecycle {
    Booting,
    Serving,
    Draining,
}

#[derive(Debug)]
pub struct WebReadiness {
    lifecycle: Lifecycle,
    next_id: u64,
    in_flight: Option<Probe>,
    cached: Option<(bool, Instant)>,
}

impl WebReadiness {
    /// Start unavailable and let application initialization release readiness.
    pub const fn new() -> Self {
        Self {
            lifecycle: Lifecycle::Booting,
            next_id: 0,
            in_flight: None,
            cached: None,
        }
    }

    /// Enable checks once without allowing a late startup to undo drain.
    pub fn mark_initialized(&mut self) {
        // allow only the one-way boot transition
        if self.lifecycle == Lifecycle::Booting {
            self.lifecycle = Lifecycle::Serving;
        }
    }

    /// Close web admission and invalidate pending answers before shutdown.
    pub fn mark_draining(&mut self) {
        self.lifecycle = Lifecycle::Draining;
        self.in_flight = None;
        self.cached = None;
    }

    /// Reuse a cached result or give the first caller one probe ticket.
    pub fn poll(&mut self, now: Instant) -> ReadinessPoll {
        // never start database work before initialization or during drain
        if self.lifecycle != Lifecycle::Serving {
            return ReadinessPoll::Ready(false);
        }
        // share the same in-flight probe until its deadline
        if let Some(probe) = self.in_flight {
            // treat deadline expiry as a failed probe
            if self.expire_probe(probe.id, now) {
                return ReadinessPoll::Ready(false);
            }
            return ReadinessPoll::WaitForProbe(probe);
        }
        // cache both failure and success for the node readiness window
        if let Some((ready, cached_at)) = self.cached
            && now.saturating_duration_since(cached_at) < CACHE_TTL
        {
            return ReadinessPoll::Ready(ready);
        }
        // never recycle an identifier that could match a retired probe
        let Some(next_id) = self.next_id.checked_add(1) else {
            return ReadinessPoll::Ready(false);
        };
        // give the initiating caller a timer boundary independent of a later poll
        let Some(deadline) = now.checked_add(PROBE_TIMEOUT) else {
            return ReadinessPoll::Ready(false);
        };
        self.next_id = next_id;
        let probe = Probe {
            id: ProbeId(next_id),
            deadline,
        };
        self.in_flight = Some(probe);
        ReadinessPoll::StartProbe(probe)
    }

    /// Retire the current probe on a timer event without another request.
    pub fn expire_probe(&mut self, id: ProbeId, now: Instant) -> bool {
        // ignore early timers and events for retired probes
        if self
            .in_flight
            .is_some_and(|probe| probe.id == id && now >= probe.deadline)
        {
            self.finish_probe(id, false, now);
            return true;
        }
        false
    }

    /// Accept only the current ticket and fail closed on a late success.
    pub fn finish_probe(&mut self, id: ProbeId, success: bool, now: Instant) -> bool {
        // reject stale completions and callbacks after drain
        let Some(probe) = self.in_flight else {
            return false;
        };
        // keep a replacement probe untouched on an old completion
        if id != probe.id || self.lifecycle != Lifecycle::Serving {
            return false;
        }
        self.in_flight = None;
        let ready = success && now < probe.deadline;
        self.cached = Some((ready, now));
        ready
    }
}

impl Default for WebReadiness {
    /// Start with the same booting state as the explicit constructor.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // extract the only ticket allowed to initiate database work
    fn issued(readiness: &mut WebReadiness, now: Instant) -> Probe {
        let ReadinessPoll::StartProbe(id) = readiness.poll(now) else {
            panic!("expected an uncached probe");
        };
        id
    }

    // verify startup, coalescing, and the exact cache expiration edge
    #[test]
    fn readiness_is_single_flight_and_cached() {
        let mut readiness = WebReadiness::new();
        let start = Instant::now();
        assert_eq!(readiness.poll(start), ReadinessPoll::Ready(false));
        readiness.mark_initialized();
        let probe = issued(&mut readiness, start);
        assert_eq!(readiness.poll(start), ReadinessPoll::WaitForProbe(probe));
        assert!(readiness.finish_probe(probe.id, true, start));
        assert_eq!(
            readiness.poll(start + CACHE_TTL - Duration::from_millis(1)),
            ReadinessPoll::Ready(true)
        );
        assert_ne!(issued(&mut readiness, start + CACHE_TTL).id, probe.id);
    }

    // verify timeout and ensure a late callback cannot renew readiness
    #[test]
    fn timed_out_probe_cannot_publish_a_late_success() {
        let mut readiness = WebReadiness::new();
        readiness.mark_initialized();
        let start = Instant::now();
        let probe = issued(&mut readiness, start);
        let deadline = probe.deadline;
        assert!(!readiness.expire_probe(probe.id, start));
        assert!(readiness.expire_probe(probe.id, deadline));
        assert_eq!(readiness.poll(deadline), ReadinessPoll::Ready(false));
        assert_eq!(readiness.poll(deadline), ReadinessPoll::Ready(false));
        let next = issued(&mut readiness, deadline + CACHE_TTL);
        assert!(!readiness.finish_probe(probe.id, true, deadline + CACHE_TTL));
        assert_eq!(
            readiness.poll(deadline + CACHE_TTL),
            ReadinessPoll::WaitForProbe(next)
        );
    }

    // verify both direct late completion and terminal drain
    #[test]
    fn timeout_and_drain_close_admission() {
        let mut readiness = WebReadiness::new();
        readiness.mark_initialized();
        let start = Instant::now();
        let probe = issued(&mut readiness, start);
        assert!(!readiness.finish_probe(probe.id, true, probe.deadline));
        let later = start + PROBE_TIMEOUT + CACHE_TTL;
        let second = issued(&mut readiness, later);
        readiness.mark_draining();
        readiness.mark_initialized();
        assert!(!readiness.finish_probe(second.id, true, later));
        assert_eq!(readiness.poll(later), ReadinessPoll::Ready(false));
    }
}
