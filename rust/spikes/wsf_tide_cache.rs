//! Preserve the current tidal cache's publication and refresh ownership separately.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

const TTL_MS: i64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FetchId(u64);

impl FetchId {
    // expose the opaque fixture identity without providing a way to mint it
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug)]
pub enum Request<V> {
    Hit(Arc<V>),
    Join(FetchId),
    Start(FetchId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    ReadBody,
    Parse,
    Ready,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Transport,
    Http(u16),
    Body,
    Parse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    UnknownFetch,
    WrongPhase,
    PendingLimit,
    GenerationExhausted,
    Allocation,
}

enum Phase<V> {
    Headers,
    Body,
    Parse,
    Ready(Result<Arc<V>, Failure>),
}

struct Attempt<V> {
    started_at: i64,
    phase: Phase<V>,
}

struct Published<V> {
    started_at: i64,
    value: Arc<V>,
}

pub struct Cache<V> {
    cached: Option<Published<V>>,
    active: Option<FetchId>,
    pending: HashMap<FetchId, Attempt<V>>,
    next: u64,
    max_pending: usize,
}

impl<V> Cache<V> {
    // keep a bounded number of detached attempts that reset can leave outstanding
    pub fn new(max_pending: usize) -> Self {
        Self {
            cached: None,
            active: None,
            pending: HashMap::new(),
            next: 1,
            max_pending,
        }
    }

    // first prefer a fresh publication, only then consider the active attempt
    pub fn request(&mut self, now_ms: i64) -> Result<Request<V>, Error> {
        // a backward wall clock remains fresh in the current subtraction rule
        if let Some(cached) = &self.cached
            && now_ms.saturating_sub(cached.started_at) < TTL_MS
        {
            return Ok(Request::Hit(Arc::clone(&cached.value)));
        }
        // a ready inner result stays joinable until its own outer retirement
        if let Some(active) = self.active {
            return Ok(Request::Join(active));
        }
        // reject excess detached work without interrupting existing waiters
        if self.pending.len() == self.max_pending {
            return Err(Error::PendingLimit);
        }
        let next = self.next.checked_add(1).ok_or(Error::GenerationExhausted)?;
        self.pending.try_reserve(1).map_err(|_| Error::Allocation)?;
        let id = FetchId(self.next);
        self.pending.insert(
            id,
            Attempt {
                started_at: now_ms,
                phase: Phase::Headers,
            },
        );
        self.next = next;
        self.active = Some(id);
        Ok(Request::Start(id))
    }

    // lose the public cache and current join point without canceling existing attempts
    pub fn reset(&mut self) {
        self.cached = None;
        self.active = None;
    }

    // require a transport outcome before allowing a body read
    pub fn headers(&mut self, id: FetchId, status: Result<u16, ()>) -> Result<Step, Error> {
        let attempt = self.pending.get_mut(&id).ok_or(Error::UnknownFetch)?;
        // consume the transport transition only once
        if !matches!(attempt.phase, Phase::Headers) {
            return Err(Error::WrongPhase);
        }
        match status {
            Ok(200..=299) => {
                attempt.phase = Phase::Body;
                Ok(Step::ReadBody)
            }
            Ok(code) => {
                attempt.phase = Phase::Ready(Err(Failure::Http(code)));
                Ok(Step::Ready)
            }
            Err(()) => {
                attempt.phase = Phase::Ready(Err(Failure::Transport));
                Ok(Step::Ready)
            }
        }
    }

    // body success is an admission to the parser, not a cached publication
    pub fn body(&mut self, id: FetchId, result: Result<(), ()>) -> Result<Step, Error> {
        let attempt = self.pending.get_mut(&id).ok_or(Error::UnknownFetch)?;
        // non-ok responses or repeated body completions cannot pass through
        if !matches!(attempt.phase, Phase::Body) {
            return Err(Error::WrongPhase);
        }
        match result {
            Ok(()) => {
                attempt.phase = Phase::Parse;
                Ok(Step::Parse)
            }
            Err(()) => {
                attempt.phase = Phase::Ready(Err(Failure::Body));
                Ok(Step::Ready)
            }
        }
    }

    // a successful original parse publishes even when reset detached this attempt
    pub fn parse(&mut self, id: FetchId, result: Result<Arc<V>, ()>) -> Result<(), Error> {
        let attempt = self.pending.get_mut(&id).ok_or(Error::UnknownFetch)?;
        // validate the order before changing a publication or delivering an outcome
        if !matches!(attempt.phase, Phase::Parse) {
            return Err(Error::WrongPhase);
        }
        let result = result.map_err(|()| Failure::Parse);
        // only successful parses update the value and its original start timestamp
        if let Ok(value) = &result {
            self.cached = Some(Published {
                started_at: attempt.started_at,
                value: Arc::clone(value),
            });
        }
        attempt.phase = Phase::Ready(result);
        Ok(())
    }

    // deliver one settled attempt while only its own finally may clear the active pointer
    pub fn retire(&mut self, id: FetchId) -> Result<Result<Arc<V>, Failure>, Error> {
        // remove only a proven ready entry, leaving incomplete attempts untouched
        let attempt = match self.pending.entry(id) {
            Entry::Occupied(entry) if matches!(entry.get().phase, Phase::Ready(_)) => {
                entry.remove()
            }
            Entry::Occupied(_) => return Err(Error::WrongPhase),
            Entry::Vacant(_) => return Err(Error::UnknownFetch),
        };
        let Phase::Ready(result) = attempt.phase else {
            unreachable!("only a ready attempt was removed");
        };
        // detached older completions must not clear the newer join point
        if self.active == Some(id) {
            self.active = None;
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "wsf_tide_cache_tests.rs"]
mod tests;
