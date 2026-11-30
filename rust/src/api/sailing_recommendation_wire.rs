//! Exact JSON representation of the canonical sailing recommendation response.

use crate::ssr::snapshot_scalars::{js_number_text, push_json_string};

use super::sailing_recommendations::generated_request::{
    BufferOutcomeBand, FillTimingCapacity, FillTimingCapacityFillRange,
    FillTimingCapacityProjection, FillTimingCapacityProjectionRate, FillTimingCapacityState,
    RecommendationOutcome, RecommendationOutcomeSkipped, RecommendedSailing, SailingAssessment,
    SailingAssessmentChance, SailingAssessmentChanceDepletionRateRange,
    SailingAssessmentSpacesAtArrivalRange, SailingRecommendationResponse, TravelUncertainty,
};

#[path = "generated_sailing_recommendation_wire_schema.rs"]
pub mod generated_schema;

use generated_schema::{
    AVAILABLE_FILL_TIMING_CAPACITY_FIELDS, BUFFER_OUTCOME_BAND_SOURCE_FIELDS,
    CAPACITY_PROJECTION_FIELDS, CAPACITY_PROJECTION_RATE_FIELDS,
    COMPUTED_RECOMMENDATION_OUTCOME_FIELDS, FORECAST_SAILING_CHANCE_FIELDS,
    RECOMMENDATION_OUTCOME_FIELDS, RECOMMENDED_SAILING_SOURCE_FIELDS,
    SAILING_ASSESSMENT_SOURCE_FIELDS, SAILING_CHANCE_FIELDS, SAILING_DEPLETION_RATE_RANGE_FIELDS,
    SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS, SAILING_SPACES_AT_ARRIVAL_RANGE_FIELDS,
    TRAVEL_UNCERTAINTY_FIELDS, UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS,
};

pub use js_number_text::Error as SailingRecommendationWireError;

/// serialize one complete canonical response without intermediate JSON values.
pub(crate) fn write_sailing_recommendation_payload(
    response: &SailingRecommendationResponse,
) -> Result<Vec<u8>, SailingRecommendationWireError> {
    let mut writer = JsonWriter::new();
    write_response(&mut writer, response)?;
    Ok(writer.finish())
}

/// append one complete response only after its scalar formatting succeeds.
pub(crate) fn append_sailing_recommendation_payload(
    output: &mut Vec<u8>,
    response: &SailingRecommendationResponse,
) -> Result<(), SailingRecommendationWireError> {
    let representation = write_sailing_recommendation_payload(response)?;
    output.extend_from_slice(&representation);
    Ok(())
}

/// own one in-memory JSON representation using the shared ECMAScript scalars.
struct JsonWriter {
    bytes: Vec<u8>,
}

impl JsonWriter {
    /// start without allocating before the first field.
    const fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// transfer the completed representation.
    fn finish(self) -> Vec<u8> {
        self.bytes
    }

    /// emit one JSON string with the canonical escaping rules.
    fn string(&mut self, value: &str) {
        push_json_string(&mut self.bytes, value);
    }

    /// match JSON.stringify by projecting nonfinite numbers to null.
    fn number(&mut self, value: f64) -> Result<(), SailingRecommendationWireError> {
        // nonfinite response numbers stringify as null
        if !value.is_finite() {
            return self.null();
        }
        let text = js_number_text::number_to_string(value)?;
        self.bytes.extend_from_slice(text.as_str().as_bytes());
        Ok(())
    }

    /// emit one JSON boolean.
    fn boolean(&mut self, value: bool) {
        self.bytes
            .extend_from_slice(if value { b"true" } else { b"false" });
    }

    /// emit an explicit null value.
    fn null(&mut self) -> Result<(), SailingRecommendationWireError> {
        self.bytes.extend_from_slice(b"null");
        Ok(())
    }

    /// preserve array order without allocating a value tree.
    fn array<T>(
        &mut self,
        values: &[T],
        mut item: impl FnMut(&mut Self, &T) -> Result<(), SailingRecommendationWireError>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.bytes.push(b'[');
        // separate only entries that are actually present
        for (index, value) in values.iter().enumerate() {
            // the first entry has no preceding comma
            if index != 0 {
                self.bytes.push(b',');
            }
            item(self, value)?;
        }
        self.bytes.push(b']');
        Ok(())
    }

