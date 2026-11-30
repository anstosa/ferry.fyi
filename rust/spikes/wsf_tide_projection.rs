//! Tidal cancellation extraction from a published tree without a general selector engine.

use html_fixed_selectors::storage::{NodeId, Tree, TreeError};
use html_fixed_selectors::{
    Selector, closest_row, first_match, has_html_class, text_content, visit_matches,
};
use ospi_school_breaks::Date;
use ospi_school_window::{
    OffsetSource, Zone, Zoned, civil_date_at, date_from_ordinal, resolve_wall,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::ControlFlow;
use wsf_tide_scalar as scalar;

const COUPEVILLE: &str = "11";
const PORT_TOWNSEND: &str = "17";
const PACIFIC: Zone<'static> = Zone::Named("America/Los_Angeles");
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub text_bytes: usize,
    pub legend_entries: usize,
    pub rows: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Tree(TreeError),
    Scalar(scalar::Error),
    Time(ospi_school_window::Error),
    MissingResolvedHref,
    TextLimit,
    LegendLimit,
    RowLimit,
    Allocation,
}

#[derive(Debug)]
pub struct Cancellation {
    pub arrival_id: &'static str,
    pub departure_id: &'static str,
    pub epoch_seconds: i64,
    pub vessel_id: Option<String>,
    pub vessel_name: Option<String>,
    pub vessel_position: Option<f64>,
    ordinal: usize,
}

// supply the exact dom href property for this node; adapter owns any resolution work
pub trait ResolvedHref {
    fn resolved<'a>(&'a self, node: NodeId, raw: &'a str) -> Option<Cow<'a, str>>;
}

struct Vessel {
    id: Option<String>,
    name: String,
}

#[derive(Clone, Copy)]
struct RowDate {
    civil: Date,
    midnight_ms: i64,
}

struct Projection<'a, S, H> {
    tree: &'a Tree,
    source: &'a S,
    href: &'a H,
    now_ms: i64,
    limits: Limits,
    legend: HashMap<String, Vessel>,
    rows: Vec<Cancellation>,
}

// propagate processing failure without collecting sibling matches or publishing a prefix
fn visit(
    tree: &Tree,
    scope: NodeId,
    selector: Selector,
    mut process: impl FnMut(NodeId) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut outcome = Ok(());
    visit_matches(tree, scope, selector, |node| match process(node) {
        Ok(()) => ControlFlow::Continue(()),
        Err(error) => {
            outcome = Err(error);
            ControlFlow::Break(())
        }
    })
    .map_err(Error::Tree)?;
    outcome
}

// copy an admitted owned projection without silently omitting data on allocation failure
fn owned(text: &str) -> Result<String, Error> {
    let mut result = String::new();
    result
        .try_reserve_exact(text.len())
        .map_err(|_| Error::Allocation)?;
    result.push_str(text);
    Ok(result)
}

// identify the names produced by intrinsic object methods in the pinned plain legend
fn inherited_vessel_name(position: &str) -> Option<&'static str> {
    match position {
        "constructor" => Some("Object"),
        "toString" => Some("toString"),
        "toLocaleString" => Some("toLocaleString"),
        "valueOf" => Some("valueOf"),
        "hasOwnProperty" => Some("hasOwnProperty"),
        "isPrototypeOf" => Some("isPrototypeOf"),
        "propertyIsEnumerable" => Some("propertyIsEnumerable"),
        "__defineGetter__" => Some("__defineGetter__"),
        "__defineSetter__" => Some("__defineSetter__"),
        "__lookupGetter__" => Some("__lookupGetter__"),
        "__lookupSetter__" => Some("__lookupSetter__"),
        _ => None,
    }
}

