//! Compose the offline tidal cache, tree projection and cached schedule refresh plan.

use html_fixed_selectors::storage::Tree;
use html_ingress_utf8::{DecodeError, DecodeLimits, HtmlByteSource, decode};
use ospi_school_window::{OffsetSource, Zone};
use std::sync::Arc;
use wsf_tide_cache::{self as cache, Cache, Failure, FetchId, Request, Step};
use wsf_tide_projection::{self as tide, Cancellation, ResolvedHref};
use wsf_tide_schedule::{self as schedule, Sailing, route_allowed};
use wsf_tide_slot::{self as slot, Input, Projection, Route, Vessel};

pub type Rows = Vec<Cancellation>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub bytes: DecodeLimits,
    pub rows: tide::Limits,
    pub max_pending: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalFailure {
    Decode(DecodeError),
    Extraction(tide::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyState {
    Ready,
    Held(LocalFailure),
}

pub struct Flow {
    cache: Cache<Rows>,
    limits: Limits,
}

impl Flow {
    // make one cache with distinct received, projected and in-flight limits
    pub fn new(limits: Limits) -> Self {
        Self {
            cache: Cache::new(limits.max_pending),
            limits,
        }
    }

    // guard the route before consulting cache freshness or starting work
    pub fn begin(
        &mut self,
        now_ms: i64,
        departure: &str,
        arrival: &str,
    ) -> Result<Option<Request<Rows>>, cache::Error> {
        // represent the original unsupported-route return without consulting the cache
        if !route_allowed(departure, arrival) {
            return Ok(None);
        }
        self.cache.request(now_ms).map(Some)
    }

    // pass the known header outcome through the guarded transport transition
    pub fn headers(&mut self, id: FetchId, status: Result<u16, ()>) -> Result<Step, cache::Error> {
        self.cache.headers(id, status)
    }

    // withdraw a locally rejected candidate without relabeling it as a provider result
    fn hold(&mut self, id: FetchId, why: LocalFailure) -> Result<BodyState, cache::Error> {
        self.cache.parse(id, Err(()))?;
        // the private parse terminal only closes admission for the rejected attempt
        match self.cache.retire(id)? {
            Err(Failure::Parse) => Ok(BodyState::Held(why)),
            _ => unreachable!("exact rejected parse was retired"),
        }
    }

    // decode the body and obtain a parsed document before publishing any extracted rows
    pub fn receive<L: ResolvedHref>(
        &mut self,
        id: FetchId,
        body: Result<&[u8], ()>,
        offset: &impl OffsetSource,
        now_ms: i64,
        parse: impl FnOnce(&str) -> Result<(Tree, L), ()>,
    ) -> Result<BodyState, cache::Error> {
        // a failed body settles the provider error without invoking the parser
        let bytes = match body {
            Ok(bytes) => {
                self.cache.body(id, Ok(()))?;
                bytes
            }
            Err(()) => {
                self.cache.body(id, Err(()))?;
                return Ok(BodyState::Ready);
            }
        };
        let decoded = match decode(bytes, HtmlByteSource::FetchBodyText, self.limits.bytes) {
            Ok(decoded) => decoded,
            Err(error) => return self.hold(id, LocalFailure::Decode(error)),
        };
        let (tree, links) = match parse(&decoded) {
            Ok(document) => document,
            Err(()) => {
                self.cache.parse(id, Err(()))?;
                return Ok(BodyState::Ready);
            }
        };
        let rows = match tide::extract(&tree, offset, now_ms, &links, self.limits.rows) {
            Ok(rows) => rows,
            Err(error) => return self.hold(id, LocalFailure::Extraction(error)),
        };
        self.cache.parse(id, Ok(Arc::new(rows)))?;
        Ok(BodyState::Ready)
    }

    // deliver an ordinary settled outcome; a local hold is already retired
    pub fn retire(&mut self, id: FetchId) -> Result<Result<Arc<Rows>, Failure>, cache::Error> {
        self.cache.retire(id)
    }

    // preserve the canonical reset's detach-without-cancel semantics
    pub fn reset(&mut self) {
        self.cache.reset();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshError {
    Filter(schedule::Error),
    Slot(slot::Error),
    Allocation,
}

pub struct Schedule<'a> {
    pub date: &'a str,
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub zone: Zone<'a>,
    pub vessels: &'a [Vessel<'a>],
    pub routes: &'a [Route<'a>],
    pub slots: &'a [f64],
}

#[derive(Debug, Eq, PartialEq)]
pub enum Refresh<T> {
    Unchanged,
    ProviderFailure(Failure),
    Planned(T),
}

// feed only borrowed field views into the previously verified direction and date comparison
pub fn select(
    rows: &[Cancellation],
    date: &str,
    dep: &str,
    arr: &str,
    offset: &impl OffsetSource,
    limit: usize,
) -> Result<Vec<usize>, RefreshError> {
    // unsupported routes need neither a row allocation nor offset lookup
    if !route_allowed(dep, arr) {
        return Ok(Vec::new());
    }
    // reject excess source rows before building the borrowed view
    if rows.len() > limit {
        return Err(RefreshError::Filter(schedule::Error::Limit));
    }
    let mut view = Vec::new();
    view.try_reserve_exact(rows.len())
        .map_err(|_| RefreshError::Allocation)?;
    view.extend(rows.iter().map(|row| Sailing {
        departure_id: row.departure_id,
        arrival_id: row.arrival_id,
        epoch_seconds: row.epoch_seconds,
    }));
    schedule::filter(offset, date, dep, arr, &view, limit).map_err(RefreshError::Filter)
}

// produce a cached refresh plan only when the supported lookup yielded data
pub fn plan_cached_refresh<T>(
    result: Result<&[Cancellation], Failure>,
    input: Schedule<'_>,
    offset: &impl OffsetSource,
    now: impl FnMut() -> i64,
    limit: usize,
    consume: impl FnOnce(Projection<'_>) -> T,
) -> Result<Refresh<T>, RefreshError> {
    // the unsupported route cannot return a provider failure to the original caller
    if !route_allowed(input.departure_id, input.arrival_id) {
        return Ok(Refresh::Unchanged);
    }
    let rows = match result {
        Ok(rows) => rows,
        Err(error) => return Ok(Refresh::ProviderFailure(error)),
    };
    let kept = select(
        rows,
        input.date,
        input.departure_id,
        input.arrival_id,
        offset,
        limit,
    )?;
    // the cached refresh does not update or save an empty cancellation set
    if kept.is_empty() {
        return Ok(Refresh::Unchanged);
    }
    let mut cancellations = Vec::new();
    cancellations
        .try_reserve_exact(kept.len())
        .map_err(|_| RefreshError::Allocation)?;
    cancellations.extend(kept.into_iter().map(|index| {
        let row = &rows[index];
        slot::Cancellation {
            time: row.epoch_seconds as f64,
            departure_id: row.departure_id,
            arrival_id: row.arrival_id,
            vessel_id: row.vessel_id.as_deref(),
            vessel_name: row.vessel_name.as_deref(),
            position: row.vessel_position,
        }
    }));
    let projected = slot::project(
        Input {
            zone: input.zone,
            terminal_id: input.departure_id,
            mate_id: input.arrival_id,
            vessels: input.vessels,
            routes: input.routes,
            slots: input.slots,
            cancellations: &cancellations,
        },
        offset,
        now,
        limit,
    )
    .map_err(RefreshError::Slot)?;
    // keep the borrowed plan inside the lifetime of its local adapter
    Ok(Refresh::Planned(consume(projected)))
}

#[cfg(test)]
#[path = "wsf_tide_flow_tests.rs"]
mod tests;