    /// scope field separators to one object.
    fn object(
        &mut self,
        fields: impl FnOnce(&mut JsonObject<'_>) -> Result<(), SailingRecommendationWireError>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.bytes.push(b'{');
        fields(&mut JsonObject {
            writer: self,
            separated: false,
        })?;
        self.bytes.push(b'}');
        Ok(())
    }
}

/// track one object's field separators without changing source key order.
struct JsonObject<'a> {
    writer: &'a mut JsonWriter,
    separated: bool,
}

impl JsonObject<'_> {
    /// write one present field and its value.
    fn field(
        &mut self,
        key: &str,
        value: impl FnOnce(&mut JsonWriter) -> Result<(), SailingRecommendationWireError>,
    ) -> Result<(), SailingRecommendationWireError> {
        // commas occur only between present fields
        if self.separated {
            self.writer.bytes.push(b',');
        }
        self.separated = true;
        self.writer.string(key);
        self.writer.bytes.push(b':');
        value(self.writer)
    }

    /// write one string field.
    fn string(&mut self, key: &str, value: &str) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| {
            writer.string(value);
            Ok(())
        })
    }

    /// write one numeric field.
    fn number(&mut self, key: &str, value: f64) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| writer.number(value))
    }

    /// write one boolean field.
    fn boolean(&mut self, key: &str, value: bool) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| {
            writer.boolean(value);
            Ok(())
        })
    }

    /// write one required nullable number.
    fn nullable_number(
        &mut self,
        key: &str,
        value: Option<f64>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| match value {
            Some(value) => writer.number(value),
            None => writer.null(),
        })
    }

    /// write one required nullable boolean.
    fn nullable_boolean(
        &mut self,
        key: &str,
        value: Option<bool>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| {
            // preserve explicit null separately from false
            if let Some(value) = value {
                writer.boolean(value);
                Ok(())
            } else {
                writer.null()
            }
        })
    }

    /// write one required nullable string.
    fn nullable_string(
        &mut self,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.field(key, |writer| {
            // preserve explicit null separately from an empty string
            if let Some(value) = value {
                writer.string(value);
                Ok(())
            } else {
                writer.null()
            }
        })
    }
}

/// preserve the response constructor's exact top-level key order.
fn write_response(
    writer: &mut JsonWriter,
    response: &SailingRecommendationResponse,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.nullable_number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[0],
            response.arrival_at,
        )?;
        object.string(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[1],
            response.attribution.as_str(),
        )?;
        object.field(SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[2], |writer| {
            writer.array(&response.buffer_outcome_bands, write_band)
        })?;
        object.nullable_number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[3],
            response.capacity_watermark,
        )?;
        object.nullable_number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[4],
            response.duration_seconds,
        )?;
        object.string(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[5],
            response.mode.as_str(),
        )?;
        object.field(SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[6], |writer| {
            write_outcome(writer, &response.outcome)
        })?;
        object.boolean(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[7],
            response.partial_match,
        )?;
        object.number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[8],
            response.recommendation_as_of,
        )?;
        object.nullable_string(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[9],
            response.revision.as_deref(),
        )?;
        object.number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[10],
            response.route_requested_at,
        )?;
        object.string(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[11],
            response.source.as_str(),
        )?;
        // undefined optional response fields must not consume a key or separator
        if let Some(assessments) = &response.sailing_assessments {
            object.field(
                SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[12],
                |writer| writer.array(assessments, write_assessment),
            )?;
        }
        // outer option models missing while the inner option models explicit null
        if let Some(value) = response.static_duration_seconds {
            object.nullable_number(SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[13], value)?;
        }
        object.nullable_boolean(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[14],
            response.traffic_aware,
        )?;
        // outer option models missing while the inner option models explicit null
        if let Some(value) = response.traffic_delay_seconds {
            object.nullable_number(SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[15], value)?;
        }
        // outer option models missing while the inner option models explicit null
        if let Some(value) = response.traffic_level {
            object.field(
                SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[16],
                |writer| {
                    // distinguish a value from explicit null
                    if let Some(value) = value {
                        writer.string(value.as_str());
                        Ok(())
                    } else {
                        writer.null()
                    }
                },
            )?;
        }
        // outer option models missing while the inner option models explicit null
        if let Some(value) = &response.travel_uncertainty {
            object.field(
                SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[17],
                |writer| {
                    // distinguish a value from explicit null
                    if let Some(value) = value {
                        write_uncertainty(writer, value)
                    } else {
                        writer.null()
                    }
                },
            )?;
        }
        object.number(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[18],
            response.valid_until,
        )?;
        object.field(
            SAILING_RECOMMENDATION_RESPONSE_SOURCE_FIELDS[19],
            |writer| {
                writer.array(&response.warnings, |writer, warning| {
                    writer.string(warning);
                    Ok(())
                })
            },
        )
    })
}

