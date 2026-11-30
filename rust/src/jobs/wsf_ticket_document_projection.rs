//! Project Wave2Go ticket fields from the reviewed document tree and local date authority.
//!
//! This owner does not select an HTML parser, timezone, or runtime transport. Callers supply
//! the already-reviewed document parser and source-local midnight authority.

use std::ops::ControlFlow;

use crate::{
    html_document_parse::{
        selectors::{Selector, first_match, text_content, visit_matches},
        storage::{Tree, TreeError},
    },
    jobs::wsf_ticket_provider::{WsfTicketProjection, WsfTicketSpan},
};

/// Bound the retained span projection independently of parser-owned tree limits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfTicketDocumentProjectionLimits {
    pub spans: usize,
    pub value_bytes: usize,
}

/// Parse one Wave2Go response into the exact reviewed document tree.
pub trait WsfTicketDocumentParser {
    type Error;

    /// parse one already-received Wave2Go document
    fn parse_ticket_document(&mut self, html: &str) -> Result<Tree, Self::Error>;
}

/// Carry one validated proleptic-Gregorian date without selecting its local timezone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfTicketLocalDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

/// Resolve a validated date at source-local midnight without selecting a timezone here.
pub trait WsfTicketLocalDateAuthority {
    type Error;

    /// resolve one validated date at midnight in the source process timezone
    fn local_midnight_millis(&mut self, date: WsfTicketLocalDate) -> Result<f64, Self::Error>;
}

/// Keep parser, tree, allocation, and local-date failures distinct at the source boundary.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfTicketDocumentProjectionError<ParserError, DateError> {
    Document(ParserError),
    Tree(TreeError),
    Date(DateError),
    SpanLimit,
    TextLimit,
    Allocation,
}

/// Own the parser and local-date ports used by one serialized ticket provider.
pub struct WsfTicketDocumentProjection<P, D> {
    parser: P,
    date: D,
    limits: WsfTicketDocumentProjectionLimits,
}

impl<P, D> WsfTicketDocumentProjection<P, D> {
    /// construct one projection with caller-owned limits and authorities
    pub const fn new(parser: P, date: D, limits: WsfTicketDocumentProjectionLimits) -> Self {
        Self {
            parser,
            date,
            limits,
        }
    }
}

/// Copy one tree value only within the projection's retained byte budget.
fn bounded_owned<ParserError, DateError>(
    value: &str,
    limit: usize,
) -> Result<String, WsfTicketDocumentProjectionError<ParserError, DateError>> {
    // refuse oversized values before allocating retained projection storage
    if value.len() > limit {
        return Err(WsfTicketDocumentProjectionError::TextLimit);
    }
    let mut owned = String::new();
    owned
        .try_reserve_exact(value.len())
        .map_err(|_| WsfTicketDocumentProjectionError::Allocation)?;
    owned.push_str(value);
    Ok(owned)
}

/// Parse Luxon 3.7.2's default en-US `LLLL d, yyyy` token shape.
fn parse_local_date(value: &str) -> Option<WsfTicketLocalDate> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (month_day, year) = value.split_once(", ")?;
    let (month, day) = month_day.split_once(' ')?;
    // the `yyyy` token accepts exactly four ASCII digits
    if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // the `d` token accepts one or two ASCII digits
    if !(1..=2).contains(&day.len()) || !day.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year = year.parse::<i32>().ok()?;
    let day = day.parse::<u8>().ok()?;
    let month = MONTHS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(month))?
        + 1;
    let month = u8::try_from(month).ok()?;
    // Luxon rejects out-of-range Gregorian fields before resolving the zone
    if day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(WsfTicketLocalDate { year, month, day })
}

/// Return the proleptic-Gregorian length of one validated month.
const fn days_in_month(year: i32, month: u8) -> u8 {
    // retain Luxon's Gregorian leap-year rule across year zero
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl<P, D> WsfTicketProjection for WsfTicketDocumentProjection<P, D>
where
    P: WsfTicketDocumentParser,
    D: WsfTicketLocalDateAuthority,
{
    type Error = WsfTicketDocumentProjectionError<P::Error, D::Error>;

    /// project descendant spans from the first exact `#TicketLookup` element
    fn ticket_lookup_spans(
        &mut self,
        html: &str,
    ) -> Result<Option<Vec<WsfTicketSpan>>, Self::Error> {
        let tree = self
            .parser
            .parse_ticket_document(html)
            .map_err(WsfTicketDocumentProjectionError::Document)?;
        let lookup = first_match(&tree, tree.document(), Selector::TicketLookup)
            .map_err(WsfTicketDocumentProjectionError::Tree)?;
        // a missing lookup element is the source's null result
        let Some(lookup) = lookup else {
            return Ok(None);
        };
        let mut spans = Vec::new();
        let mut failure = None;
        visit_matches(&tree, lookup, Selector::Span, |span| {
            // stop before retaining a span beyond the caller-owned bound
            if spans.len() == self.limits.spans {
                failure = Some(WsfTicketDocumentProjectionError::SpanLimit);
                return ControlFlow::Break(());
            }
            // preserve getAttribute's exact present-or-null distinction
            let data_text = match tree.attribute(span, "", "data-text") {
                Ok(Some(value)) => {
                    match bounded_owned::<P::Error, D::Error>(value, self.limits.value_bytes) {
                        Ok(value) => Some(value),
                        Err(error) => {
                            failure = Some(error);
                            return ControlFlow::Break(());
                        }
                    }
                }
                Ok(None) => None,
                Err(error) => {
                    failure = Some(WsfTicketDocumentProjectionError::Tree(error));
                    return ControlFlow::Break(());
                }
            };
            // project the full descendant text content under the same value bound
            let value = match text_content(&tree, span, self.limits.value_bytes) {
                Ok(value) => value,
                Err(error) => {
                    failure = Some(WsfTicketDocumentProjectionError::Tree(error));
                    return ControlFlow::Break(());
                }
            };
            // reserve each complete pair before publishing it to the caller
            if spans.try_reserve(1).is_err() {
                failure = Some(WsfTicketDocumentProjectionError::Allocation);
                return ControlFlow::Break(());
            }
            spans.push(WsfTicketSpan {
                data_text,
                text_content: value,
            });
            ControlFlow::Continue(())
        })
        .map_err(WsfTicketDocumentProjectionError::Tree)?;
        // never publish a prefix after any bounded projection failure
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(Some(spans))
    }

    /// parse exact Luxon date text before delegating only local-midnight resolution
    fn expiration_millis(&mut self, text: &str) -> Result<f64, Self::Error> {
        // Luxon publishes NaN without calling the timezone when token or calendar parsing fails
        let Some(date) = parse_local_date(text) else {
            return Ok(f64::NAN);
        };
        self.date
            .local_midnight_millis(date)
            .map_err(WsfTicketDocumentProjectionError::Date)
    }
}

#[cfg(test)]
#[path = "wsf_ticket_document_projection_tests.rs"]
mod tests;
