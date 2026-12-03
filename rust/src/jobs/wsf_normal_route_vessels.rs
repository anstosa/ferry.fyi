//! Daily WSF normal-route vessel inference and ordered publication.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use js_number_text::number_to_string;

/// Preserve the current four-week sample window.
pub const NORMAL_ROUTE_SAMPLE_DAYS: usize = 28;

/// Preserve the current sampled-day normality threshold.
pub const NORMAL_ROUTE_MIN_DAY_RATIO: f64 = 0.75;

/// Preserve the current provider request pool bound.
pub const NORMAL_ROUTE_REQUEST_CONCURRENCY: usize = 5;

/// Keep one representative directed terminal pair for a route.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalRoutePair {
    pub arriving_id: String,
    pub departing_id: String,
    pub route_id: String,
}

/// Keep one schedule sailing after route and placeholder filtering.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalRouteVesselObservation {
    pub date: String,
    pub position: Option<f64>,
    pub route_id: String,
    pub vessel_id: String,
    pub vessel_name: String,
}

/// Carry the schedule fields read by observation classification.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfNormalRouteSailing {
    pub position: Option<f64>,
    pub route_ids: Vec<f64>,
    pub vessel_id: Option<f64>,
    pub vessel_name: Option<String>,
}

/// Carry one terminal-combination schedule in provider order.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfNormalRouteTerminalCombo {
    pub sailings: Vec<WsfNormalRouteSailing>,
}

/// Carry only terminal combinations read from a schedule response.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfNormalRouteSchedule {
    pub terminal_combos: Vec<WsfNormalRouteTerminalCombo>,
}

/// Preserve the complete persisted assignment projection.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalRouteVesselAssignment {
    pub calculated_at: i64,
    pub days_observed: usize,
    pub inference_notes: String,
    pub is_normal: bool,
    pub observed_dates: Vec<String>,
    pub positions: Vec<f64>,
    pub route_id: String,
    pub sailings_observed: usize,
    pub sample_days: usize,
    pub sample_end_date: String,
    pub sample_start_date: String,
    pub vessel_id: String,
    pub vessel_name: String,
}

/// Distinguish clearing unavailable capacity from publishing an inferred value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalRouteCapacity {
    Unset,
    Known { average: f64, maximum: f64 },
}

/// Keep provider, cache, and persistence operations inert and injectable.
pub trait NormalRouteVesselEffects {
    type Assignment;
    type Error;
    type Route;

    /// Project one calendar offset through the current WSF date rule.
    fn sample_date(&mut self, offset_days: usize) -> String;

    /// Read the rounded current epoch second after sample-date generation.
    fn calculated_at_seconds(&mut self) -> i64;

    /// Discover sorted, deduplicated route pairs for the first sample date.
    fn discover_route_pairs(
        &mut self,
        date: &str,
        concurrency: usize,
    ) -> Result<Vec<NormalRoutePair>, Self::Error>;

    /// Read the current in-memory route IDs before processing any pair.
    fn known_route_ids(&mut self) -> Vec<String>;

    /// Collect flattened observations in sample-date order for one route pair.
    fn collect_route_observations(
        &mut self,
        route_pair: &NormalRoutePair,
        sample_dates: &[String],
        concurrency: usize,
    ) -> Result<Vec<NormalRouteVesselObservation>, Self::Error>;

    /// Compare vessel labels using the validated source locale's collation.
    fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering;

    /// Read one cached vessel's vehicle capacity.
    fn vessel_capacity(&mut self, vessel_id: &str) -> Option<f64>;

    /// Find one cached route after capacity collection.
    fn find_route(&mut self, route_id: &str) -> Result<Option<Self::Route>, Self::Error>;

    /// Apply inferred capacity fields without saving the route yet.
    fn update_route_capacity(
        &mut self,
        route: &mut Self::Route,
        capacity: NormalRouteCapacity,
    ) -> Result<(), Self::Error>;

    /// Save one updated route cache entry.
    fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error>;

    /// Delete assignments absent from the new vessel ID set, or all when empty.
    fn delete_stale_assignments(
        &mut self,
        route_id: &str,
        retained_vessel_ids: &[String],
    ) -> Result<(), Self::Error>;

    /// Find one persisted route-vessel assignment.
    fn find_assignment(
        &mut self,
        route_id: &str,
        vessel_id: &str,
    ) -> Result<Option<Self::Assignment>, Self::Error>;

