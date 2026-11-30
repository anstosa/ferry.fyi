//! Retain source-equivalent Washington holiday request and result custody.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};

use super::{
    forecast_historical_candidates::ForecastLocalDate, forecast_holiday_years::ForecastHolidayYear,
};

/// Identify a ticket from another cache or one whose request already settled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHolidayCacheError {
    ForeignCache,
    StaleTicket,
    DuplicateSettlement,
}

/// Share one immutable settlement with every caller that joined the request.
#[derive(Clone)]
pub struct ForecastHolidayTicket {
    cache_identity: Arc<()>,
    generation: u64,
    settlement: Arc<OnceLock<BTreeSet<ForecastLocalDate>>>,
    year: ForecastHolidayYear,
}

impl ForecastHolidayTicket {
    /// Return the exact source year key owned by this ticket.
    pub const fn year(&self) -> ForecastHolidayYear {
        self.year
    }

    /// Borrow the final dates only after the joined request has settled.
    pub fn dates(&self) -> Option<&BTreeSet<ForecastLocalDate>> {
        self.settlement.get()
    }
}

/// Distinguish an active effect handle from an immutable cached result.
enum ForecastHolidayCacheState<H> {
    Pending(H),
    Cached,
}

/// Own the current generation and shared settlement for one source year key.
struct ForecastHolidayCacheEntry<H> {
    generation: u64,
    settlement: Arc<OnceLock<BTreeSet<ForecastLocalDate>>>,
    state: ForecastHolidayCacheState<H>,
}

/// Keep successful years indefinitely and coalesce only currently pending requests.
pub struct ForecastHolidayRequestCache<H> {
    entries: BTreeMap<ForecastHolidayYear, ForecastHolidayCacheEntry<H>>,
    identity: Arc<()>,
    next_generation: u64,
}

impl<H> Default for ForecastHolidayRequestCache<H> {
    /// Create one cache identity that cannot be forged by a ticket from another cache.
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            identity: Arc::new(()),
            next_generation: 0,
        }
    }
}

impl<H> ForecastHolidayRequestCache<H> {
    /// Return a cache hit, join an active request, or start one new effect handle.
    pub fn get_or_start(
        &mut self,
        year: ForecastHolidayYear,
        start: impl FnOnce() -> H,
    ) -> ForecastHolidayTicket {
        // cache hits and in-flight joins must not evaluate the start closure
        if let Some(entry) = self.entries.get(&year) {
            return self.ticket(year, entry);
        }
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        let settlement = Arc::new(OnceLock::new());
        self.entries.insert(
            year,
            ForecastHolidayCacheEntry {
                generation,
                settlement: Arc::clone(&settlement),
                state: ForecastHolidayCacheState::Pending(start()),
            },
        );
        ForecastHolidayTicket {
            cache_identity: Arc::clone(&self.identity),
            generation,
            settlement,
            year,
        }
    }

    /// Borrow the effect handle only for the exact active generation named by a ticket.
    pub fn pending_handle(
        &self,
        ticket: &ForecastHolidayTicket,
    ) -> Result<Option<&H>, ForecastHolidayCacheError> {
        let entry = self.validate(ticket)?;
        Ok(match &entry.state {
            ForecastHolidayCacheState::Pending(handle) => Some(handle),
            ForecastHolidayCacheState::Cached => None,
        })
    }

    /// Settle all joined callers, drop the handle, and retain only successful results.
    pub fn finish(
        &mut self,
        ticket: &ForecastHolidayTicket,
        dates: Option<BTreeSet<ForecastLocalDate>>,
    ) -> Result<(), ForecastHolidayCacheError> {
        self.validate_identity(ticket)?;
        let entry = self
            .entries
            .get_mut(&ticket.year)
            .ok_or(ForecastHolidayCacheError::StaleTicket)?;
        // a reused year key must still name this exact request generation and cell
        if entry.generation != ticket.generation
            || !Arc::ptr_eq(&entry.settlement, &ticket.settlement)
        {
            return Err(ForecastHolidayCacheError::StaleTicket);
        }
        // a completed successful request may not be settled a second time
        if matches!(entry.state, ForecastHolidayCacheState::Cached) {
            return Err(ForecastHolidayCacheError::DuplicateSettlement);
        }
        let successful = dates.is_some();
        let dates = dates.unwrap_or_default();
        entry
            .settlement
            .set(dates)
            .map_err(|_| ForecastHolidayCacheError::DuplicateSettlement)?;
        // successful empty results are cached just like every other successful response
        if successful {
            entry.state = ForecastHolidayCacheState::Cached;
        } else {
            // a failed request remains visible to joined tickets but allows an immediate retry
            self.entries.remove(&ticket.year);
        }
        Ok(())
    }

    /// Build a new caller ticket over an already-owned entry without copying any dates.
    fn ticket(
        &self,
        year: ForecastHolidayYear,
        entry: &ForecastHolidayCacheEntry<H>,
    ) -> ForecastHolidayTicket {
        ForecastHolidayTicket {
            cache_identity: Arc::clone(&self.identity),
            generation: entry.generation,
            settlement: Arc::clone(&entry.settlement),
            year,
        }
    }

    /// Reject tickets created by a different single-owner cache.
    fn validate_identity(
        &self,
        ticket: &ForecastHolidayTicket,
    ) -> Result<(), ForecastHolidayCacheError> {
        // pointer identity cannot collide with another live or retained cache ticket
        if !Arc::ptr_eq(&self.identity, &ticket.cache_identity) {
            return Err(ForecastHolidayCacheError::ForeignCache);
        }
        Ok(())
    }

    /// Resolve one exact current cache entry for a read-only ticket operation.
    fn validate(
        &self,
        ticket: &ForecastHolidayTicket,
    ) -> Result<&ForecastHolidayCacheEntry<H>, ForecastHolidayCacheError> {
        self.validate_identity(ticket)?;
        let entry = self
            .entries
            .get(&ticket.year)
            .ok_or(ForecastHolidayCacheError::StaleTicket)?;
        // a failed request can be replaced under the same year before old callers inspect it
        if entry.generation != ticket.generation
            || !Arc::ptr_eq(&entry.settlement, &ticket.settlement)
        {
            return Err(ForecastHolidayCacheError::StaleTicket);
        }
        Ok(entry)
    }
}

#[cfg(test)]
#[path = "forecast_holiday_request_cache_tests.rs"]
mod tests;