/// write one buffer band in its source constructor order.
fn write_band(
    writer: &mut JsonWriter,
    band: &BufferOutcomeBand,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.number(
            BUFFER_OUTCOME_BAND_SOURCE_FIELDS[0],
            band.maximum_buffer_minutes,
        )?;
        object.number(
            BUFFER_OUTCOME_BAND_SOURCE_FIELDS[1],
            band.minimum_buffer_minutes,
        )?;
        object.field(BUFFER_OUTCOME_BAND_SOURCE_FIELDS[2], |writer| {
            write_outcome(writer, &band.outcome)
        })
    })
}

/// write either computed or unavailable outcome ordering.
fn write_outcome(
    writer: &mut JsonWriter,
    outcome: &RecommendationOutcome,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        // unavailableRecommendation inserts reason before result while computed outcomes omit it
        if let Some(reason) = outcome.reason {
            object.string(RECOMMENDATION_OUTCOME_FIELDS[0], reason.as_str())?;
        }
        object.string(
            COMPUTED_RECOMMENDATION_OUTCOME_FIELDS[0],
            outcome.result.as_str(),
        )?;
        object.field(COMPUTED_RECOMMENDATION_OUTCOME_FIELDS[1], |writer| {
            // preserve explicit null selection
            if let Some(sailing) = &outcome.sailing {
                write_recommended_sailing(writer, sailing)
            } else {
                writer.null()
            }
        })?;
        object.field(COMPUTED_RECOMMENDATION_OUTCOME_FIELDS[2], |writer| {
            writer.array(&outcome.skipped, write_skipped)
        })
    })
}

/// write one rejected-sailing observation.
fn write_skipped(
    writer: &mut JsonWriter,
    skipped: &RecommendationOutcomeSkipped,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.number("departureAt", skipped.departure_at)?;
        object.string("reason", skipped.reason.as_str())
    })
}

/// write one selected sailing in its source constructor order.
fn write_recommended_sailing(
    writer: &mut JsonWriter,
    sailing: &RecommendedSailing,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        // sailingId is optional in the shared base contract
        if let Some(sailing_id) = &sailing.sailing_id {
            object.string(RECOMMENDED_SAILING_SOURCE_FIELDS[0], sailing_id)?;
        }
        object.field(RECOMMENDED_SAILING_SOURCE_FIELDS[1], |writer| {
            // preserve explicit null capacity
            if let Some(capacity) = &sailing.capacity {
                write_capacity(writer, capacity)
            } else {
                writer.null()
            }
        })?;
        object.boolean(
            RECOMMENDED_SAILING_SOURCE_FIELDS[2],
            sailing.meets_operator_advice,
        )?;
        object.number(
            RECOMMENDED_SAILING_SOURCE_FIELDS[3],
            sailing.operator_advice_seconds,
        )?;
        object.number(
            RECOMMENDED_SAILING_SOURCE_FIELDS[4],
            sailing.operator_cutoff_seconds,
        )?;
        object.number(
            RECOMMENDED_SAILING_SOURCE_FIELDS[5],
            sailing.projected_departure_at,
        )?;
        object.number(
            RECOMMENDED_SAILING_SOURCE_FIELDS[6],
            sailing.scheduled_departure_at,
        )?;
        object.string(
            RECOMMENDED_SAILING_SOURCE_FIELDS[7],
            sailing.timing_assessment.as_str(),
        )?;
        object.string(RECOMMENDED_SAILING_SOURCE_FIELDS[8], &sailing.vessel_name)
    })
}

/// write the two distinct fill-timing source constructor orders.
fn write_capacity(
    writer: &mut JsonWriter,
    capacity: &FillTimingCapacity,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        let fields = match capacity.state {
            FillTimingCapacityState::Unavailable => UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS,
            _ => AVAILABLE_FILL_TIMING_CAPACITY_FIELDS,
        };
        object.nullable_number(fields[0], capacity.anchor_age_seconds)?;
        object.nullable_number(fields[1], capacity.anchor_at)?;
        object.string(fields[2], capacity.confidence.as_str())?;
        // unavailableResult follows the declared public field order
        if capacity.state == FillTimingCapacityState::Unavailable {
            write_unavailable_capacity_tail(object, capacity)
        } else {
            // successful results spread `base` before adding fill fields
            object.string(fields[3], capacity.model_version.as_str())?;
            object.nullable_number(fields[4], capacity.observed_spaces_at_anchor)?;
            object.nullable_number(fields[5], capacity.fill_at)?;
            object.field(fields[6], |writer| {
                write_nullable_fill_range(writer, capacity.fill_range.as_ref())
            })?;
            object.nullable_number(fields[7], capacity.predicted_spaces_at_arrival)?;
            object.field(fields[8], |writer| {
                // preserve explicit null prior evidence
                if let Some(prior) = capacity.prior_kind {
                    writer.string(prior.as_str());
                    Ok(())
                } else {
                    writer.null()
                }
            })?;
            // the projection spread is absent rather than null
            if let Some(projection) = &capacity.projection {
                object.field(fields[9], |writer| write_projection(writer, projection))?;
            }
            object.string(fields[10], capacity.state.as_str())
        }
    })
}