    /// Update one existing assignment before saving it.
    fn update_assignment(
        &mut self,
        existing: &mut Self::Assignment,
        assignment: &NormalRouteVesselAssignment,
    ) -> Result<(), Self::Error>;

    /// Save one updated existing assignment.
    fn save_assignment(&mut self, existing: &mut Self::Assignment) -> Result<(), Self::Error>;

    /// Create one assignment when no route-vessel row exists.
    fn create_assignment(
        &mut self,
        assignment: &NormalRouteVesselAssignment,
    ) -> Result<(), Self::Error>;
}

/// Name every rejecting dependency in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NormalRouteVesselPhase {
    DiscoverRoutePairs,
    CollectRouteObservations,
    FindRoute,
    UpdateRouteCapacity,
    SaveRouteCapacity,
    DeleteStaleAssignments,
    FindAssignment,
    UpdateAssignment,
    SaveAssignment,
    CreateAssignment,
}

/// Report sanitized progress without route, vessel, or provider details.
#[derive(Debug, Eq, PartialEq)]
pub struct NormalRouteVesselError<E> {
    pub normal_assignments: usize,
    pub phase: NormalRouteVesselPhase,
    pub processed_routes: usize,
    pub skipped_routes: usize,
    pub source: E,
}

/// Return the completion values used by the current summary log.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalRouteVesselResult {
    pub normal_assignments: usize,
    pub processed_routes: usize,
    pub route_ids: Vec<String>,
    pub routes_discovered: usize,
    pub skipped_routes: usize,
}

/// Infer persisted assignments from observations in provider order.
pub fn calculate_normal_route_vessel_assignments(
    route_id: &str,
    observations: &[NormalRouteVesselObservation],
    sample_dates: &[String],
    calculated_at: i64,
    mut compare_vessel_names: impl FnMut(&str, &str) -> Ordering,
) -> Vec<NormalRouteVesselAssignment> {
    let Some(sample_start_date) = sample_dates.first() else {
        return Vec::new();
    };
    let Some(sample_end_date) = sample_dates.last() else {
        return Vec::new();
    };
    let sample_days = sample_dates.len();
    let required_days = required_normal_days(sample_days);
    let mut assignment_indices = HashMap::new();
    let mut assignments: Vec<NormalRouteVesselAssignment> = Vec::new();
    // observations update the same vessel assignment in arrival order
    for observation in observations {
        let index = match assignment_indices.get(&observation.vessel_id) {
            Some(index) => *index,
            None => {
                let index = assignments.len();
                assignment_indices.insert(observation.vessel_id.clone(), index);
                assignments.push(NormalRouteVesselAssignment {
                    calculated_at,
                    days_observed: 0,
                    inference_notes: String::new(),
                    is_normal: false,
                    observed_dates: Vec::new(),
                    positions: Vec::new(),
                    route_id: route_id.to_owned(),
                    sailings_observed: 0,
                    sample_days,
                    sample_end_date: sample_end_date.clone(),
                    sample_start_date: sample_start_date.clone(),
                    vessel_id: observation.vessel_id.clone(),
                    vessel_name: observation.vessel_name.clone(),
                });
                index
            }
        };
        let assignment = &mut assignments[index];
        // set semantics count a sampled date only once per vessel
        if !assignment.observed_dates.contains(&observation.date) {
            assignment.observed_dates.push(observation.date.clone());
        }
        // the source drops falsey position zero but retains negative values
        if let Some(position) = observation
            .position
            .filter(|position| *position != 0.0 && !position.is_nan())
        {
            // source set membership matches accepted numbers
            if !assignment
                .positions
                .iter()
                .any(|existing| same_value_zero(*existing, position))
            {
                assignment.positions.push(position);
            }
        }
        assignment.sailings_observed += 1;
        assignment.vessel_name.clone_from(&observation.vessel_name);
    }
    // write only the final observable projection, not one per sailing
    for assignment in &mut assignments {
        assignment.days_observed = assignment.observed_dates.len();
        assignment.is_normal = assignment.days_observed >= required_days;
        assignment.inference_notes = inference_notes(
            assignment.is_normal,
            assignment.days_observed,
            sample_days,
            required_days,
        );
        assignment.observed_dates.sort();
        assignment
            .positions
            .sort_by(|left, right| left.partial_cmp(right).unwrap_or(Ordering::Equal));
    }
    // retain insertion order when the source locale regards labels as equivalent
    assignments.sort_by(|left, right| compare_vessel_names(&left.vessel_name, &right.vessel_name));
    assignments
}

