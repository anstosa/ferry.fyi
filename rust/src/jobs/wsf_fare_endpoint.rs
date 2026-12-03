//! Bind closed WSF fare endpoints to source-compatible URL and JSON projection rules.

use std::borrow::Cow;

use crate::contract::{FareLineItem, FareLineItemSelection, FareTotal};
use js_json_text::Json;

use super::{
    wsf_fare_source::{
        WsfFareDateRange, WsfFareSourceError, WsfFareTotalsUrlError, fare_cache_flush_url,
        fare_combos_include_pair, fare_line_items_url, fare_mates_include_arrival,
        fare_terminal_combos_url, fare_terminal_mates_url, fare_terminals_include_pair,
        fare_terminals_url, fare_totals_url, fare_valid_date_range_url, is_fare_date,
        project_fare_date_range, project_fare_generation, project_fare_line_items,
        project_fare_totals,
    },
    wsf_json_shape::is_json_falsy,
};

/// Close every fare source request over its exact validation context.
#[derive(Clone, Debug)]
pub enum WsfFareEndpoint {
    Generation,
    DateRange,
    Terminals {
        trip_date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    Mates {
        trip_date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    Combos {
        trip_date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    LineItems {
        trip_date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
        round_trip: bool,
    },
    Totals {
        trip_date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
        round_trip: bool,
        selections: Vec<FareLineItemSelection>,
    },
}

impl PartialEq for WsfFareEndpoint {
    /// Compare exact endpoint evidence, including original selection bits.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Generation, Self::Generation) | (Self::DateRange, Self::DateRange) => true,
            (
                Self::Terminals {
                    trip_date: left_date,
                    departing_terminal_id: left_departing,
                    arriving_terminal_id: left_arriving,
                },
                Self::Terminals {
                    trip_date: right_date,
                    departing_terminal_id: right_departing,
                    arriving_terminal_id: right_arriving,
                },
            )
            | (
                Self::Mates {
                    trip_date: left_date,
                    departing_terminal_id: left_departing,
                    arriving_terminal_id: left_arriving,
                },
                Self::Mates {
                    trip_date: right_date,
                    departing_terminal_id: right_departing,
                    arriving_terminal_id: right_arriving,
                },
            )
            | (
                Self::Combos {
                    trip_date: left_date,
                    departing_terminal_id: left_departing,
                    arriving_terminal_id: left_arriving,
                },
                Self::Combos {
                    trip_date: right_date,
                    departing_terminal_id: right_departing,
                    arriving_terminal_id: right_arriving,
                },
            ) => {
                left_date == right_date
                    && left_departing == right_departing
                    && left_arriving == right_arriving
            }
            (
                Self::LineItems {
                    trip_date: left_date,
                    departing_terminal_id: left_departing,
                    arriving_terminal_id: left_arriving,
                    round_trip: left_round_trip,
                },
                Self::LineItems {
                    trip_date: right_date,
                    departing_terminal_id: right_departing,
                    arriving_terminal_id: right_arriving,
                    round_trip: right_round_trip,
                },
            ) => {
                left_date == right_date
                    && left_departing == right_departing
                    && left_arriving == right_arriving
                    && left_round_trip == right_round_trip
            }
            (
                Self::Totals {
                    trip_date: left_date,
                    departing_terminal_id: left_departing,
                    arriving_terminal_id: left_arriving,
                    round_trip: left_round_trip,
                    selections: left_selections,
                },
                Self::Totals {
                    trip_date: right_date,
                    departing_terminal_id: right_departing,
                    arriving_terminal_id: right_arriving,
                    round_trip: right_round_trip,
                    selections: right_selections,
                },
            ) => {
                left_date == right_date
                    && left_departing == right_departing
                    && left_arriving == right_arriving
                    && left_round_trip == right_round_trip
                    && fare_selections_equal(left_selections, right_selections)
            }
            _ => false,
        }
    }
}

impl Eq for WsfFareEndpoint {}

/// Identify one dynamic fare endpoint component without retaining its contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFareEndpointField {
    TripDate,
    DepartingTerminalId,
    ArrivingTerminalId,
}

/// Reject path-changing input or an invalid source-compatible totals request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfFareEndpointError {
    InvalidField(WsfFareEndpointField),
    InvalidTotals(WsfFareTotalsUrlError),
}

/// Retain exact identifiers proven by the terminal-directory response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareTerminalsEvidence {
    pub departing_terminal_id: String,
    pub arriving_terminal_id: String,
}

/// Retain the exact arrival identifier proven by the mate response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareMatesEvidence {
    pub arriving_terminal_id: String,
}

/// Retain exact identifiers proven in one terminal-combination row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareCombosEvidence {
    pub departing_terminal_id: String,
    pub arriving_terminal_id: String,
}