/// complete the fixed unavailable result after its first three fields.
fn write_unavailable_capacity_tail(
    object: &mut JsonObject<'_>,
    capacity: &FillTimingCapacity,
) -> Result<(), SailingRecommendationWireError> {
    object.nullable_number(UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[3], capacity.fill_at)?;
    object.field(UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[4], |writer| {
        write_nullable_fill_range(writer, capacity.fill_range.as_ref())
    })?;
    object.string(
        UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[5],
        capacity.model_version.as_str(),
    )?;
    object.nullable_number(
        UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[6],
        capacity.observed_spaces_at_anchor,
    )?;
    object.nullable_number(
        UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[7],
        capacity.predicted_spaces_at_arrival,
    )?;
    object.field(UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[8], |writer| {
        // preserve explicit null prior evidence
        if let Some(prior) = capacity.prior_kind {
            writer.string(prior.as_str());
            Ok(())
        } else {
            writer.null()
        }
    })?;
    object.string(
        UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[9],
        capacity.state.as_str(),
    )
}

/// write an explicit nullable fill range.
fn write_nullable_fill_range(
    writer: &mut JsonWriter,
    range: Option<&FillTimingCapacityFillRange>,
) -> Result<(), SailingRecommendationWireError> {
    // distinguish a fill range from explicit null
    if let Some(range) = range {
        writer.object(|object| {
            object.nullable_number("earliest", range.earliest)?;
            object.nullable_number("latest", range.latest)
        })
    } else {
        writer.null()
    }
}

/// write one optional v2 projection in source insertion order.
fn write_projection(
    writer: &mut JsonWriter,
    projection: &FillTimingCapacityProjection,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.field(CAPACITY_PROJECTION_FIELDS[0], |writer| {
            write_projection_rate(writer, &projection.rate)
        })?;
        object.number(CAPACITY_PROJECTION_FIELDS[1], projection.total_spaces)
    })
}

/// write one rate object in the source capacityProjection order.
fn write_projection_rate(
    writer: &mut JsonWriter,
    rate: &FillTimingCapacityProjectionRate,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.number(CAPACITY_PROJECTION_RATE_FIELDS[0], rate.maximum)?;
        object.number(CAPACITY_PROJECTION_RATE_FIELDS[1], rate.minimum)?;
        object.number(CAPACITY_PROJECTION_RATE_FIELDS[2], rate.most_likely)
    })
}

/// write one assessment in the source's explicit-plus-spread order.
fn write_assessment(
    writer: &mut JsonWriter,
    assessment: &SailingAssessment,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.string(SAILING_ASSESSMENT_SOURCE_FIELDS[0], &assessment.sailing_id)?;
        object.field(SAILING_ASSESSMENT_SOURCE_FIELDS[1], |writer| {
            // preserve explicit null capacity
            if let Some(capacity) = &assessment.capacity {
                write_capacity(writer, capacity)
            } else {
                writer.null()
            }
        })?;
        // eligibilityReason is inserted before the remaining sailing fields by the source
        object.field(SAILING_ASSESSMENT_SOURCE_FIELDS[2], |writer| {
            // preserve explicit null eligibility
            if let Some(reason) = assessment.eligibility_reason {
                writer.string(reason.as_str());
                Ok(())
            } else {
                writer.null()
            }
        })?;
        object.boolean(
            SAILING_ASSESSMENT_SOURCE_FIELDS[3],
            assessment.meets_operator_advice,
        )?;
        object.number(
            SAILING_ASSESSMENT_SOURCE_FIELDS[4],
            assessment.operator_advice_seconds,
        )?;
        object.number(
            SAILING_ASSESSMENT_SOURCE_FIELDS[5],
            assessment.operator_cutoff_seconds,
        )?;
        object.number(
            SAILING_ASSESSMENT_SOURCE_FIELDS[6],
            assessment.projected_departure_at,
        )?;
        object.number(
            SAILING_ASSESSMENT_SOURCE_FIELDS[7],
            assessment.scheduled_departure_at,
        )?;
        object.string(
            SAILING_ASSESSMENT_SOURCE_FIELDS[8],
            assessment.timing_assessment.as_str(),
        )?;
        object.string(SAILING_ASSESSMENT_SOURCE_FIELDS[9], &assessment.vessel_name)?;
        object.field(SAILING_ASSESSMENT_SOURCE_FIELDS[10], |writer| {
            write_chance(writer, &assessment.chance)
        })?;
        object.field(SAILING_ASSESSMENT_SOURCE_FIELDS[11], |writer| {
            write_nullable_spaces_range(writer, assessment.spaces_at_arrival_range.as_ref())
        })
    })
}