/// Dedupe first route-pair results and sort their numeric WSF IDs.
pub fn select_representative_route_pairs(
    results: Vec<Option<NormalRoutePair>>,
) -> Vec<NormalRoutePair> {
    let mut seen_route_ids = HashSet::new();
    let mut pairs = Vec::new();
    // first successful pair for each route wins in result-index order
    for pair in results.into_iter().flatten() {
        if seen_route_ids.insert(pair.route_id.clone()) {
            pairs.push(pair);
        }
    }
    // WSF route IDs are numeric strings in the current provider contract
    pairs.sort_by(|left, right| compare_numeric_route_ids(&left.route_id, &right.route_id));
    pairs
}

/// Extract valid sailings from only the first terminal combination.
pub fn observations_from_schedule(
    route_pair: &NormalRoutePair,
    date: &str,
    response: Option<&WsfNormalRouteSchedule>,
) -> Vec<NormalRouteVesselObservation> {
    let Some(schedule) = response else {
        return Vec::new();
    };
    let Some(terminal_combo) = schedule.terminal_combos.first() else {
        return Vec::new();
    };
    let route_id = route_pair.route_id.parse::<f64>().ok();
    let mut observations = Vec::new();
    // schedule order is retained after route and placeholder filtering
    for sailing in &terminal_combo.sailings {
        if route_id.is_none_or(|route_id| {
            !sailing
                .route_ids
                .iter()
                .any(|candidate| same_value_zero(*candidate, route_id))
        }) {
            continue;
        }
        let Some(vessel_id) = sailing
            .vessel_id
            .filter(|vessel_id| *vessel_id != 0.0 && !vessel_id.is_nan())
        else {
            continue;
        };
        let Some(vessel_name) = sailing.vessel_name.as_ref().filter(|name| !name.is_empty()) else {
            continue;
        };
        let Ok(vessel_id) = number_to_string(vessel_id) else {
            continue;
        };
        observations.push(NormalRouteVesselObservation {
            date: date.to_owned(),
            position: sailing.position,
            route_id: route_pair.route_id.clone(),
            vessel_id: vessel_id.as_str().to_owned(),
            vessel_name: vessel_name.clone(),
        });
    }
    observations
}

/// compare binary64 values with source membership semantics.
fn same_value_zero(left: f64, right: f64) -> bool {
    left == right || (left.is_nan() && right.is_nan())
}

/// Run daily route inference with ordered capacity and persistence publication.
pub fn refresh_normal_route_vessels<E: NormalRouteVesselEffects>(
    effects: &mut E,
) -> Result<NormalRouteVesselResult, NormalRouteVesselError<E::Error>> {
    let sample_dates = (0..NORMAL_ROUTE_SAMPLE_DAYS)
        .map(|offset| effects.sample_date(offset))
        .collect::<Vec<_>>();
    let calculated_at = effects.calculated_at_seconds();
    let route_pairs = effects
        .discover_route_pairs(&sample_dates[0], NORMAL_ROUTE_REQUEST_CONCURRENCY)
        .map_err(|source| {
            route_error(NormalRouteVesselPhase::DiscoverRoutePairs, 0, 0, 0, source)
        })?;
    let known_route_ids = effects
        .known_route_ids()
        .into_iter()
        .collect::<HashSet<_>>();
    let route_ids = route_pairs
        .iter()
        .map(|pair| pair.route_id.clone())
        .collect::<Vec<_>>();
    let routes_discovered = route_pairs.len();
    let mut normal_assignments = 0;
    let mut processed_routes = 0;
    let mut skipped_routes = 0;
    // route pairs are processed serially after sorted discovery
    for route_pair in route_pairs {
        // an empty route cache intentionally disables unknown-route filtering
        if !known_route_ids.is_empty() && !known_route_ids.contains(&route_pair.route_id) {
            skipped_routes += 1;
            continue;
        }
        let observations = effects
            .collect_route_observations(
                &route_pair,
                &sample_dates,
                NORMAL_ROUTE_REQUEST_CONCURRENCY,
            )
            .map_err(|source| {
                route_error(
                    NormalRouteVesselPhase::CollectRouteObservations,
                    processed_routes,
                    skipped_routes,
                    normal_assignments,
                    source,
                )
            })?;
        let assignments = calculate_normal_route_vessel_assignments(
            &route_pair.route_id,
            &observations,
            &sample_dates,
            calculated_at,
            |left, right| effects.compare_vessel_names(left, right),
        );
        normal_assignments += assignments
            .iter()
            .filter(|assignment| assignment.is_normal)
            .count();
        publish_route_capacity(
            effects,
            &route_pair.route_id,
            &assignments,
            processed_routes,
            skipped_routes,
            normal_assignments,
        )?;
        persist_assignments(
            effects,
            &route_pair.route_id,
            &assignments,
            processed_routes,
            skipped_routes,
            normal_assignments,
        )?;
        processed_routes += 1;
    }
    Ok(NormalRouteVesselResult {
        normal_assignments,
        processed_routes,
        route_ids,
        routes_discovered,
        skipped_routes,
    })
}