/// Carry the endpoint-specific owned value accepted by the fare actor.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfFareAdapterSourceValue {
    Generation(String),
    DateRange(WsfFareDateRange),
    Terminals(WsfFareTerminalsEvidence),
    Mates(WsfFareMatesEvidence),
    Combos(WsfFareCombosEvidence),
    LineItems(Vec<FareLineItem>),
    Totals(Vec<FareTotal>),
}

/// Name a decoded falsey context response or provider-level fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFareSourceFallback {
    Generation,
    DateRange,
    Terminals,
    Mates,
    Combos,
    LineItems,
    Totals,
}

/// Preserve why a present fare source response failed exact validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfFareInvalidSource {
    DateRange,
    Terminals,
    Mates,
    Combos,
    LineItems(WsfFareSourceError),
    Totals(WsfFareSourceError),
}

/// Separate accepted source values, decoded unavailability, and invalid source data.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfFareEndpointProjection {
    Value(WsfFareAdapterSourceValue),
    Unavailable(WsfFareSourceFallback),
    InvalidSource(WsfFareInvalidSource),
}

/// Preserve the final fare value or unavailable/invalid-source evidence.
#[derive(Debug, PartialEq)]
pub enum WsfFareEndpointOutcome<F> {
    Value(WsfFareAdapterSourceValue),
    Unavailable {
        fallback: WsfFareSourceFallback,
        failure: Option<F>,
    },
    InvalidSource(WsfFareInvalidSource),
}

/// Bind one closed fare endpoint to its terminal common-provider outcome.
#[derive(Debug, PartialEq)]
pub struct WsfFareEndpointCompletion<F> {
    endpoint: WsfFareEndpoint,
    outcome: WsfFareEndpointOutcome<F>,
}

impl<F> WsfFareEndpointCompletion<F> {
    /// Construct one endpoint-bound outcome after common-provider settlement.
    pub(super) const fn new(endpoint: WsfFareEndpoint, outcome: WsfFareEndpointOutcome<F>) -> Self {
        Self { endpoint, outcome }
    }

    /// Borrow the fare endpoint fixed before physical handoff.
    pub const fn endpoint(&self) -> &WsfFareEndpoint {
        &self.endpoint
    }

    /// Borrow the exact terminal source outcome.
    pub const fn outcome(&self) -> &WsfFareEndpointOutcome<F> {
        &self.outcome
    }

    /// Return endpoint association and terminal outcome without cloning.
    pub fn into_parts(self) -> (WsfFareEndpoint, WsfFareEndpointOutcome<F>) {
        (self.endpoint, self.outcome)
    }
}

impl WsfFareEndpoint {
    /// Return the endpoint-specific typed fallback for provider unavailability.
    pub const fn fallback(&self) -> WsfFareSourceFallback {
        match self {
            Self::Generation => WsfFareSourceFallback::Generation,
            Self::DateRange => WsfFareSourceFallback::DateRange,
            Self::Terminals { .. } => WsfFareSourceFallback::Terminals,
            Self::Mates { .. } => WsfFareSourceFallback::Mates,
            Self::Combos { .. } => WsfFareSourceFallback::Combos,
            Self::LineItems { .. } => WsfFareSourceFallback::LineItems,
            Self::Totals { .. } => WsfFareSourceFallback::Totals,
        }
    }