/// write one probability projection with optional forecast evidence.
fn write_chance(
    writer: &mut JsonWriter,
    chance: &SailingAssessmentChance,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        // select the actual constructor variant
        let fields = if chance.forecast_full_probability.is_some() {
            FORECAST_SAILING_CHANCE_FIELDS
        } else {
            SAILING_CHANCE_FIELDS
        };
        object.string(fields[0], chance.basis.as_str())?;
        object.nullable_number(fields[1], chance.capacity_probability)?;
        object.field(fields[2], |writer| {
            write_nullable_depletion_range(writer, chance.depletion_rate_range.as_ref())
        })?;
        // forecast evidence is absent rather than null when live evidence owns the estimate
        if let Some(value) = chance.forecast_full_probability {
            object.number(fields[3], value)?;
            object.string(fields[4], chance.model_version.as_str())?;
            object.field(fields[5], |writer| {
                writer.array(&chance.probabilities, |writer, value| match value {
                    Some(value) => writer.number(*value),
                    None => writer.null(),
                })
            })?;
            object.field(fields[6], |writer| {
                writer.array(&chance.timing_probabilities, |writer, value| {
                    writer.number(*value)
                })
            })
        } else {
            object.string(fields[3], chance.model_version.as_str())?;
            object.field(fields[4], |writer| {
                writer.array(&chance.probabilities, |writer, value| match value {
                    Some(value) => writer.number(*value),
                    None => writer.null(),
                })
            })?;
            object.field(fields[5], |writer| {
                writer.array(&chance.timing_probabilities, |writer, value| {
                    writer.number(*value)
                })
            })
        }
    })
}

/// write an explicit nullable depletion-rate range.
fn write_nullable_depletion_range(
    writer: &mut JsonWriter,
    range: Option<&SailingAssessmentChanceDepletionRateRange>,
) -> Result<(), SailingRecommendationWireError> {
    // distinguish a depletion range from explicit null
    if let Some(range) = range {
        writer.object(|object| {
            object.number(SAILING_DEPLETION_RATE_RANGE_FIELDS[0], range.maximum)?;
            object.number(SAILING_DEPLETION_RATE_RANGE_FIELDS[1], range.minimum)?;
            object.number(SAILING_DEPLETION_RATE_RANGE_FIELDS[2], range.most_likely)
        })
    } else {
        writer.null()
    }
}

/// write the source's maximum-before-minimum spaces range.
fn write_nullable_spaces_range(
    writer: &mut JsonWriter,
    range: Option<&SailingAssessmentSpacesAtArrivalRange>,
) -> Result<(), SailingRecommendationWireError> {
    // distinguish a spaces range from explicit null
    if let Some(range) = range {
        writer.object(|object| {
            object.number(SAILING_SPACES_AT_ARRIVAL_RANGE_FIELDS[0], range.maximum)?;
            object.number(SAILING_SPACES_AT_ARRIVAL_RANGE_FIELDS[1], range.minimum)
        })
    } else {
        writer.null()
    }
}

/// write the travel prior in its source constructor order.
fn write_uncertainty(
    writer: &mut JsonWriter,
    uncertainty: &TravelUncertainty,
) -> Result<(), SailingRecommendationWireError> {
    writer.object(|object| {
        object.number(
            TRAVEL_UNCERTAINTY_FIELDS[0],
            uncertainty.earliest_arrival_at,
        )?;
        object.number(TRAVEL_UNCERTAINTY_FIELDS[1], uncertainty.latest_arrival_at)?;
        object.string(
            TRAVEL_UNCERTAINTY_FIELDS[2],
            uncertainty.model_version.as_str(),
        )?;
        object.number(TRAVEL_UNCERTAINTY_FIELDS[3], uncertainty.width_seconds)
    })
}

#[cfg(test)]
#[path = "sailing_recommendation_wire_tests.rs"]
mod tests;