/// Publish the route's inferred average and maximum before assignment writes.
fn publish_route_capacity<E: NormalRouteVesselEffects>(
    effects: &mut E,
    route_id: &str,
    assignments: &[NormalRouteVesselAssignment],
    processed_routes: usize,
    skipped_routes: usize,
    normal_assignments: usize,
) -> Result<(), NormalRouteVesselError<E::Error>> {
    let capacities = assignments
        .iter()
        .filter(|assignment| assignment.is_normal)
        .filter_map(|assignment| effects.vessel_capacity(&assignment.vessel_id))
        .filter(|capacity| *capacity != 0.0 && !capacity.is_nan())
        .collect::<Vec<_>>();
    let route = effects.find_route(route_id).map_err(|source| {
        route_error(
            NormalRouteVesselPhase::FindRoute,
            processed_routes,
            skipped_routes,
            normal_assignments,
            source,
        )
    })?;
    let Some(mut route) = route else {
        return Ok(());
    };
    let capacity = calculate_route_capacity(&capacities);
    effects
        .update_route_capacity(&mut route, capacity)
        .map_err(|source| {
            route_error(
                NormalRouteVesselPhase::UpdateRouteCapacity,
                processed_routes,
                skipped_routes,
                normal_assignments,
                source,
            )
        })?;
    effects.save_route(&mut route).map_err(|source| {
        route_error(
            NormalRouteVesselPhase::SaveRouteCapacity,
            processed_routes,
            skipped_routes,
            normal_assignments,
            source,
        )
    })
}

/// Persist stale deletion before assignment upserts in vessel-name order.
fn persist_assignments<E: NormalRouteVesselEffects>(
    effects: &mut E,
    route_id: &str,
    assignments: &[NormalRouteVesselAssignment],
    processed_routes: usize,
    skipped_routes: usize,
    normal_assignments: usize,
) -> Result<(), NormalRouteVesselError<E::Error>> {
    let retained_vessel_ids = assignments
        .iter()
        .map(|assignment| assignment.vessel_id.clone())
        .collect::<Vec<_>>();
    effects
        .delete_stale_assignments(route_id, &retained_vessel_ids)
        .map_err(|source| {
            route_error(
                NormalRouteVesselPhase::DeleteStaleAssignments,
                processed_routes,
                skipped_routes,
                normal_assignments,
                source,
            )
        })?;
    // each assignment lookup and write settles before the next vessel starts
    for assignment in assignments {
        let existing = effects
            .find_assignment(&assignment.route_id, &assignment.vessel_id)
            .map_err(|source| {
                route_error(
                    NormalRouteVesselPhase::FindAssignment,
                    processed_routes,
                    skipped_routes,
                    normal_assignments,
                    source,
                )
            })?;
        // existing rows update and save while missing rows create directly
        match existing {
            Some(mut existing) => {
                effects
                    .update_assignment(&mut existing, assignment)
                    .map_err(|source| {
                        route_error(
                            NormalRouteVesselPhase::UpdateAssignment,
                            processed_routes,
                            skipped_routes,
                            normal_assignments,
                            source,
                        )
                    })?;
                effects.save_assignment(&mut existing).map_err(|source| {
                    route_error(
                        NormalRouteVesselPhase::SaveAssignment,
                        processed_routes,
                        skipped_routes,
                        normal_assignments,
                        source,
                    )
                })?;
            }
            None => effects.create_assignment(assignment).map_err(|source| {
                route_error(
                    NormalRouteVesselPhase::CreateAssignment,
                    processed_routes,
                    skipped_routes,
                    normal_assignments,
                    source,
                )
            })?,
        }
    }
    Ok(())
}