    /// Validate dynamic components and construct only the canonical source URL.
    pub fn validated_url(&self) -> Result<Cow<'static, str>, WsfFareEndpointError> {
        self.validate_dynamic_fields()?;
        match self {
            Self::Generation => Ok(Cow::Borrowed(fare_cache_flush_url())),
            Self::DateRange => Ok(Cow::Borrowed(fare_valid_date_range_url())),
            Self::Terminals { trip_date, .. } => Ok(Cow::Owned(fare_terminals_url(trip_date))),
            Self::Mates {
                trip_date,
                departing_terminal_id,
                ..
            } => Ok(Cow::Owned(fare_terminal_mates_url(
                trip_date,
                departing_terminal_id,
            ))),
            Self::Combos { trip_date, .. } => Ok(Cow::Owned(fare_terminal_combos_url(trip_date))),
            Self::LineItems {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                round_trip,
            } => Ok(Cow::Owned(fare_line_items_url(
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                *round_trip,
            ))),
            Self::Totals {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                round_trip,
                selections,
            } => fare_totals_url(
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                *round_trip,
                selections,
            )
            .map(Cow::Owned)
            .map_err(WsfFareEndpointError::InvalidTotals),
        }
    }

    /// Project one decoded body with the endpoint context fixed before handoff.
    pub fn project<J: Json>(&self, json: &J, root: J::Node) -> WsfFareEndpointProjection {
        match self {
            Self::Generation => project_fare_generation(json, root).map_or(
                WsfFareEndpointProjection::Unavailable(WsfFareSourceFallback::Generation),
                |generation| {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::Generation(
                        generation,
                    ))
                },
            ),
            Self::DateRange => {
                // source falsey context responses are upstream unavailability
                if is_json_falsy(json, root) {
                    return WsfFareEndpointProjection::Unavailable(
                        WsfFareSourceFallback::DateRange,
                    );
                }
                project_fare_date_range(json, root).map_or(
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::DateRange),
                    |range| {
                        WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::DateRange(
                            range,
                        ))
                    },
                )
            }
            Self::Terminals {
                departing_terminal_id,
                arriving_terminal_id,
                ..
            } => {
                // source falsey context responses are upstream unavailability
                if is_json_falsy(json, root) {
                    return WsfFareEndpointProjection::Unavailable(
                        WsfFareSourceFallback::Terminals,
                    );
                }
                if fare_terminals_include_pair(
                    json,
                    root,
                    departing_terminal_id,
                    arriving_terminal_id,
                ) {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::Terminals(
                        WsfFareTerminalsEvidence {
                            departing_terminal_id: departing_terminal_id.clone(),
                            arriving_terminal_id: arriving_terminal_id.clone(),
                        },
                    ))
                } else {
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::Terminals)
                }
            }
            Self::Mates {
                arriving_terminal_id,
                ..
            } => {
                // source falsey context responses are upstream unavailability
                if is_json_falsy(json, root) {
                    return WsfFareEndpointProjection::Unavailable(WsfFareSourceFallback::Mates);
                }
                if fare_mates_include_arrival(json, root, arriving_terminal_id) {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::Mates(
                        WsfFareMatesEvidence {
                            arriving_terminal_id: arriving_terminal_id.clone(),
                        },
                    ))
                } else {
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::Mates)
                }
            }
            Self::Combos {
                departing_terminal_id,
                arriving_terminal_id,
                ..
            } => {
                // source falsey context responses are upstream unavailability
                if is_json_falsy(json, root) {
                    return WsfFareEndpointProjection::Unavailable(WsfFareSourceFallback::Combos);
                }
                if fare_combos_include_pair(json, root, departing_terminal_id, arriving_terminal_id)
                {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::Combos(
                        WsfFareCombosEvidence {
                            departing_terminal_id: departing_terminal_id.clone(),
                            arriving_terminal_id: arriving_terminal_id.clone(),
                        },
                    ))
                } else {
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::Combos)
                }
            }
            Self::LineItems { .. } => project_fare_line_items(json, root).map_or_else(
                |error| {
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::LineItems(error))
                },
                |line_items| {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::LineItems(
                        line_items,
                    ))
                },
            ),
            Self::Totals { .. } => project_fare_totals(json, root).map_or_else(
                |error| {
                    WsfFareEndpointProjection::InvalidSource(WsfFareInvalidSource::Totals(error))
                },
                |totals| {
                    WsfFareEndpointProjection::Value(WsfFareAdapterSourceValue::Totals(totals))
                },
            ),
        }
    }

    /// Enforce current canonical date and numeric terminal-ID policy values.
    fn validate_dynamic_fields(&self) -> Result<(), WsfFareEndpointError> {
        let (trip_date, departing_terminal_id, arriving_terminal_id) = match self {
            Self::Generation | Self::DateRange => return Ok(()),
            Self::Terminals {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
            }
            | Self::Mates {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
            }
            | Self::Combos {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
            }
            | Self::LineItems {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                ..
            }
            | Self::Totals {
                trip_date,
                departing_terminal_id,
                arriving_terminal_id,
                ..
            } => (trip_date, departing_terminal_id, arriving_terminal_id),
        };
        // the accepted date helper is also path-safe for the fixed source segment
        if !is_fare_date(trip_date) {
            return Err(WsfFareEndpointError::InvalidField(
                WsfFareEndpointField::TripDate,
            ));
        }
        validate_terminal_id(
            departing_terminal_id,
            WsfFareEndpointField::DepartingTerminalId,
        )?;
        validate_terminal_id(
            arriving_terminal_id,
            WsfFareEndpointField::ArrivingTerminalId,
        )
    }
}

/// Accept only the numeric terminal identities admitted by current fare policy.
fn validate_terminal_id(
    terminal_id: &str,
    field: WsfFareEndpointField,
) -> Result<(), WsfFareEndpointError> {
    // digits cannot add or normalize a physical URL segment
    if terminal_id.is_empty() || terminal_id.bytes().any(|byte| !byte.is_ascii_digit()) {
        return Err(WsfFareEndpointError::InvalidField(field));
    }
    Ok(())
}

/// Compare original selection numbers by exact binary64 evidence.
fn fare_selections_equal(left: &[FareLineItemSelection], right: &[FareLineItemSelection]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.fare_line_item_id.to_bits() == right.fare_line_item_id.to_bits()
                && left.quantity.to_bits() == right.quantity.to_bits()
        })
}