// preserve local object-to-timestamp normalization before applying the row's offset
fn roll_clock(date: Date, hour: u8, minute: u8) -> Result<(Date, i64), Error> {
    let elapsed = (i64::from(hour) * 60 + i64::from(minute)) * 60_000;
    let days = elapsed.div_euclid(DAY_MS);
    let clock_ms = elapsed.rem_euclid(DAY_MS);
    // luxon restores the original month and day when correcting Date.UTC's 1900 offset
    if days == 0 || (0..100).contains(&date.year) {
        return Ok((date, clock_ms));
    }
    let day = date
        .civil_ordinal()
        .ok_or(Error::Time(ospi_school_window::Error::DateLimit))?;
    let carried = date_from_ordinal(day + days).map_err(Error::Time)?;
    Ok((carried, clock_ms))
}

impl<S: OffsetSource, H: ResolvedHref> Projection<'_, S, H> {
    // normalize the matched element's text content or the known missing empty value
    fn normalized(&self, node: Option<NodeId>) -> Result<String, Error> {
        let Some(node) = node else {
            return Ok(String::new());
        };
        let text = text_content(self.tree, node, self.limits.text_bytes).map_err(Error::Tree)?;
        scalar::normalize(&text, self.limits.text_bytes).map_err(Error::Scalar)
    }

    // resolve the first matching descendant and normalize only that descendant's text
    fn first_text(&self, scope: NodeId, selector: Selector) -> Result<String, Error> {
        let matched = first_match(self.tree, scope, selector).map_err(Error::Tree)?;
        self.normalized(matched)
    }

    // write one legend key with the exact last-selected-wins behavior
    fn load_vessel(&mut self, anchor: NodeId) -> Result<(), Error> {
        let Some(row) = closest_row(self.tree, anchor).map_err(Error::Tree)? else {
            return Ok(());
        };
        let position = self.first_text(row, Selector::Cell)?;
        let raw = self
            .tree
            .attribute(anchor, "", "href")
            .map_err(Error::Tree)?
            .ok_or(Error::MissingResolvedHref)?;
        // do not send an oversized raw value to the property source
        if raw.len() > self.limits.text_bytes {
            return Err(Error::TextLimit);
        }
        let href = self
            .href
            .resolved(anchor, raw)
            .ok_or(Error::MissingResolvedHref)?;
        // enforce the same bound on the observed resolved value
        if href.len() > self.limits.text_bytes {
            return Err(Error::TextLimit);
        }
        // the empty row descriptor is not a legend key
        if position.is_empty() {
            return Ok(());
        }
        // confirm the bound applies to distinct positions rather than overwrites
        if !self.legend.contains_key(&position) {
            if self.legend.len() == self.limits.legend_entries {
                return Err(Error::LegendLimit);
            }
            self.legend.try_reserve(1).map_err(|_| Error::Allocation)?;
        }
        let id = scalar::vessel_id(&href).map(owned).transpose()?;
        let name = self.normalized(Some(anchor))?;
        // the observable __proto__ vessel value is stored as data, never as an object mutation
        self.legend.insert(position, Vessel { id, name });
        Ok(())
    }

    // use the date selected by the calendar after materializing its actual midnight
    fn row_date(&self, cell: Option<NodeId>, year: u16) -> Result<Option<RowDate>, Error> {
        let text = self.normalized(cell)?;
        let Some((month, day)) = scalar::month_day(&text) else {
            return Ok(None);
        };
        let Some(civil) = Date::new(i32::from(year), month, day) else {
            return Ok(None);
        };
        let midnight_ms =
            resolve_wall(self.source, PACIFIC, civil, 0, self.now_ms).map_err(Error::Time)?;
        let civil = civil_date_at(
            self.source,
            Zoned {
                millis: midnight_ms,
                zone: PACIFIC,
            },
        )
        .map_err(Error::Time)?;
        Ok(Some(RowDate { civil, midnight_ms }))
    }

    // build one result using the selected marker, captured text and original offset preference
    fn entry(
        &mut self,
        node: NodeId,
        date: RowDate,
        departure: &'static str,
        arrival: &'static str,
    ) -> Result<(), Error> {
        let time = first_match(self.tree, node, Selector::TimeMarker).map_err(Error::Tree)?;
        let position = self.first_text(node, Selector::Span)?;
        let is_pm = match time {
            Some(time) => has_html_class(self.tree, time, "pm").map_err(Error::Tree)?,
            None => false,
        };
        let text = self.normalized(time)?;
        let Some((hour, minute)) = scalar::clock(&text, is_pm) else {
            return Ok(());
        };
        let (civil, clock_ms) = roll_clock(date.civil, hour, minute)?;
        let instant = resolve_wall(self.source, PACIFIC, civil, clock_ms, date.midnight_ms)
            .map_err(Error::Time)?;
        // reject before publishing any number of rows beyond the local envelope
        if self.rows.len() == self.limits.rows {
            return Err(Error::RowLimit);
        }
        let (vessel_id, vessel_name) = match self.legend.get(&position) {
            Some(vessel) => (
                vessel.id.as_deref(),
                (!vessel.name.is_empty()).then_some(vessel.name.as_str()),
            ),
            None => (None, inherited_vessel_name(&position)),
        };
        let position =
            scalar::vessel_position(&position, self.limits.text_bytes).map_err(Error::Scalar)?;
        self.rows.try_reserve(1).map_err(|_| Error::Allocation)?;
        self.rows.push(Cancellation {
            arrival_id: arrival,
            departure_id: departure,
            epoch_seconds: instant / 1000,
            vessel_id: vessel_id.map(owned).transpose()?,
            vessel_name: vessel_name.map(owned).transpose()?,
            vessel_position: position,
            ordinal: self.rows.len(),
        });
        Ok(())
    }

    // take only the three cells the canonical extractor consumes, in selector order
    fn row(&mut self, row: NodeId, year: u16) -> Result<(), Error> {
        let mut cells = [None; 3];
        let mut count = 0;
        visit_matches(self.tree, row, Selector::Cell, |node| {
            cells[count] = Some(node);
            count += 1;
            // the fourth and later matching cells cannot affect the output
            if count == cells.len() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .map_err(Error::Tree)?;
        let Some(date) = self.row_date(cells[0], year)? else {
            return Ok(());
        };
        // preserve the direction and order of the left and right cancellation cells
        for (cell, departure, arrival) in [
            (cells[1], PORT_TOWNSEND, COUPEVILLE),
            (cells[2], COUPEVILLE, PORT_TOWNSEND),
        ] {
            // only direct span/div entries are part of a present cancellation cell
            if let Some(cell) = cell {
                visit(self.tree, cell, Selector::DirectSpanDiv, |entry| {
                    self.entry(entry, date, departure, arrival)
                })?;
            }
        }
        Ok(())
    }

    // begin each month with its own validated year, including the canonical zero guard
    fn month(&mut self, month: NodeId) -> Result<(), Error> {
        let text = self.first_text(month, Selector::MonthHeading)?;
        let Some(year) = scalar::year(&text) else {
            return Ok(());
        };
        visit(self.tree, month, Selector::CancellationRow, |row| {
            self.row(row, year)
        })
    }
}

// extract and order cancellation records from independently supplied parsed inputs
pub fn extract(
    tree: &Tree,
    source: &impl OffsetSource,
    now_ms: i64,
    href: &impl ResolvedHref,
    limits: Limits,
) -> Result<Vec<Cancellation>, Error> {
    let mut projection = Projection {
        tree,
        source,
        href,
        now_ms,
        limits,
        legend: HashMap::new(),
        rows: Vec::new(),
    };
    let root = tree.document();
    visit(tree, root, Selector::VesselLegend, |anchor| {
        projection.load_vessel(anchor)
    })?;
    visit(tree, root, Selector::MonthBox, |month| {
        projection.month(month)
    })?;
    // preserve javascript stable ties using a unique ordinal without sort scratch allocation
    projection
        .rows
        .sort_unstable_by_key(|row| (row.epoch_seconds, row.ordinal));
    Ok(projection.rows)
}

#[cfg(test)]
#[path = "wsf_tide_projection_tests.rs"]
mod tests;