/// Calculate the current one-decimal route capacity projection.
pub(super) fn calculate_route_capacity(capacities: &[f64]) -> NormalRouteCapacity {
    if capacities.is_empty() {
        return NormalRouteCapacity::Unset;
    }
    let total = capacities.iter().sum::<f64>();
    let average = ((total / capacities.len() as f64) * 10.0).round() / 10.0;
    let maximum = capacities.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    NormalRouteCapacity::Known { average, maximum }
}

/// Calculate the inclusive sampled-day threshold.
fn required_normal_days(sample_days: usize) -> usize {
    (sample_days as f64 * NORMAL_ROUTE_MIN_DAY_RATIO).ceil() as usize
}

/// Preserve the exact persisted explanatory sentence.
fn inference_notes(
    is_normal: bool,
    days_observed: usize,
    sample_days: usize,
    required_days: usize,
) -> String {
    if is_normal {
        return format!(
            "Observed on {days_observed}/{sample_days} sampled days; treated as normal because threshold is {required_days} days."
        );
    }
    format!(
        "Observed on {days_observed}/{sample_days} sampled days; retained as non-normal observed assignment because threshold is {required_days} days."
    )
}

/// Compare numeric WSF route IDs and retain input order for nonnumeric IDs.
fn compare_numeric_route_ids(left: &str, right: &str) -> Ordering {
    match (left.parse::<f64>(), right.parse::<f64>()) {
        (Ok(left), Ok(right)) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
        _ => Ordering::Equal,
    }
}

/// Construct one phase-tagged error at the current serial route boundary.
fn route_error<E>(
    phase: NormalRouteVesselPhase,
    processed_routes: usize,
    skipped_routes: usize,
    normal_assignments: usize,
    source: E,
) -> NormalRouteVesselError<E> {
    NormalRouteVesselError {
        normal_assignments,
        phase,
        processed_routes,
        skipped_routes,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateNormalRouteVessels.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/normal-route-vessels.test.ts");

    // prove threshold, unique days, sailing counts, positions, notes, and name order
    #[test]
    fn assignment_classification_matches_current_source() {
        let dates = sample_dates();
        let mut observations = dates[..21]
            .iter()
            .map(|date| observation("6", "25", "Puyallup", date, Some(1.0)))
            .collect::<Vec<_>>();
        observations.push(observation("6", "25", "Puyallup", &dates[0], Some(2.0)));
        observations.push(observation("6", "33", "Chelan", &dates[0], Some(0.0)));
        let assignments = calculate_normal_route_vessel_assignments(
            "6",
            &observations,
            &dates,
            1_782_300_000,
            str::cmp,
        );
        assert_eq!(assignments[0].vessel_name, "Chelan");
        assert!(assignments[0].positions.is_empty());
        assert!(!assignments[0].is_normal);
        assert_eq!(assignments[1].days_observed, 21);
        assert_eq!(assignments[1].sailings_observed, 22);
        assert_eq!(assignments[1].positions, vec![1.0, 2.0]);
        assert!(assignments[1].is_normal);
        assert_eq!(
            assignments[1].inference_notes,
            "Observed on 21/28 sampled days; treated as normal because threshold is 21 days."
        );
        assert!(NODE_TEST.contains("counts multiple sailings on the same day once"));
    }

    // follow the explicit source comparator without reordering equivalent names
    #[test]
    fn uses_source_collation_and_keeps_equivalent_labels_stable() {
        let dates = sample_dates();
        let labels = ["zeta", "Álpha", "alpha", "Alpha", "Alpha"];
        let order = ["alpha", "Alpha", "Álpha", "zeta"];
        let observations = labels
            .iter()
            .enumerate()
            .map(|(index, name)| observation("6", &index.to_string(), name, &dates[0], None))
            .collect::<Vec<_>>();
        // use the fixed ordering also asserted by the actual node fixture
        let result = calculate_normal_route_vessel_assignments(
            "6",
            &observations,
            &dates,
            0,
            |left, right| {
                let left = order.iter().position(|label| *label == left).unwrap();
                let right = order.iter().position(|label| *label == right).unwrap();
                left.cmp(&right)
            },
        );
        assert_eq!(
            result
                .iter()
                .map(|row| row.vessel_id.as_str())
                .collect::<Vec<_>>(),
            ["2", "3", "4", "1", "0"]
        );
    }

    // prove first representative pair wins before numeric route sorting
    #[test]
    fn route_pair_selection_deduplicates_in_result_order() {
        let selected = select_representative_route_pairs(vec![
            Some(route_pair("9", "1", "2")),
            None,
            Some(route_pair("6", "3", "4")),
            Some(route_pair("6", "5", "6")),
        ]);
        assert_eq!(
            selected,
            vec![route_pair("6", "3", "4"), route_pair("9", "1", "2")]
        );
        assert!(NODE_SOURCE.contains("if (!routePairs.has(routePair.routeId))"));
    }

    // prove first-combo, route, placeholder, and nullish-position filtering
    #[test]
    fn schedule_observations_match_current_guards() {
        let pair = route_pair("6", "3", "4");
        let schedule = WsfNormalRouteSchedule {
            terminal_combos: vec![
                WsfNormalRouteTerminalCombo {
                    sailings: vec![
                        sailing(vec![6.0], Some(25.0), Some("Puyallup"), Some(0.0)),
                        sailing(vec![9.0], Some(26.0), Some("Tacoma"), Some(1.0)),
                        sailing(vec![6.0], Some(0.0), Some("Placeholder"), Some(2.0)),
                        sailing(vec![6.0], Some(27.0), Some(""), Some(3.0)),
                    ],
                },
                WsfNormalRouteTerminalCombo {
                    sailings: vec![sailing(vec![6.0], Some(28.0), Some("Ignored"), Some(4.0))],
                },
            ],
        };
        assert_eq!(
            observations_from_schedule(&pair, "2026-07-01", Some(&schedule)),
            vec![observation("6", "25", "Puyallup", "2026-07-01", Some(0.0))]
        );
        assert!(observations_from_schedule(&pair, "date", None).is_empty());
    }

    // prove binary64 membership, ECMAScript ID text and numeric Set ordering
    #[test]
    fn fractional_schedule_numbers_survive_assignment_projection() {
        let pair = route_pair("6.5", "3", "4");
        let schedule = WsfNormalRouteSchedule {
            terminal_combos: vec![WsfNormalRouteTerminalCombo {
                sailings: vec![
                    sailing(vec![6.5], Some(25.5), Some("Fractional"), Some(2.5)),
                    sailing(vec![6.5], Some(25.5), Some("Fractional"), Some(-0.0)),
                    sailing(vec![6.5], Some(25.5), Some("Fractional"), Some(1.25)),
                    sailing(vec![6.5], Some(25.5), Some("Fractional"), Some(2.5)),
                ],
            }],
        };
        let observations = observations_from_schedule(&pair, "2026-07-01", Some(&schedule));
        assert_eq!(observations[0].vessel_id, "25.5");
        let assignments = calculate_normal_route_vessel_assignments(
            "6.5",
            &observations,
            &["2026-07-01".to_owned()],
            0,
            str::cmp,
        );
        assert_eq!(assignments[0].positions, [1.25, 2.5]);
        assert_eq!(assignments[0].sailings_observed, 4);
    }

    // prove capacity publication precedes serial persistence and unknown routes skip
    #[test]
    fn orchestration_preserves_route_and_assignment_effect_order() {
        let dates = sample_dates();
        let mut observations = dates[..21]
            .iter()
            .map(|date| observation("6", "25", "Puyallup", date, Some(1.0)))
            .collect::<Vec<_>>();
        observations.push(observation("6", "33", "Chelan", &dates[0], Some(2.0)));
        let mut effects = Effects::new(vec![route_pair("6", "3", "4"), route_pair("9", "1", "2")]);
        effects.known_routes = vec!["6".to_owned()];
        effects.observations = observations;
        effects.capacities.insert("25".to_owned(), 120.0);
        effects.existing_assignments.insert("25".to_owned());
        let result = refresh_normal_route_vessels(&mut effects).unwrap();
        assert_eq!(
            result,
            NormalRouteVesselResult {
                normal_assignments: 1,
                processed_routes: 1,
                route_ids: vec!["6".to_owned(), "9".to_owned()],
                routes_discovered: 2,
                skipped_routes: 1,
            }
        );
        let after_dates = NORMAL_ROUTE_SAMPLE_DAYS;
        assert_eq!(effects.calls[after_dates], Call::Clock);
        assert_eq!(
            effects.calls[after_dates + 1],
            Call::Discover("2026-07-01".to_owned(), 5)
        );
        assert_eq!(effects.calls[after_dates + 2], Call::KnownRoutes);
        assert_eq!(
            &effects.calls[after_dates + 3..],
            &[
                Call::Observations("6".to_owned(), 28, 5),
                Call::Capacity("25".to_owned()),
                Call::FindRoute("6".to_owned()),
                Call::UpdateRoute(NormalRouteCapacity::Known {
                    average: 120.0,
                    maximum: 120.0,
                }),
                Call::SaveRoute("6".to_owned()),
                Call::DeleteStale("6".to_owned(), vec!["33".to_owned(), "25".to_owned()]),
                Call::FindAssignment("6".to_owned(), "33".to_owned()),
                Call::CreateAssignment("33".to_owned()),
                Call::FindAssignment("6".to_owned(), "25".to_owned()),
                Call::UpdateAssignment("25".to_owned()),
                Call::SaveAssignment("25".to_owned()),
            ]
        );
    }

    // prove persistence failure retains the earlier route capacity mutation
    #[test]
    fn stale_delete_failure_stops_assignment_publication_after_capacity_save() {
        let mut effects = Effects::new(vec![route_pair("6", "3", "4")]);
        effects.observations = Vec::new();
        effects.fail = Some(CallKind::DeleteStale);
        let error = refresh_normal_route_vessels(&mut effects).unwrap_err();
        assert_eq!(error.phase, NormalRouteVesselPhase::DeleteStaleAssignments);
        assert!(
            effects
                .calls
                .contains(&Call::UpdateRoute(NormalRouteCapacity::Unset))
        );
        assert!(effects.calls.contains(&Call::SaveRoute("6".to_owned())));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::FindAssignment(_, _) | Call::CreateAssignment(_)))
        );
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        SampleDate(usize),
        Clock,
        Discover(String, usize),
        KnownRoutes,
        Observations(String, usize, usize),
        Capacity(String),
        FindRoute(String),
        UpdateRoute(NormalRouteCapacity),
        SaveRoute(String),
        DeleteStale(String, Vec<String>),
        FindAssignment(String, String),
        UpdateAssignment(String),
        SaveAssignment(String),
        CreateAssignment(String),
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum CallKind {
        DeleteStale,
    }

    #[derive(Clone, Debug)]
    struct FakeRoute {
        id: String,
    }

    #[derive(Clone, Debug)]
    struct FakeAssignment {
        vessel_id: String,
    }

    struct Effects {
        calls: Vec<Call>,
        capacities: HashMap<String, f64>,
        existing_assignments: HashSet<String>,
        fail: Option<CallKind>,
        known_routes: Vec<String>,
        observations: Vec<NormalRouteVesselObservation>,
        route_pairs: Vec<NormalRoutePair>,
    }

    impl Effects {
        /// Construct a successful orchestration fixture.
        fn new(route_pairs: Vec<NormalRoutePair>) -> Self {
            Self {
                calls: Vec::new(),
                capacities: HashMap::new(),
                existing_assignments: HashSet::new(),
                fail: None,
                known_routes: Vec::new(),
                observations: Vec::new(),
                route_pairs,
            }
        }
    }

    impl NormalRouteVesselEffects for Effects {
        type Assignment = FakeAssignment;
        type Error = &'static str;
        type Route = FakeRoute;

        /// Return one deterministic sample date.
        fn sample_date(&mut self, offset_days: usize) -> String {
            self.calls.push(Call::SampleDate(offset_days));
            format!("2026-07-{:02}", offset_days + 1)
        }

        /// Return one deterministic rounded clock.
        fn calculated_at_seconds(&mut self) -> i64 {
            self.calls.push(Call::Clock);
            1_782_300_000
        }

        /// Return scripted sorted route pairs.
        fn discover_route_pairs(
            &mut self,
            date: &str,
            concurrency: usize,
        ) -> Result<Vec<NormalRoutePair>, Self::Error> {
            self.calls
                .push(Call::Discover(date.to_owned(), concurrency));
            Ok(self.route_pairs.clone())
        }

        /// Return scripted known route IDs.
        fn known_route_ids(&mut self) -> Vec<String> {
            self.calls.push(Call::KnownRoutes);
            self.known_routes.clone()
        }

        /// Return observations only for the scripted processed route.
        fn collect_route_observations(
            &mut self,
            route_pair: &NormalRoutePair,
            sample_dates: &[String],
            concurrency: usize,
        ) -> Result<Vec<NormalRouteVesselObservation>, Self::Error> {
            self.calls.push(Call::Observations(
                route_pair.route_id.clone(),
                sample_dates.len(),
                concurrency,
            ));
            Ok(self.observations.clone())
        }

        // these fixture labels have an ordering equivalent to byte ordering
        fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering {
            left.cmp(right)
        }

        /// Return one scripted vessel capacity.
        fn vessel_capacity(&mut self, vessel_id: &str) -> Option<f64> {
            self.calls.push(Call::Capacity(vessel_id.to_owned()));
            self.capacities.get(vessel_id).copied()
        }

        /// Return a cached route for every processed fixture pair.
        fn find_route(&mut self, route_id: &str) -> Result<Option<Self::Route>, Self::Error> {
            self.calls.push(Call::FindRoute(route_id.to_owned()));
            Ok(Some(FakeRoute {
                id: route_id.to_owned(),
            }))
        }

        /// Record the inferred route capacity.
        fn update_route_capacity(
            &mut self,
            _route: &mut Self::Route,
            capacity: NormalRouteCapacity,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateRoute(capacity));
            Ok(())
        }

        /// Record the route save after capacity update.
        fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error> {
            self.calls.push(Call::SaveRoute(route.id.clone()));
            Ok(())
        }

        /// Record and optionally reject stale deletion.
        fn delete_stale_assignments(
            &mut self,
            route_id: &str,
            retained_vessel_ids: &[String],
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::DeleteStale(
                route_id.to_owned(),
                retained_vessel_ids.to_vec(),
            ));
            if self.fail == Some(CallKind::DeleteStale) {
                return Err("fixture failure");
            }
            Ok(())
        }

        /// Return one scripted existing assignment.
        fn find_assignment(
            &mut self,
            route_id: &str,
            vessel_id: &str,
        ) -> Result<Option<Self::Assignment>, Self::Error> {
            self.calls.push(Call::FindAssignment(
                route_id.to_owned(),
                vessel_id.to_owned(),
            ));
            Ok(self
                .existing_assignments
                .contains(vessel_id)
                .then(|| FakeAssignment {
                    vessel_id: vessel_id.to_owned(),
                }))
        }

        /// Record one existing assignment mutation.
        fn update_assignment(
            &mut self,
            existing: &mut Self::Assignment,
            _assignment: &NormalRouteVesselAssignment,
        ) -> Result<(), Self::Error> {
            self.calls
                .push(Call::UpdateAssignment(existing.vessel_id.clone()));
            Ok(())
        }

        /// Record one existing assignment save.
        fn save_assignment(&mut self, existing: &mut Self::Assignment) -> Result<(), Self::Error> {
            self.calls
                .push(Call::SaveAssignment(existing.vessel_id.clone()));
            Ok(())
        }

        /// Record one missing assignment create.
        fn create_assignment(
            &mut self,
            assignment: &NormalRouteVesselAssignment,
        ) -> Result<(), Self::Error> {
            self.calls
                .push(Call::CreateAssignment(assignment.vessel_id.clone()));
            Ok(())
        }
    }

    /// Construct the current 28-day fixture dates.
    fn sample_dates() -> Vec<String> {
        (1..=28).map(|day| format!("2026-07-{day:02}")).collect()
    }

    /// Construct one observation fixture.
    fn observation(
        route_id: &str,
        vessel_id: &str,
        vessel_name: &str,
        date: &str,
        position: Option<f64>,
    ) -> NormalRouteVesselObservation {
        NormalRouteVesselObservation {
            date: date.to_owned(),
            position,
            route_id: route_id.to_owned(),
            vessel_id: vessel_id.to_owned(),
            vessel_name: vessel_name.to_owned(),
        }
    }

    /// Construct one representative route pair fixture.
    fn route_pair(route_id: &str, departing_id: &str, arriving_id: &str) -> NormalRoutePair {
        NormalRoutePair {
            arriving_id: arriving_id.to_owned(),
            departing_id: departing_id.to_owned(),
            route_id: route_id.to_owned(),
        }
    }

    /// Construct one raw sailing fixture.
    fn sailing(
        route_ids: Vec<f64>,
        vessel_id: Option<f64>,
        vessel_name: Option<&str>,
        position: Option<f64>,
    ) -> WsfNormalRouteSailing {
        WsfNormalRouteSailing {
            position,
            route_ids,
            vessel_id,
            vessel_name: vessel_name.map(str::to_owned),
        }
    }
}
