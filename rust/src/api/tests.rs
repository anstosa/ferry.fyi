#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

#[path = "mod.rs"]
mod api;
#[path = "../contract/mod.rs"]
// mirror the public generated-contract root used by isolated no-std checks
pub mod contract;

#[path = "sailing_recommendations_tests.rs"]
mod sailing_recommendations_tests;

use api::camera_frames::{
    CameraFrameApiEnvelope, CameraFrameReadOutcome, CameraFrameResponseBody,
    handle_get_camera_frames, parse_camera_ids, select_known_camera_ids,
};
use api::camera_line_detection::{
    CameraLineDetectionApiEnvelope, CameraLineDetectionReadOutcome,
    CameraLineDetectionResponseBody, CameraLineDetectionStatusWireOrder,
    MAX_PUBLIC_LINE_DETECTION_CAMERA_IDS, handle_get_camera_line_detections,
    select_public_line_detection_camera_ids,
};
use api::current_schedule::{
    PublicScheduleResult, ScheduleErrorBody, ScheduleReadOutcome, ScheduleResponse,
    handle_current_schedule, handle_dated_schedule,
};
use api::fares::{
    FARE_CACHE_FRESH_SECONDS, FARE_CACHE_STALE_SECONDS, FareCatalogApiEnvelope,
    FareCatalogCacheDecision, FareCatalogCacheReadOutcome, FareCatalogFetchDecision,
    FareCatalogProviderOutcome, FareCatalogReadOutcome, FareCatalogResponseBody, FareCatalogResult,
    FareProviderUnavailableReason, FareQuoteApiEnvelope, FareQuoteCacheDecision,
    FareQuoteCacheReadOutcome, FareQuoteCandidate, FareQuoteFetchDecision, FareQuotePolicyDecision,
    FareQuoteProviderOutcome, FareQuoteReadOutcome, FareQuoteResponseBody,
    PublicFareCatalogOutcome, PublicFareQuoteOutcome, canonical_fare_selections,
    complete_fare_catalog_fetch, complete_fare_quote_fetch, evaluate_fare_catalog_cache,
    evaluate_fare_quote_cache, evaluate_fare_quote_stale_fallback,
    fare_quote_cache_lookup_required, handle_get_fare_catalog, handle_post_fare_quote,
    parse_fare_catalog_request, parse_fare_quote_request,
};
use api::leaderboards::{
    PublicLeaderboardApiEnvelope, PublicLeaderboardErrorBody, PublicLeaderboardFeatureOutcome,
    PublicLeaderboardKind, PublicLeaderboardPeriodQuery, PublicLeaderboardProfile,
    PublicLeaderboardReadOutcome, PublicLeaderboardRequestDecision, PublicLeaderboardResponseBody,
    PublicLeaderboardRow, assemble_public_leaderboard, begin_get_public_leaderboard,
    complete_get_public_leaderboard, eligible_supporter_subjects,
};
use api::public_features::{
    FeatureFlagRow, PublicFeatureFlagRows, PublicFeatureReadOutcome, WsfStatus,
    handle_get_public_features,
};
use api::terminals::{
    PublicTerminalResult, TerminalApiEnvelope, TerminalDetailReadOutcome,
    TerminalDirectoryReadOutcome, TerminalDockReadOutcome, TerminalErrorBody, TerminalResponseBody,
    TerminalStatusBody, apply_terminal_docks, assemble_public_terminals, classify_public_terminal,
    handle_get_terminal, handle_list_terminals,
};
use api::vessels::{
    PublicVesselResult, VesselApiEnvelope, VesselDetailReadOutcome, VesselDirectoryReadOutcome,
    VesselErrorBody, VesselResponseBody, VesselSnapshotReadOutcome, VesselSnapshotRow,
    VesselStatusBody, assemble_public_vessel_snapshot, classify_public_vessel, handle_get_vessel,
    handle_get_vessel_snapshot, handle_list_vessels, vessel_refresh_failure_response,
};
use contract::{
    Address, AuthClass, BULLETIN_SOURCE_SHA256, CAMERA_DETECTION_SOURCE_SHA256,
    CAMERA_FRAME_SOURCE_SHA256, CAMERA_SOURCE_SHA256, CacheClass, CameraAreaOccupancy,
    CameraAreaOccupancyState, CameraAreaOccupancyType, CameraFrameStatus,
    CameraLineDetectionDisposition, CameraLineDetectionStatus, CancellationReason,
    FARE_SOURCE_SHA256, FareCatalog, FareCatalogKind, FareCurrentCatalogResponseState,
    FareCurrentQuoteResponseState, FareDefaultRate, FareDefaultRateComparison,
    FareDefaultRateState, FareDefaultRates, FareFreshness, FareLineItemSelection, FareNoFare,
    FareNoFareKind, FareNoFareResponseState, FareQuote, FareQuoteKind, FareQuoteRequest,
    FareStaleQuoteResponseState, FareTotal, FareTotalType, FareTripRequest,
    FareUnavailableResponseReason, FareUnavailableResponseState, ForecastConfidence,
    ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass, ForecastSource, GpsDelayConfidence,
    GpsDelayDetailsSource, HttpMethod, LEADERBOARD_SOURCE_SHA256, LeaderboardPeriod, Level,
    PUBLIC_API_OPERATIONS, ROUTE_SOURCE_SHA256, Route, SCHEDULE_SCHEMA_SHA256,
    SCHEDULE_SOURCE_SHA256, SOURCE_PROVENANCE, Schedule, TERMINAL_LOCATION_SOURCE_SHA256,
    TERMINAL_SOURCE_SHA256, Terminal, TerminalInfo, TerminalLocation, TerminalPoint,
    VESSEL_SOURCE_SHA256, Vessel, VesselInfo,
};

// build one minimal response through the generated canonical schedule type
fn schedule_fixture() -> Schedule {
    Schedule {
        date: "2026-07-15".into(),
        key: "7-8".into(),
        valid_range: None,
        slots: Vec::new(),
        terminal_id: "7".into(),
        mate_id: "8".into(),
        source_updated_at: None,
    }
}

// build one complete fixture through the generated canonical vessel type
fn vessel_fixture(id: &str) -> Vessel {
    Vessel {
        abbreviation: "FV".into(),
        arriving_terminal_id: None,
        departing_terminal_id: None,
        beam: "80 ft".into(),
        class_id: "fixture".into(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: true,
        has_wi_fi: false,
        heading: None,
        horsepower: 8_000.0,
        id: id.into(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 12.0,
        mmsi: None,
        name: format!("Fixture Vessel {id}"),
        passenger_capacity: 500.0,
        speed: 15.0,
        tall_vehicle_capacity: 15.0,
        vessel_watch_url: format!("https://example.invalid/vessel/{id}"),
        vehicle_capacity: 80.0,
        weight: 500.0,
        year_built: 2_010.0,
        year_rebuilt: None,
    }
}

// project one status list through the public snapshot assembly port
fn snapshot_fixture(status_times: &str) -> contract::VesselSnapshot {
    let mut rows = BTreeMap::new();
    // retain every synthetic model observation by its exact string key
    for (index, value) in status_times.split(',').enumerate() {
        let id = (index + 8).to_string();
        let status_updated_at_ms = match value {
            "inf" => Some(f64::INFINITY),
            "missing" => None,
            "nan" => Some(f64::NAN),
            value => Some(value.parse().expect("fixture timestamp should be numeric")),
        };
        rows.insert(
            id.clone(),
            VesselSnapshotRow {
                status_updated_at_ms,
                vessel: vessel_fixture(&id),
            },
        );
    }
    assemble_public_vessel_snapshot(rows)
}

// build one empty canonical terminal information record
fn terminal_info_fixture() -> TerminalInfo {
    TerminalInfo {
        ada: None,
        airport: None,
        bicycle: None,
        construction: None,
        food: None,
        lost: None,
        motorcycle: None,
        parking: None,
        security: None,
        train: None,
        truck: None,
    }
}

// build one terminal leaf with optional public fields omitted
fn terminal_leaf_fixture(
    id: &str,
    abbreviation: &str,
    name: &str,
    city: &str,
    latitude: f64,
    longitude: f64,
) -> Terminal {
    Terminal {
        abbreviation: abbreviation.into(),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        has_food: false,
        id: id.into(),
        info: terminal_info_fixture(),
        location: TerminalLocation {
            link: None,
            latitude,
            longitude,
            address: Address {
                line1: None,
                line2: None,
                city: Some(city.into()),
                state: None,
                zip: None,
            },
        },
        name: name.into(),
        wait_times: Vec::new(),
        mates: None,
        popularity: 1.0,
        routes: None,
        vessel_watch_url: None,
        terminal_url: None,
    }
}

// build one recursive terminal fixture with a canonical route mapping
fn terminal_fixture() -> Terminal {
    let mate = terminal_leaf_fixture(
        "3",
        "MT",
        "Fixture Mate",
        "Bainbridge Island",
        47.61,
        -122.5,
    );
    let mut routes = BTreeMap::new();
    routes.insert(
        "1".into(),
        Route {
            id: "1".into(),
            abbreviation: "TT-MT".into(),
            date: "2026-11-23".into(),
            description: "Fixture route".into(),
            crossing_time: 35.0,
            terminal_ids: vec!["7".into(), "3".into()],
            average_vehicle_capacity: None,
            galley_hours: None,
            normal_vehicle_capacity: None,
            normal_vehicle_max_capacity: None,
        },
    );
    let mut terminal =
        terminal_leaf_fixture("7", "TT", "Fixture Terminal", "Seattle", 47.6, -122.33);
    terminal.mates = Some(vec![mate]);
    terminal.popularity = 2.0;
    terminal.routes = Some(routes);
    terminal
}

// return the exact synthetic dock effect used by node parity fixtures
fn terminal_dock_outcome(state: &str) -> TerminalDockReadOutcome {
    match state {
        "available" => TerminalDockReadOutcome::Completed(BTreeMap::from([
            (
                "3".into(),
                TerminalPoint {
                    latitude: 47.63,
                    longitude: -122.52,
                },
            ),
            (
                "7".into(),
                TerminalPoint {
                    latitude: 47.62,
                    longitude: -122.32,
                },
            ),
        ])),
        "error" | "unused" => TerminalDockReadOutcome::Failed,
        _ => panic!("unknown terminal dock fixture state"),
    }
}

// build one exact canonical fare request key
fn fare_request_fixture(trip_date: &str) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        round_trip: false,
        trip_date: trip_date.into(),
    }
}

// build source freshness retained by catalog and no-fare fixtures
fn fare_freshness_fixture(fetched_at: f64) -> FareFreshness {
    FareFreshness {
        fetched_at,
        source_cache_flush_date: Some("generation-1".into()),
        valid_from: "2026-01-01".into(),
        valid_through: "2026-12-31".into(),
        policy_version: "test-v1".into(),
    }
}

// build one empty but complete canonical fare catalog
fn fare_catalog_fixture(request: FareTripRequest, fetched_at: f64) -> FareCatalog {
    FareCatalog {
        collection_description: None,
        fares: Vec::new(),
        freshness: fare_freshness_fixture(fetched_at),
        kind: FareCatalogKind::Catalog,
        request,
    }
}

// build one policy-declared canonical no-fare result
fn fare_no_fare_fixture(request: FareTripRequest, fetched_at: f64) -> FareNoFare {
    FareNoFare {
        freshness: fare_freshness_fixture(fetched_at),
        kind: FareNoFareKind::NoFare,
        message: Some("No fare is collected in this direction.".into()),
        request,
        source_url: Some("https://example.invalid/no-fare".into()),
    }
}

// build the public quote selection used by current node fixtures
fn fare_line_items_fixture(quantity: f64) -> Vec<FareLineItemSelection> {
    vec![FareLineItemSelection {
        fare_line_item_id: 101.0,
        quantity,
    }]
}

// build one provider-normalized canonical quote
fn fare_quote_fixture(
    request: &FareQuoteRequest,
    fetched_at: f64,
    candidate_state: &str,
) -> FareQuote {
    let line_items = match candidate_state {
        "mismatch" => fare_line_items_fixture(1.0),
        _ => canonical_fare_selections(&request.line_items)
            .expect("quote fixture selections should be canonical"),
    };
    let policy_version = match candidate_state {
        "policy-rejected" => "wrong-v1",
        _ => "test-v1",
    };
    let mut freshness = fare_freshness_fixture(fetched_at);
    freshness.policy_version = policy_version.into();
    FareQuote {
        freshness,
        kind: FareQuoteKind::Quote,
        request: FareQuoteRequest {
            arriving_terminal_id: request.arriving_terminal_id.clone(),
            departing_terminal_id: request.departing_terminal_id.clone(),
            line_items,
            round_trip: true,
            trip_date: request.trip_date.clone(),
        },
        totals: vec![FareTotal {
            amount: 18.5,
            brief_description: "Total".into(),
            description: "Official total".into(),
            r#type: FareTotalType::Total,
        }],
    }
}

// bind one stored quote to the current policy validation output
fn fare_quote_candidate(
    request: &FareQuoteRequest,
    fetched_at: f64,
    candidate_state: &str,
) -> FareQuoteCandidate {
    // model the reviewed policy rejection fixture independently of quote data
    let policy = if candidate_state == "policy-rejected" {
        FareQuotePolicyDecision::Rejected
    } else {
        FareQuotePolicyDecision::Eligible {
            fare_collected: true,
            policy_version: "test-v1".into(),
            round_trip: true,
        }
    };
    FareQuoteCandidate {
        policy,
        quote: Box::new(fare_quote_fixture(request, fetched_at, candidate_state)),
    }
}

// reduce one fixture body token through the typed controller boundary
fn fare_quote_request_from_fixture(body: &str) -> Option<FareQuoteRequest> {
    let trip_date = match body {
        "invalid-date" => "invalid",
        "feb30" => "2026-02-30",
        _ => "2026-07-20",
    };
    let line_items = match body {
        "missing" | "wrong-item" => None,
        "duplicate" => Some(vec![
            FareLineItemSelection {
                fare_line_item_id: 101.0,
                quantity: 1.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 101.0,
                quantity: 1.0,
            },
        ]),
        "empty" | "invalid-date" => Some(Vec::new()),
        "invalid-id" => Some(vec![FareLineItemSelection {
            fare_line_item_id: -1.0,
            quantity: 2.0,
        }]),
        "feb30" | "valid" => Some(fare_line_items_fixture(2.0)),
        _ => panic!("unknown quote body fixture"),
    };
    parse_fare_quote_request(
        (body != "missing").then_some("16"),
        (body != "missing").then_some("21"),
        Some(trip_date),
        line_items.as_deref(),
    )
}

// build fixed one-way no-fare comparisons for both public categories
fn no_fare_default_rates(freshness: FareFreshness) -> FareDefaultRates {
    let rate = FareDefaultRate {
        amount: 0.0,
        freshness,
        state: FareDefaultRateState::NoFare,
    };
    let comparison = FareDefaultRateComparison {
        one_way: Some(rate),
        round_trip: None,
    };
    FareDefaultRates {
        passenger: comparison.clone(),
        standard_vehicle: comparison,
    }
}

// read one unescaped scalar from the reviewed fare fixture query
fn fare_query_value<'a>(target: &'a str, key: &str) -> Option<&'a str> {
    let query = target.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (candidate, value) = pair.split_once('=')?;
        (candidate == key).then_some(value)
    })
}

// decode the two reviewed query escapes while preserving express array-query rejection
fn camera_frame_query_value(target: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    let values = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter_map(|(key, value)| (key == "ids").then_some(value))
        .collect::<Vec<_>>();
    // repeated query parameters reach the controller as a non-string array
    if values.len() != 1 {
        return None;
    }
    Some(values[0].replace("%20", " ").replace("%2C", ","))
}

// build one canonical generated frame status
fn camera_frame_status(camera_id: &str, frame_updated_at: Option<f64>) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: camera_id.into(),
        checked_at: 110.0,
        error: None,
        frame_token: Some(format!("token-{camera_id}")),
        frame_updated_at,
        image_url: format!("https://example.invalid/{camera_id}.jpg"),
        is_stale: false,
    }
}

// build the configured line-detection id order used by the node oracle
fn configured_line_detection_ids() -> Vec<String> {
    let mut ids = vec!["9164".into(), "9166".into()];
    // append the reviewed cap fixtures in stable numeric order
    for index in 1..=30 {
        ids.push(format!("C{index:02}"));
    }
    ids
}

// build one canonical cached-only public line-detection status
fn camera_line_detection_status(camera_id: &str, no_cache: bool) -> CameraLineDetectionStatus {
    CameraLineDetectionStatus {
        area_states: vec![CameraAreaOccupancy {
            area_id: format!("{camera_id}-queue"),
            label: "Holding lane".into(),
            // cached-only misses retain configured areas in the empty state
            state: if no_cache {
                CameraAreaOccupancyState::Empty
            } else {
                CameraAreaOccupancyState::Full
            },
            r#type: CameraAreaOccupancyType::QueueLane,
        }],
        camera_id: camera_id.into(),
        detections: None,
        image_url: format!("https://example.invalid/{camera_id}.jpg"),
        reviewed: true,
        checked_at: 120.0,
        error: no_cache.then(|| "No cached line detection status".into()),
    }
}

// expand one compact selected-id fixture token
fn expected_line_detection_ids(token: &str, configured: &[String]) -> Vec<String> {
    match token {
        "-" => Vec::new(),
        "default25" => configured[..25].to_vec(),
        "capped25" => (1..=25).map(|index| format!("C{index:02}")).collect(),
        value => value.split(',').map(String::from).collect(),
    }
}

// preserve missing, scalar, and repeated express query shapes
fn leaderboard_period_query(target: &str) -> PublicLeaderboardPeriodQuery<'_> {
    let Some(query) = target.split_once('?').map(|(_path, query)| query) else {
        return PublicLeaderboardPeriodQuery::Missing;
    };
    let values = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter_map(|(key, value)| (key == "period").then_some(value))
        .collect::<Vec<_>>();
    match values.as_slice() {
        [] => PublicLeaderboardPeriodQuery::Missing,
        [value] => PublicLeaderboardPeriodQuery::Scalar(value),
        _ => PublicLeaderboardPeriodQuery::NonScalar,
    }
}

// build ordered aggregate rows shared with the node oracle fixture
fn leaderboard_rows(state: &str) -> Vec<PublicLeaderboardRow> {
    match state {
        "empty" => Vec::new(),
        "mixed" => (0..12)
            .map(|index| PublicLeaderboardRow {
                score: f64::from(20 - index),
                subject: format!("subject-{index}"),
            })
            .collect(),
        "simple" => vec![PublicLeaderboardRow {
            score: 3.0,
            subject: "subject-vessel".into(),
        }],
        _ => panic!("unused leaderboard row state reached"),
    }
}

// build public profile projections shared with the node oracle fixture
fn leaderboard_profiles(state: &str) -> Vec<PublicLeaderboardProfile> {
    match state {
        "mixed" => vec![
            PublicLeaderboardProfile {
                display_name: "Ada Lovelace".into(),
                opted_out: false,
                subject: "subject-0".into(),
                supporter_badge_preference_set: false,
                supporter_badge_visible: false,
            },
            PublicLeaderboardProfile {
                display_name: "Hidden Person".into(),
                opted_out: true,
                subject: "subject-1".into(),
                supporter_badge_preference_set: false,
                supporter_badge_visible: true,
            },
            PublicLeaderboardProfile {
                display_name: "   ".into(),
                opted_out: false,
                subject: "subject-2".into(),
                supporter_badge_preference_set: true,
                supporter_badge_visible: false,
            },
        ],
        "none" => Vec::new(),
        "simple" => vec![PublicLeaderboardProfile {
            display_name: "  Grace   Hopper ".into(),
            opted_out: false,
            subject: "subject-vessel".into(),
            supporter_badge_preference_set: true,
            supporter_badge_visible: true,
        }],
        _ => panic!("unused leaderboard profile state reached"),
    }
}

// compare one rust schedule route with fixtures run through current node modules
fn assert_schedule_wire_decisions(fixture: &str, dated: bool) {
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 10);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let outcome = match fields[5] {
            "available" => ScheduleReadOutcome::Completed(PublicScheduleResult::Available {
                schedule: schedule_fixture(),
                timestamp: 42.0,
            }),
            "refreshing" => ScheduleReadOutcome::Completed(PublicScheduleResult::Refreshing),
            "warming" => ScheduleReadOutcome::Completed(PublicScheduleResult::Warming),
            "not-found" => ScheduleReadOutcome::Completed(PublicScheduleResult::NotFound),
            "error" => ScheduleReadOutcome::Failed,
            _ => panic!("unknown schedule fixture result"),
        };
        // select only the route-specific entry point
        let response = if dated {
            handle_dated_schedule(outcome)
        } else {
            handle_current_schedule(outcome)
        };
        assert_eq!(
            response.metadata().status.to_string(),
            fields[6],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata().cache_control, "no-store");
        assert_eq!(response.metadata().cdn_cache_control, "no-store");
        assert_eq!(response.metadata().surrogate_control, "no-store");
        assert_eq!(
            response.metadata().content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata().x_robots_tag.unwrap_or("-"),
            fields[8],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), fields[9] != "@empty");
        match (fields[5], response) {
            (
                "available",
                ScheduleResponse::Available {
                    schedule,
                    timestamp,
                    ..
                },
            ) => {
                assert_eq!(schedule.key, "7-8");
                assert_eq!(schedule.date, "2026-07-15");
                assert_eq!(timestamp, 42.0);
            }
            ("refreshing", ScheduleResponse::Error { body, .. }) => {
                assert_eq!(body, ScheduleErrorBody::Refreshing);
            }
            ("warming", ScheduleResponse::Error { body, .. }) => {
                assert_eq!(body, ScheduleErrorBody::Warming);
            }
            ("not-found", ScheduleResponse::Error { body, .. }) => {
                assert_eq!(body, ScheduleErrorBody::ResourceNotFound);
            }
            ("error", ScheduleResponse::Error { body, .. }) => {
                assert_eq!(body, ScheduleErrorBody::InternalError);
            }
            _ => panic!("schedule fixture did not match rust response"),
        }
    }
}

// compare the default-date route decisions
#[test]
fn matches_current_schedule_wire_decisions() {
    assert_schedule_wire_decisions(include_str!("current_schedule_cases.tsv"), false);
}

// compare the explicit-date route decisions
#[test]
fn matches_dated_schedule_wire_decisions() {
    assert_schedule_wire_decisions(include_str!("dated_schedule_cases.tsv"), true);
}

// compare privacy filtering, effect ordering, and route decisions with node closures
#[test]
fn matches_public_leaderboard_wire_decisions() {
    let fixture = include_str!("leaderboards_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 16);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let kind = match fields[3] {
            "terminal" => PublicLeaderboardKind::Terminal,
            "vessel" => PublicLeaderboardKind::Vessel,
            _ => panic!("unknown leaderboard kind"),
        };
        assert_eq!(kind.as_str(), fields[3]);
        let feature = match fields[4] {
            "disabled" => PublicLeaderboardFeatureOutcome::Disabled,
            "enabled" => PublicLeaderboardFeatureOutcome::Enabled,
            "error" => PublicLeaderboardFeatureOutcome::Failed,
            _ => panic!("unknown leaderboard feature state"),
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let entity_id = fields[2]
            .split('?')
            .next()
            .expect("fixture path should exist")
            .rsplit('/')
            .next()
            .expect("fixture entity should exist");
        let decision = begin_get_public_leaderboard(
            entity_id,
            kind,
            leaderboard_period_query(fields[2]),
            feature,
            wsf_status,
        );
        let mut ranking_reads = 0;
        let mut profile_reads = 0;
        let mut supporter_reads = 0;
        let response = match decision {
            PublicLeaderboardRequestDecision::Respond(response) => response,
            PublicLeaderboardRequestDecision::Read(read_request) => {
                ranking_reads += 1;
                // stop after a rejected aggregate read
                if fields[5] == "error" {
                    complete_get_public_leaderboard(
                        PublicLeaderboardReadOutcome::Failed,
                        wsf_status,
                    )
                } else {
                    let rows = leaderboard_rows(fields[5]);
                    let profiles = if rows.is_empty() {
                        Some(Vec::new())
                    } else {
                        profile_reads += 1;
                        if fields[6] == "error" {
                            None
                        } else {
                            Some(leaderboard_profiles(fields[6]))
                        }
                    };
                    // stop after a rejected profile projection
                    if let Some(profiles) = profiles {
                        supporter_reads += 1;
                        let eligible = eligible_supporter_subjects(&profiles);
                        // bind default-on, explicit-off, and opted-out badge filtering
                        if fields[6] == "mixed" {
                            assert_eq!(eligible, vec![String::from("subject-0")]);
                        }
                        // stop after a rejected supporter membership read
                        if fields[7] == "error" {
                            complete_get_public_leaderboard(
                                PublicLeaderboardReadOutcome::Failed,
                                wsf_status,
                            )
                        } else {
                            let supporters = if fields[7] == "active" {
                                BTreeSet::from([
                                    String::from("subject-0"),
                                    String::from("subject-vessel"),
                                ])
                            } else {
                                BTreeSet::new()
                            };
                            let leaderboard = assemble_public_leaderboard(
                                read_request,
                                rows,
                                profiles,
                                &supporters,
                            );
                            complete_get_public_leaderboard(
                                PublicLeaderboardReadOutcome::Completed(leaderboard),
                                wsf_status,
                            )
                        }
                    } else {
                        complete_get_public_leaderboard(
                            PublicLeaderboardReadOutcome::Failed,
                            wsf_status,
                        )
                    }
                }
            }
        };
        assert_eq!(fields[12], "1", "the global feature effect always runs");
        assert_eq!(ranking_reads.to_string(), fields[13], "{}", fields[0]);
        assert_eq!(profile_reads.to_string(), fields[14], "{}", fields[0]);
        assert_eq!(supporter_reads.to_string(), fields[15], "{}", fields[0]);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[8],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[9],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[11], response.envelope) {
            (
                "route",
                PublicLeaderboardApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                PublicLeaderboardApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("leaderboard fixture envelope did not match rust response"),
        };
        match (fields[10], body) {
            ("internal-error", PublicLeaderboardResponseBody::Error(error)) => {
                assert_eq!(error, PublicLeaderboardErrorBody::InternalError);
            }
            ("invalid-period", PublicLeaderboardResponseBody::Error(error)) => {
                assert_eq!(error.value(), "Invalid leaderboard period");
            }
            ("resource-not-found", PublicLeaderboardResponseBody::Error(error)) => {
                assert_eq!(error, PublicLeaderboardErrorBody::ResourceNotFound);
            }
            ("leaderboard", PublicLeaderboardResponseBody::Leaderboard(leaderboard)) => {
                assert_eq!(leaderboard.entity_id, entity_id);
                let expected_period = if fields[2].contains("period=month") {
                    LeaderboardPeriod::Month
                } else if fields[2].contains("period=week") {
                    LeaderboardPeriod::Week
                } else {
                    LeaderboardPeriod::All
                };
                assert_eq!(leaderboard.period, expected_period);
                assert_eq!(leaderboard.period.as_str(), expected_period.as_str());
                // unknown entities remain valid empty boards without invented checks
                if fields[5] == "empty" {
                    assert!(leaderboard.ranks.is_empty());
                } else if fields[5] == "mixed" {
                    assert_eq!(leaderboard.ranks.len(), 10);
                    assert_eq!(leaderboard.ranks[0].label, "Ada Lovelace");
                    assert_eq!(leaderboard.ranks[0].rank, 1.0);
                    assert_eq!(leaderboard.ranks[0].score, 20.0);
                    assert!(leaderboard.ranks[0].supporter_badge);
                    assert_eq!(leaderboard.ranks[1].label, "Anonymous");
                    assert_eq!(leaderboard.ranks[1].score, 18.0);
                    assert_eq!(leaderboard.ranks[9].rank, 10.0);
                } else {
                    assert_eq!(leaderboard.ranks.len(), 1);
                    assert_eq!(leaderboard.ranks[0].label, "Grace Hopper");
                    assert!(leaderboard.ranks[0].supporter_badge);
                }
            }
            _ => panic!("leaderboard fixture body did not match rust response"),
        }
    }
}

// keep the explicit refresh rejection on the ordinary route envelope
#[test]
fn vessel_refresh_uses_route_envelope_for_handled_errors() {
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: None,
    };
    let response = vessel_refresh_failure_response(wsf_status);
    assert_eq!(response.metadata.status, 502);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(
        response.envelope,
        VesselApiEnvelope::Route {
            wsf_status,
            body: VesselResponseBody::Error(VesselErrorBody::RefreshUnavailable),
        }
    );
}

// compare vessel service and route decisions with the actual node closures
#[test]
fn matches_public_vessel_wire_decisions() {
    let fixture = include_str!("vessels_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 12);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let wsf_status = WsfStatus {
            core_ready: Some(fields[4] == "1"),
            offline: false,
            warming: Some(false),
        };
        let response = match fields[3] {
            "list" => {
                // hide rejected directory effects behind the shared boundary
                let outcome = if fields[5] == "error" {
                    VesselDirectoryReadOutcome::Failed
                } else {
                    VesselDirectoryReadOutcome::Completed(snapshot_fixture(fields[6]).vessels)
                };
                handle_list_vessels(outcome, wsf_status)
            }
            "snapshot" => {
                // hide rejected snapshot effects behind the shared boundary
                let outcome = if fields[5] == "error" {
                    VesselSnapshotReadOutcome::Failed
                } else {
                    VesselSnapshotReadOutcome::Completed(snapshot_fixture(fields[6]))
                };
                handle_get_vessel_snapshot(outcome, wsf_status)
            }
            "detail" => {
                // preserve the service lookup result before route mapping
                let outcome = if fields[5] == "error" {
                    VesselDetailReadOutcome::Failed
                } else {
                    let vessel_id = fields[2]
                        .rsplit('/')
                        .next()
                        .expect("fixture path should contain a vessel id");
                    let vessel = (fields[5] == "available").then(|| vessel_fixture(vessel_id));
                    VesselDetailReadOutcome::Completed(classify_public_vessel(vessel, wsf_status))
                };
                handle_get_vessel(outcome, wsf_status)
            }
            _ => panic!("unknown vessel fixture operation"),
        };
        assert_eq!(
            response.metadata.status.to_string(),
            fields[8],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[9],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[11], response.envelope) {
            (
                "route",
                VesselApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                VesselApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("vessel fixture envelope did not match rust response"),
        };
        match (fields[10], body) {
            ("directory", VesselResponseBody::Directory(vessels)) => {
                assert_eq!(vessels.len(), fields[6].split(',').count());
            }
            ("snapshot", VesselResponseBody::Snapshot(snapshot)) => {
                let expected_source = match fields[7] {
                    "null" => None,
                    value => Some(value.parse().expect("fixture source should be numeric")),
                };
                assert_eq!(snapshot.source_updated_at, expected_source);
                assert_eq!(snapshot.vessels.len(), fields[6].split(',').count());
            }
            ("vessel", VesselResponseBody::Vessel(vessel)) => {
                assert_eq!(vessel.id, "8");
            }
            ("warming", VesselResponseBody::Status(status)) => {
                assert_eq!(status, VesselStatusBody::Warming);
                assert_eq!(status.value(), "warming");
            }
            ("not-found", VesselResponseBody::Error(error)) => {
                assert_eq!(error, VesselErrorBody::ResourceNotFound);
                assert_eq!(error.value(), "resource_not_found");
            }
            ("internal-error", VesselResponseBody::Error(error)) => {
                assert_eq!(error, VesselErrorBody::InternalError);
                assert_eq!(error.value(), "internal_error");
            }
            _ => panic!("vessel fixture body did not match rust response"),
        }
    }
    assert_eq!(
        classify_public_vessel(
            None,
            WsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            }
        ),
        PublicVesselResult::Warming
    );
}

// assert one projected terminal retains its recursive canonical shape
fn assert_terminal_projection(terminal: &Terminal, overlaid: bool) {
    // select only the two coordinate pairs controlled by dock fallback
    let expected_root_latitude = if overlaid { 47.62 } else { 47.6 };
    let expected_mate_latitude = if overlaid { 47.63 } else { 47.61 };
    assert_eq!(terminal.location.latitude, expected_root_latitude);
    let mates = terminal
        .mates
        .as_ref()
        .expect("fixture should preserve present mates");
    assert_eq!(mates[0].location.latitude, expected_mate_latitude);
    assert!(
        terminal
            .routes
            .as_ref()
            .is_some_and(|routes| routes.contains_key("1"))
    );
    assert!(terminal.vessel_watch_url.is_none());
    assert!(terminal.terminal_url.is_none());
}

// compare terminal projection and route decisions with actual node closures
#[test]
fn matches_public_terminal_wire_decisions() {
    let fixture = include_str!("terminals_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let wsf_status = WsfStatus {
            core_ready: Some(fields[4] == "1"),
            offline: false,
            warming: Some(false),
        };
        let response = match fields[3] {
            "list" => {
                // hide rejected directory effects behind the shared boundary
                let outcome = if fields[5] == "error" {
                    TerminalDirectoryReadOutcome::Failed
                } else {
                    TerminalDirectoryReadOutcome::Completed(assemble_public_terminals(
                        BTreeMap::from([("7".into(), terminal_fixture())]),
                        terminal_dock_outcome(fields[6]),
                    ))
                };
                handle_list_terminals(outcome, wsf_status)
            }
            "detail" => {
                // preserve lookup, dock fallback, and readiness before route mapping
                let outcome = if fields[5] == "error" {
                    TerminalDetailReadOutcome::Failed
                } else {
                    let terminal = (fields[5] == "available").then(terminal_fixture);
                    TerminalDetailReadOutcome::Completed(classify_public_terminal(
                        terminal,
                        terminal_dock_outcome(fields[6]),
                        wsf_status,
                    ))
                };
                handle_get_terminal(outcome, wsf_status)
            }
            _ => panic!("unknown terminal fixture operation"),
        };
        assert_eq!(
            response.metadata.status.to_string(),
            fields[7],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[8],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[10], response.envelope) {
            (
                "route",
                TerminalApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                TerminalApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("terminal fixture envelope did not match rust response"),
        };
        match (fields[9], body) {
            ("directory-overlaid", TerminalResponseBody::Directory(terminals)) => {
                assert_terminal_projection(
                    terminals
                        .get("7")
                        .expect("fixture terminal should be present"),
                    true,
                );
            }
            ("directory-original", TerminalResponseBody::Directory(terminals)) => {
                assert_terminal_projection(
                    terminals
                        .get("7")
                        .expect("fixture terminal should be present"),
                    false,
                );
            }
            ("terminal-overlaid", TerminalResponseBody::Terminal(terminal)) => {
                assert_terminal_projection(&terminal, true);
            }
            ("terminal-original", TerminalResponseBody::Terminal(terminal)) => {
                assert_terminal_projection(&terminal, false);
            }
            ("warming", TerminalResponseBody::Status(status)) => {
                assert_eq!(status, TerminalStatusBody::Warming);
                assert_eq!(status.value(), "warming");
            }
            ("not-found", TerminalResponseBody::Error(error)) => {
                assert_eq!(error, TerminalErrorBody::ResourceNotFound);
                assert_eq!(error.value(), "resource_not_found");
            }
            ("internal-error", TerminalResponseBody::Error(error)) => {
                assert_eq!(error, TerminalErrorBody::InternalError);
                assert_eq!(error.value(), "internal_error");
            }
            _ => panic!("terminal fixture body did not match rust response"),
        }
    }
    let source = terminal_fixture();
    let TerminalDockReadOutcome::Completed(docks) = terminal_dock_outcome("available") else {
        panic!("available dock fixture should complete");
    };
    let projected = apply_terminal_docks(&source, &docks);
    assert_eq!(source.location.latitude, 47.6);
    assert_eq!(projected.location.latitude, 47.62);
    assert_eq!(
        classify_public_terminal(
            None,
            TerminalDockReadOutcome::Failed,
            WsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            }
        ),
        PublicTerminalResult::Warming
    );
}

// compare camera id parsing, model selection, freshness, and route decisions with node closures
#[test]
fn matches_public_camera_frame_wire_decisions() {
    let fixture = include_str!("camera_frame_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let query_value = camera_frame_query_value(fields[2]);
        let requested = parse_camera_ids(query_value.as_deref());
        let selected = select_known_camera_ids(&requested, &["9172", "9173"]);
        assert_eq!(
            selected.join(","),
            if fields[5] == "-" { "" } else { fields[5] },
            "{}",
            fields[0]
        );
        let outcome = if fields[3] == "error" {
            CameraFrameReadOutcome::Failed
        } else {
            let mut frames = BTreeMap::new();
            // tracker records overwrite duplicate camera ids while retaining selected effects
            for camera_id in &selected {
                let frame_updated_at = match fields[4] {
                    "null" => None,
                    "mixed" if camera_id == "9173" => Some(80.0),
                    "mixed" | "one" => Some(100.0),
                    "empty" => None,
                    _ => panic!("unknown camera frame fixture state"),
                };
                frames.insert(
                    camera_id.clone(),
                    camera_frame_status(camera_id, frame_updated_at),
                );
            }
            CameraFrameReadOutcome::Completed(frames)
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let response = handle_get_camera_frames(outcome, wsf_status);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[6],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[7],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[9], response.envelope) {
            (
                "route",
                CameraFrameApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                CameraFrameApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("camera frame fixture envelope did not match rust response"),
        };
        match (fields[8], body) {
            ("frames", CameraFrameResponseBody::Frames(frames)) => {
                let expected = match fields[10] {
                    "null" => None,
                    value => Some(value.parse().expect("source time should be numeric")),
                };
                assert_eq!(frames.source_updated_at, expected, "{}", fields[0]);
            }
            ("internal-error", CameraFrameResponseBody::InternalError) => {}
            _ => panic!("camera frame fixture body did not match rust response"),
        }
    }
}

// compare line-detection selection, cached-only effects, and route decisions with node closures
#[test]
fn matches_public_camera_line_detection_wire_decisions() {
    let configured = configured_line_detection_ids();
    let fixture = include_str!("camera_line_detection_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 10);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let query_value = camera_frame_query_value(fields[2]);
        let requested = parse_camera_ids(query_value.as_deref());
        let selection = select_public_line_detection_camera_ids(&requested, &configured);
        let expected_ids = expected_line_detection_ids(fields[4], &configured);
        let mut read_calls = 0;
        // invalid selections return before the cached-only effect
        let outcome = if !selection.invalid_camera_ids.is_empty() {
            assert!(expected_ids.is_empty());
            CameraLineDetectionReadOutcome::InvalidCameraIds(selection.invalid_camera_ids)
        } else {
            assert_eq!(selection.camera_ids, expected_ids, "{}", fields[0]);
            read_calls += 1;
            if fields[3] == "error" {
                CameraLineDetectionReadOutcome::Failed
            } else {
                let no_cache = fields[3] == "no-cache";
                let detections = selection
                    .camera_ids
                    .into_iter()
                    .map(|camera_id| {
                        (
                            camera_id.clone(),
                            camera_line_detection_status(&camera_id, no_cache),
                        )
                    })
                    .collect();
                CameraLineDetectionReadOutcome::Completed {
                    detections,
                    ordered_camera_ids: expected_ids.clone(),
                    status_wire_orders: expected_ids
                        .iter()
                        .map(|camera_id| {
                            // fixture misses use getEmptyStatus while cached rows are successful
                            let order = if no_cache {
                                CameraLineDetectionStatusWireOrder::EmptyOrFailed
                            } else {
                                CameraLineDetectionStatusWireOrder::CachedSuccess
                            };
                            (camera_id.clone(), order)
                        })
                        .collect(),
                }
            }
        };
        assert_eq!(read_calls.to_string(), fields[5], "{}", fields[0]);
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let response = handle_get_camera_line_detections(outcome, wsf_status);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[6],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[7],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[9], response.envelope) {
            (
                "route",
                CameraLineDetectionApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                CameraLineDetectionApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("line detection fixture envelope did not match rust response"),
        };
        match (fields[8], body) {
            ("detections", CameraLineDetectionResponseBody::Detections(detections)) => {
                assert_eq!(detections.len(), expected_ids.len(), "{}", fields[0]);
                assert!(
                    detections
                        .values()
                        .all(|status| status.detections.is_none())
                );
            }
            ("invalid-ids", CameraLineDetectionResponseBody::InvalidCameraIds(invalid)) => {
                assert_eq!(invalid.error, "Invalid camera ids");
                assert_eq!(invalid.invalid_camera_ids.len(), 1);
            }
            ("internal-error", CameraLineDetectionResponseBody::InternalError) => {}
            _ => panic!("line detection fixture body did not match rust response"),
        }
    }
    assert_eq!(MAX_PUBLIC_LINE_DETECTION_CAMERA_IDS, 25);
}

// compare fare cache, provider, request, and route decisions with actual node closures
#[test]
fn matches_public_fare_catalog_wire_decisions() {
    const NOW_MS: u64 = 1_784_376_000_000;
    const NOW_SECONDS: f64 = NOW_MS as f64 / 1_000.0;
    let fixture = include_str!("fares_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 15);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let request = parse_fare_catalog_request(
            fare_query_value(fields[2], "departingTerminalId"),
            fare_query_value(fields[2], "arrivingTerminalId"),
            fare_query_value(fields[2], "tripDate"),
        );
        let (outcome, default_rates) = if let Some(request) = request {
            assert_eq!(request.departing_terminal_id, "16");
            assert_eq!(request.arriving_terminal_id, "21");
            assert!(!request.round_trip);
            let cache = match fields[3] {
                "error" => FareCatalogCacheReadOutcome::Failed,
                "hit" => {
                    let age: f64 = fields[4].parse().expect("cache age should be numeric");
                    FareCatalogCacheReadOutcome::Hit(FareCatalogResult::Catalog(Box::new(
                        fare_catalog_fixture(request.clone(), NOW_SECONDS - age),
                    )))
                }
                "miss" => FareCatalogCacheReadOutcome::Miss,
                _ => panic!("valid fare fixture requires one cache state"),
            };
            let outcome = match evaluate_fare_catalog_cache(cache, NOW_MS) {
                FareCatalogCacheDecision::Serve {
                    result,
                    should_warm,
                } => {
                    assert_eq!(should_warm, fields[9] == "1", "{}", fields[0]);
                    let public = match result {
                        FareCatalogResult::Catalog(catalog) => {
                            PublicFareCatalogOutcome::Catalog(catalog)
                        }
                        FareCatalogResult::NoFare(no_fare) => {
                            PublicFareCatalogOutcome::NoFare(no_fare)
                        }
                    };
                    FareCatalogReadOutcome::Completed(public)
                }
                FareCatalogCacheDecision::Fetch => {
                    assert_eq!(fields[9], "0", "{}", fields[0]);
                    let provider = match fields[5] {
                        "catalog" => FareCatalogProviderOutcome::Catalog(Box::new(
                            fare_catalog_fixture(request.clone(), NOW_SECONDS),
                        )),
                        "error" => FareCatalogProviderOutcome::Failed,
                        "no-fare" => FareCatalogProviderOutcome::NoFare(Box::new(
                            fare_no_fare_fixture(request.clone(), NOW_SECONDS),
                        )),
                        "policy" => FareCatalogProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::Policy,
                        ),
                        "upstream" => FareCatalogProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::UpstreamUnavailable,
                        ),
                        _ => panic!("cache miss fixture requires one provider state"),
                    };
                    match complete_fare_catalog_fetch(provider) {
                        FareCatalogFetchDecision::Completed {
                            outcome,
                            should_persist,
                        } => {
                            assert_eq!(should_persist, fields[10] == "1", "{}", fields[0]);
                            FareCatalogReadOutcome::Completed(outcome)
                        }
                        FareCatalogFetchDecision::Failed => FareCatalogReadOutcome::Failed,
                    }
                }
            };
            let default_rates = match &outcome {
                FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::NoFare(no_fare)) => {
                    Some(no_fare_default_rates(no_fare.freshness.clone()))
                }
                _ => None,
            };
            (outcome, default_rates)
        } else {
            (
                FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Unavailable(
                    FareProviderUnavailableReason::InvalidRequest,
                )),
                None,
            )
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let response = handle_get_fare_catalog(outcome, default_rates, wsf_status);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[11],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[12],
            "{}",
            fields[0]
        );
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        let body = match (fields[14], response.envelope) {
            (
                "route",
                FareCatalogApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                FareCatalogApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("fare fixture envelope did not match rust response"),
        };
        match (fields[13], body) {
            ("current-cache", FareCatalogResponseBody::Current(current)) => {
                let age: f64 = fields[4].parse().expect("cache age should be numeric");
                assert_eq!(current.catalog.freshness.fetched_at, NOW_SECONDS - age);
                assert_eq!(current.state, FareCurrentCatalogResponseState::Current);
                assert!(current.default_rates.is_none());
            }
            ("current-provider", FareCatalogResponseBody::Current(current)) => {
                assert_eq!(current.catalog.freshness.fetched_at, NOW_SECONDS);
                assert_eq!(current.catalog.request.trip_date, "2026-07-20");
            }
            ("no-fare", FareCatalogResponseBody::NoFare(no_fare)) => {
                assert_eq!(no_fare.state, FareNoFareResponseState::NoFare);
                assert_eq!(no_fare.no_fare.kind, FareNoFareKind::NoFare);
                assert!(no_fare.default_rates.is_some());
            }
            ("invalid-request", FareCatalogResponseBody::Unavailable(unavailable)) => {
                assert_eq!(
                    unavailable.reason,
                    FareUnavailableResponseReason::InvalidRequest
                );
            }
            ("policy", FareCatalogResponseBody::Unavailable(unavailable)) => {
                assert_eq!(unavailable.reason, FareUnavailableResponseReason::Policy);
            }
            ("unavailable", FareCatalogResponseBody::Unavailable(unavailable)) => {
                assert_eq!(
                    unavailable.reason,
                    FareUnavailableResponseReason::Unavailable
                );
            }
            ("internal-error", FareCatalogResponseBody::InternalError) => {}
            _ => panic!("fare fixture body did not match rust response"),
        }
    }
    let cached_no_fare = evaluate_fare_catalog_cache(
        FareCatalogCacheReadOutcome::Hit(FareCatalogResult::NoFare(Box::new(
            fare_no_fare_fixture(fare_request_fixture("2026-07-20"), NOW_SECONDS),
        ))),
        NOW_MS,
    );
    assert!(matches!(
        cached_no_fare,
        FareCatalogCacheDecision::Serve {
            result: FareCatalogResult::NoFare(_),
            should_warm: false,
        }
    ));
    // prove every private provider failure class reduces to its admitted public reason
    for (reason, expected) in [
        (
            FareProviderUnavailableReason::GenerationRace,
            FareUnavailableResponseReason::Unavailable,
        ),
        (
            FareProviderUnavailableReason::InvalidSource,
            FareUnavailableResponseReason::Unavailable,
        ),
    ] {
        let response = handle_get_fare_catalog(
            FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Unavailable(reason)),
            None,
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
        );
        let FareCatalogApiEnvelope::Route {
            body: FareCatalogResponseBody::Unavailable(unavailable),
            ..
        } = response.envelope
        else {
            panic!("private fare reason should map to unavailable route response");
        };
        assert_eq!(unavailable.reason, expected);
    }
    assert_eq!(FARE_CACHE_FRESH_SECONDS, 21_600.0);
    assert_eq!(FARE_CACHE_STALE_SECONDS, 604_800.0);
}

// compare quote validation, cache, fallback, and response decisions with actual node closures
#[test]
fn matches_public_fare_quote_wire_decisions() {
    const NOW_MS: u64 = 1_784_376_000_000;
    const NOW_SECONDS: f64 = NOW_MS as f64 / 1_000.0;
    let fixture = include_str!("fare_quote_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 15);
        let request = fare_quote_request_from_fixture(fields[1]);
        let mut store_calls = 0;
        let mut provider_calls = 0;
        let mut warm_calls = 0;
        let mut save_calls = 0;
        // valid controller input advances into cache and provider decisions
        let outcome = if let Some(request) = request {
            assert_eq!(request.departing_terminal_id, "16");
            assert_eq!(request.arriving_terminal_id, "21");
            assert!(!request.round_trip);
            let lookup_required = fare_quote_cache_lookup_required(&request);
            // invalid canonical selections bypass the initial store read
            let cache_decision = if lookup_required {
                store_calls += 1;
                let read = match fields[2] {
                    "candidates" => {
                        let age: f64 = fields[3].parse().expect("cache age should be numeric");
                        FareQuoteCacheReadOutcome::Candidates(vec![fare_quote_candidate(
                            &request,
                            NOW_SECONDS - age,
                            fields[4],
                        )])
                    }
                    "empty" => FareQuoteCacheReadOutcome::Candidates(Vec::new()),
                    "error" => FareQuoteCacheReadOutcome::Failed,
                    _ => panic!("canonical quote fixture requires a cache state"),
                };
                evaluate_fare_quote_cache(&request, read, NOW_MS)
            } else {
                assert_eq!(fields[2], "unused");
                FareQuoteCacheDecision::Fetch
            };
            match cache_decision {
                FareQuoteCacheDecision::Current(quote) => {
                    FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Current(quote))
                }
                FareQuoteCacheDecision::Stale {
                    quote,
                    should_warm,
                    stale_at,
                } => {
                    assert!(should_warm);
                    warm_calls += 1;
                    FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Stale {
                        quote,
                        stale_at,
                    })
                }
                FareQuoteCacheDecision::Fetch => {
                    provider_calls += 1;
                    let provider = match fields[5] {
                        "quote" => FareQuoteProviderOutcome::Quote(Box::new(fare_quote_fixture(
                            &request,
                            NOW_SECONDS,
                            "exact",
                        ))),
                        "no-fare" => {
                            FareQuoteProviderOutcome::NoFare(Box::new(fare_no_fare_fixture(
                                FareTripRequest {
                                    arriving_terminal_id: request.arriving_terminal_id.clone(),
                                    departing_terminal_id: request.departing_terminal_id.clone(),
                                    round_trip: true,
                                    trip_date: request.trip_date.clone(),
                                },
                                NOW_SECONDS,
                            )))
                        }
                        "generation" => FareQuoteProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::GenerationRace,
                        ),
                        "invalid" => FareQuoteProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::InvalidRequest,
                        ),
                        "policy" => FareQuoteProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::Policy,
                        ),
                        "upstream" => FareQuoteProviderOutcome::Unavailable(
                            FareProviderUnavailableReason::UpstreamUnavailable,
                        ),
                        "error" => FareQuoteProviderOutcome::Failed,
                        _ => panic!("quote cache miss requires a provider state"),
                    };
                    match complete_fare_quote_fetch(provider) {
                        FareQuoteFetchDecision::Completed {
                            outcome,
                            should_persist,
                        } => {
                            save_calls += usize::from(should_persist);
                            FareQuoteReadOutcome::Completed(outcome)
                        }
                        FareQuoteFetchDecision::NeedsStaleFallback => {
                            store_calls += 1;
                            let fallback = match fields[2] {
                                "candidates" => {
                                    let age: f64 =
                                        fields[3].parse().expect("fallback age should be numeric");
                                    FareQuoteCacheReadOutcome::Candidates(vec![
                                        fare_quote_candidate(
                                            &request,
                                            NOW_SECONDS - age,
                                            fields[4],
                                        ),
                                    ])
                                }
                                "error" => FareQuoteCacheReadOutcome::Failed,
                                "empty" => FareQuoteCacheReadOutcome::Candidates(Vec::new()),
                                _ => panic!("upstream fallback requires a cache state"),
                            };
                            FareQuoteReadOutcome::Completed(evaluate_fare_quote_stale_fallback(
                                &request, fallback,
                            ))
                        }
                        FareQuoteFetchDecision::Failed => FareQuoteReadOutcome::Failed,
                    }
                }
            }
        } else {
            FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Unavailable(
                FareProviderUnavailableReason::InvalidRequest,
            ))
        };
        assert_eq!(store_calls.to_string(), fields[7], "{}", fields[0]);
        assert_eq!(provider_calls.to_string(), fields[8], "{}", fields[0]);
        assert_eq!(warm_calls.to_string(), fields[9], "{}", fields[0]);
        assert_eq!(save_calls.to_string(), fields[10], "{}", fields[0]);
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let response = handle_post_fare_quote(outcome, wsf_status);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[11],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[12],
            "{}",
            fields[0]
        );
        let body = match (fields[14], response.envelope) {
            (
                "route",
                FareQuoteApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                FareQuoteApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("quote fixture envelope did not match rust response"),
        };
        match (fields[13], body) {
            ("current-cache", FareQuoteResponseBody::Current(current)) => {
                let age: f64 = fields[3].parse().expect("cache age should be numeric");
                assert_eq!(current.quote.freshness.fetched_at, NOW_SECONDS - age);
                assert_eq!(current.state, FareCurrentQuoteResponseState::Current);
                assert!(current.quote.request.round_trip);
            }
            ("current-provider", FareQuoteResponseBody::Current(current)) => {
                assert_eq!(current.quote.freshness.fetched_at, NOW_SECONDS);
                assert_eq!(current.quote.request.line_items.len(), 1);
            }
            ("stale-cache" | "stale-fallback", FareQuoteResponseBody::Stale(stale)) => {
                let age: f64 = fields[3].parse().expect("stale age should be numeric");
                assert_eq!(stale.stale_at, NOW_SECONDS - age);
                assert_eq!(stale.state, FareStaleQuoteResponseState::Stale);
            }
            ("no-fare", FareQuoteResponseBody::NoFare(no_fare)) => {
                assert_eq!(no_fare.state, FareNoFareResponseState::NoFare);
                assert!(no_fare.default_rates.is_none());
            }
            ("invalid-request", FareQuoteResponseBody::Unavailable(unavailable)) => {
                assert_eq!(
                    unavailable.reason,
                    FareUnavailableResponseReason::InvalidRequest
                );
            }
            ("policy", FareQuoteResponseBody::Unavailable(unavailable)) => {
                assert_eq!(unavailable.reason, FareUnavailableResponseReason::Policy);
            }
            ("unavailable", FareQuoteResponseBody::Unavailable(unavailable)) => {
                assert_eq!(
                    unavailable.reason,
                    FareUnavailableResponseReason::Unavailable
                );
            }
            ("internal-error", FareQuoteResponseBody::InternalError) => {}
            _ => panic!("quote fixture body did not match rust response"),
        }
    }
    let canonical = canonical_fare_selections(&[
        FareLineItemSelection {
            fare_line_item_id: 102.0,
            quantity: 0.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 2.0,
        },
    ])
    .expect("one positive selection should remain");
    assert_eq!(canonical, fare_line_items_fixture(3.0));
    assert!(
        canonical_fare_selections(&[FareLineItemSelection {
            fare_line_item_id: f64::NAN,
            quantity: 1.0,
        }])
        .is_none()
    );
}

use api::{MatchedOperation, match_health_operation, match_operation, match_public_operation};
// map one shared fixture state to its current row result
fn fixture_row(state: &str) -> Option<FeatureFlagRow> {
    match state {
        "on" => Some(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }),
        "off" | "missing" => Some(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }),
        "kill" => Some(FeatureFlagRow {
            enabled: true,
            kill_switch: true,
        }),
        "error" => None,
        _ => panic!("unknown public feature fixture state"),
    }
}

// compare rust output with the same fixtures run through current node modules
#[test]
fn matches_public_feature_wire_cases() {
    let fixture = include_str!("public_features_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 8);
        let method = HttpMethod::parse(fields[1]).expect("fixture method should be canonical");
        let leaderboards = fixture_row(fields[2]);
        let automatic = fixture_row(fields[3]);
        let outcome = match (leaderboards, automatic) {
            (Some(leaderboards), Some(automatic_leaderboard_checkins)) => {
                PublicFeatureReadOutcome::Rows(PublicFeatureFlagRows {
                    automatic_leaderboard_checkins,
                    leaderboards,
                })
            }
            _ => PublicFeatureReadOutcome::Failed,
        };
        let response = handle_get_public_features(
            outcome,
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
        );
        assert!(!response.body.is_empty());
        assert_eq!(response.status.to_string(), fields[4], "{}", fields[0]);
        assert_eq!(
            response.content_length().to_string(),
            fields[5],
            "{}",
            fields[0]
        );
        assert_eq!(
            response.x_robots_tag.unwrap_or("-"),
            fields[6],
            "{}",
            fields[0]
        );
        let expected_body = if fields[7] == "@empty" {
            b"".as_slice()
        } else {
            fields[7].as_bytes()
        };
        assert_eq!(
            response.body_for_method(method),
            expected_body,
            "{}",
            fields[0]
        );
    }
}

// prove the generated public registry is complete for the frozen authority
#[test]
fn exposes_all_canonical_public_operations() {
    assert_eq!(HttpMethod::Get.as_str(), "GET");
    assert_eq!(PUBLIC_API_OPERATIONS.len(), 22);
    let operation = PUBLIC_API_OPERATIONS
        .iter()
        .find(|operation| operation.operation_id == "deleteCurrentUser")
        .expect("deleteCurrentUser should be generated");
    assert_eq!(operation.method, HttpMethod::Delete);
    assert_eq!(operation.auth, AuthClass::Bearer);
    assert_eq!(operation.cache, CacheClass::PrivateNoStore);
    assert!(
        operation
            .effect_ids
            .contains(&"effect.provider.auth0-management-mutation")
    );
}

// prove templates and query strings match canonical public routes
#[test]
fn matches_public_templates_without_widening_methods() {
    let terminal = match_public_operation("GET", "/api/terminals/14?include=bulletins")
        .expect("terminal route should match");
    assert_eq!(terminal.operation_id, "getTerminal");
    let snapshot = match_public_operation("GET", "/api/vessels/snapshot")
        .expect("snapshot route should match before the parameter route");
    assert_eq!(snapshot.operation_id, "getVesselSnapshot");
    let aliased = match_public_operation("GET", "/API/VESSELS/SNAPSHOT/")
        .expect("current routing aliases should match");
    assert_eq!(aliased.operation_id, "getVesselSnapshot");
    assert!(match_public_operation("POST", "/api/terminals/14").is_none());
    let collection = match_public_operation("GET", "/api/terminals/")
        .expect("one optional trailing slash should match the collection");
    assert_eq!(collection.operation_id, "listTerminals");
    let implicit_head = match_public_operation("HEAD", "/api/features")
        .expect("current get routes should admit implicit head");
    assert_eq!(implicit_head.operation_id, "getPublicFeatures");
    let dated_head = match_public_operation("HEAD", "/api/schedule/7/8/not-a-date")
        .expect("explicit schedule dates should retain implicit head");
    assert_eq!(dated_head.operation_id, "getDatedSchedule");
    assert!(match_public_operation("GET", "/api/terminals//").is_none());
}

// prove health methods come from the backend operation inventory
#[test]
fn matches_inventoried_health_methods() {
    let liveness = match_health_operation("HEAD", "/HEALTHZ/")
        .expect("implicit head and routing aliases should be inventoried");
    assert_eq!(liveness.id, "http.health.get.healthz");
    let readiness = match_health_operation("GET", "/readyz?probe=web")
        .expect("readiness should ignore the query string");
    assert_eq!(readiness.id, "http.health.get.readyz");
    assert!(match_health_operation("POST", "/readyz").is_none());
}

// prove the combined lookup preserves boundary identity
#[test]
fn distinguishes_health_and_public_matches() {
    assert!(matches!(
        match_operation("GET", "/healthz"),
        Some(MatchedOperation::Health(_))
    ));
    assert!(matches!(
        match_operation("GET", "/api/features"),
        Some(MatchedOperation::Public(operation))
            if operation.operation_id == "getPublicFeatures"
    ));
}

// prove generated metadata binds the canonical manifest hash
#[test]
fn binds_manifest_and_source_provenance() {
    assert_eq!(
        SOURCE_PROVENANCE.backend_operations_manifest_version,
        format!("p2-{}", SOURCE_PROVENANCE.backend_operations_semantic_hash)
    );
    assert_eq!(SOURCE_PROVENANCE.backend_source_sha256.len(), 64);
    assert_eq!(SOURCE_PROVENANCE.public_source_sha256.len(), 64);
    assert_eq!(SOURCE_PROVENANCE.shared_api_source_sha256.len(), 64);
}

// prove generated schedule literals and source provenance are executable
#[test]
fn binds_schedule_literals_and_source_provenance() {
    assert_eq!(
        CancellationReason::parse("tidal"),
        Some(CancellationReason::Tidal)
    );
    assert_eq!(CancellationReason::Tidal.as_str(), "tidal");
    // bind every public occupancy state to its canonical wire spelling
    for (value, variant) in [
        ("empty", CameraAreaOccupancyState::Empty),
        ("minority_full", CameraAreaOccupancyState::MinorityFull),
        ("majority_full", CameraAreaOccupancyState::MajorityFull),
        ("full", CameraAreaOccupancyState::Full),
    ] {
        assert_eq!(CameraAreaOccupancyState::parse(value), Some(variant));
        assert_eq!(variant.as_str(), value);
    }
    // bind every public area type from both canonical source aliases
    for (value, variant) in [
        ("queue_lane", CameraAreaOccupancyType::QueueLane),
        ("holding_lane", CameraAreaOccupancyType::HoldingLane),
        ("holding_lot", CameraAreaOccupancyType::HoldingLot),
        ("ferry_slip", CameraAreaOccupancyType::FerrySlip),
        (
            "intersection_break",
            CameraAreaOccupancyType::IntersectionBreak,
        ),
        ("driveway_break", CameraAreaOccupancyType::DrivewayBreak),
        ("crosswalk_break", CameraAreaOccupancyType::CrosswalkBreak),
        (
            "parking_exclusion",
            CameraAreaOccupancyType::ParkingExclusion,
        ),
        (
            "opposing_lane_exclusion",
            CameraAreaOccupancyType::OpposingLaneExclusion,
        ),
        ("other_exclusion", CameraAreaOccupancyType::OtherExclusion),
    ] {
        assert_eq!(CameraAreaOccupancyType::parse(value), Some(variant));
        assert_eq!(variant.as_str(), value);
    }
    // bind every optional detector disposition even though public reads strip detail
    for (value, variant) in [
        ("included", CameraLineDetectionDisposition::Included),
        ("excluded", CameraLineDetectionDisposition::Excluded),
        ("outside", CameraLineDetectionDisposition::Outside),
    ] {
        assert_eq!(CameraLineDetectionDisposition::parse(value), Some(variant));
        assert_eq!(variant.as_str(), value);
    }
    assert_eq!(
        FareCatalogKind::parse("catalog"),
        Some(FareCatalogKind::Catalog)
    );
    assert_eq!(FareCatalogKind::Catalog.as_str(), "catalog");
    assert_eq!(
        FareCurrentCatalogResponseState::parse("current"),
        Some(FareCurrentCatalogResponseState::Current)
    );
    assert_eq!(FareCurrentCatalogResponseState::Current.as_str(), "current");
    assert_eq!(
        FareCurrentQuoteResponseState::parse("current"),
        Some(FareCurrentQuoteResponseState::Current)
    );
    assert_eq!(FareCurrentQuoteResponseState::Current.as_str(), "current");
    assert_eq!(
        FareDefaultRateState::parse("current"),
        Some(FareDefaultRateState::Current)
    );
    assert_eq!(FareDefaultRateState::Current.as_str(), "current");
    assert_eq!(
        FareDefaultRateState::parse("stale"),
        Some(FareDefaultRateState::Stale)
    );
    assert_eq!(FareDefaultRateState::Stale.as_str(), "stale");
    assert_eq!(
        FareDefaultRateState::parse("no-fare"),
        Some(FareDefaultRateState::NoFare)
    );
    assert_eq!(FareDefaultRateState::NoFare.as_str(), "no-fare");
    assert_eq!(
        FareNoFareKind::parse("no-fare"),
        Some(FareNoFareKind::NoFare)
    );
    assert_eq!(FareNoFareKind::NoFare.as_str(), "no-fare");
    assert_eq!(
        FareNoFareResponseState::parse("no-fare"),
        Some(FareNoFareResponseState::NoFare)
    );
    assert_eq!(FareNoFareResponseState::NoFare.as_str(), "no-fare");
    assert_eq!(FareQuoteKind::parse("quote"), Some(FareQuoteKind::Quote));
    assert_eq!(FareQuoteKind::Quote.as_str(), "quote");
    assert_eq!(
        FareStaleQuoteResponseState::parse("stale"),
        Some(FareStaleQuoteResponseState::Stale)
    );
    assert_eq!(FareStaleQuoteResponseState::Stale.as_str(), "stale");
    assert_eq!(FareTotalType::parse("depart"), Some(FareTotalType::Depart));
    assert_eq!(FareTotalType::Depart.as_str(), "depart");
    assert_eq!(FareTotalType::parse("either"), Some(FareTotalType::Either));
    assert_eq!(FareTotalType::Either.as_str(), "either");
    assert_eq!(FareTotalType::parse("return"), Some(FareTotalType::Return));
    assert_eq!(FareTotalType::Return.as_str(), "return");
    assert_eq!(FareTotalType::parse("total"), Some(FareTotalType::Total));
    assert_eq!(FareTotalType::Total.as_str(), "total");
    assert_eq!(
        FareUnavailableResponseReason::parse("invalid-request"),
        Some(FareUnavailableResponseReason::InvalidRequest)
    );
    assert_eq!(
        FareUnavailableResponseReason::InvalidRequest.as_str(),
        "invalid-request"
    );
    assert_eq!(
        FareUnavailableResponseReason::parse("policy"),
        Some(FareUnavailableResponseReason::Policy)
    );
    assert_eq!(FareUnavailableResponseReason::Policy.as_str(), "policy");
    assert_eq!(
        FareUnavailableResponseReason::parse("unavailable"),
        Some(FareUnavailableResponseReason::Unavailable)
    );
    assert_eq!(
        FareUnavailableResponseReason::Unavailable.as_str(),
        "unavailable"
    );
    assert_eq!(
        FareUnavailableResponseState::parse("unavailable"),
        Some(FareUnavailableResponseState::Unavailable)
    );
    assert_eq!(
        FareUnavailableResponseState::Unavailable.as_str(),
        "unavailable"
    );
    assert_eq!(
        ForecastConfidence::parse("low"),
        Some(ForecastConfidence::Low)
    );
    assert_eq!(ForecastConfidence::Low.as_str(), "low");
    assert_eq!(
        ForecastConfidence::parse("medium"),
        Some(ForecastConfidence::Medium)
    );
    assert_eq!(ForecastConfidence::Medium.as_str(), "medium");
    assert_eq!(
        ForecastConfidence::parse("high"),
        Some(ForecastConfidence::High)
    );
    assert_eq!(ForecastConfidence::High.as_str(), "high");
    assert_eq!(
        ForecastFactorImpact::parse("higher"),
        Some(ForecastFactorImpact::Higher)
    );
    assert_eq!(ForecastFactorImpact::Higher.as_str(), "higher");
    assert_eq!(
        ForecastFactorImpact::parse("lower"),
        Some(ForecastFactorImpact::Lower)
    );
    assert_eq!(ForecastFactorImpact::Lower.as_str(), "lower");
    assert_eq!(
        ForecastFactorImpact::parse("neutral"),
        Some(ForecastFactorImpact::Neutral)
    );
    assert_eq!(ForecastFactorImpact::Neutral.as_str(), "neutral");
    assert_eq!(ForecastFullRisk::parse("low"), Some(ForecastFullRisk::Low));
    assert_eq!(ForecastFullRisk::Low.as_str(), "low");
    assert_eq!(
        ForecastFullRisk::parse("unlikely"),
        Some(ForecastFullRisk::Unlikely)
    );
    assert_eq!(ForecastFullRisk::Unlikely.as_str(), "unlikely");
    assert_eq!(
        ForecastFullRisk::parse("likely"),
        Some(ForecastFullRisk::Likely)
    );
    assert_eq!(ForecastFullRisk::Likely.as_str(), "likely");
    assert_eq!(
        ForecastFullRisk::parse("high"),
        Some(ForecastFullRisk::High)
    );
    assert_eq!(ForecastFullRisk::High.as_str(), "high");
    assert_eq!(
        ForecastRouteClass::parse("high-variance"),
        Some(ForecastRouteClass::HighVariance)
    );
    assert_eq!(ForecastRouteClass::HighVariance.as_str(), "high-variance");
    assert_eq!(
        ForecastRouteClass::parse("reservation"),
        Some(ForecastRouteClass::Reservation)
    );
    assert_eq!(ForecastRouteClass::Reservation.as_str(), "reservation");
    assert_eq!(
        ForecastRouteClass::parse("standard"),
        Some(ForecastRouteClass::Standard)
    );
    assert_eq!(ForecastRouteClass::Standard.as_str(), "standard");
    assert_eq!(
        ForecastSource::parse("blended"),
        Some(ForecastSource::Blended)
    );
    assert_eq!(ForecastSource::Blended.as_str(), "blended");
    assert_eq!(
        ForecastSource::parse("disruption"),
        Some(ForecastSource::Disruption)
    );
    assert_eq!(ForecastSource::Disruption.as_str(), "disruption");
    assert_eq!(
        ForecastSource::parse("historical"),
        Some(ForecastSource::Historical)
    );
    assert_eq!(ForecastSource::Historical.as_str(), "historical");
    assert_eq!(ForecastSource::parse("live"), Some(ForecastSource::Live));
    assert_eq!(ForecastSource::Live.as_str(), "live");
    assert_eq!(
        GpsDelayConfidence::parse("low"),
        Some(GpsDelayConfidence::Low)
    );
    assert_eq!(GpsDelayConfidence::Low.as_str(), "low");
    assert_eq!(
        GpsDelayConfidence::parse("medium"),
        Some(GpsDelayConfidence::Medium)
    );
    assert_eq!(GpsDelayConfidence::Medium.as_str(), "medium");
    assert_eq!(
        GpsDelayConfidence::parse("high"),
        Some(GpsDelayConfidence::High)
    );
    assert_eq!(GpsDelayConfidence::High.as_str(), "high");
    assert_eq!(
        GpsDelayDetailsSource::parse("gps"),
        Some(GpsDelayDetailsSource::Gps)
    );
    assert_eq!(GpsDelayDetailsSource::Gps.as_str(), "gps");
    assert_eq!(Level::parse("high"), Some(Level::High));
    assert_eq!(Level::High.as_str(), "high");
    assert_eq!(Level::parse("info"), Some(Level::Info));
    assert_eq!(Level::Info.as_str(), "info");
    assert_eq!(Level::parse("low"), Some(Level::Low));
    assert_eq!(Level::Low.as_str(), "low");
    assert!(ForecastConfidence::parse("unknown").is_none());
    assert_eq!(SCHEDULE_SCHEMA_SHA256.len(), 64);
    assert_eq!(SCHEDULE_SOURCE_SHA256.len(), 64);
    assert_eq!(VESSEL_SOURCE_SHA256.len(), 64);
    assert_eq!(CAMERA_SOURCE_SHA256.len(), 64);
    assert_eq!(CAMERA_FRAME_SOURCE_SHA256.len(), 64);
    assert_eq!(CAMERA_DETECTION_SOURCE_SHA256.len(), 64);
    assert_eq!(TERMINAL_SOURCE_SHA256.len(), 64);
    assert_eq!(TERMINAL_LOCATION_SOURCE_SHA256.len(), 64);
    assert_eq!(ROUTE_SOURCE_SHA256.len(), 64);
    assert_eq!(BULLETIN_SOURCE_SHA256.len(), 64);
    assert_eq!(FARE_SOURCE_SHA256.len(), 64);
    assert_eq!(LEADERBOARD_SOURCE_SHA256.len(), 64);
}

/// Match the JavaScript label whitespace set rather than Rust's broader Unicode set.
#[test]
fn matches_actual_leaderboard_label_whitespace() {
    use std::fmt::Write;
    // preserve every Unicode distinction as UTF-8 bytes in the source comparison protocol
    for (name, value, expected) in [
        ("ascii", "\t  Ada\nLovelace \r", "Ada Lovelace"),
        ("bom", "\u{feff}Ada\u{feff}Lovelace\u{feff}", "Ada Lovelace"),
        (
            "nel",
            "\u{0085}Ada\u{0085}Lovelace\u{0085}",
            "\u{0085}Ada\u{0085}Lovelace\u{0085}",
        ),
        (
            "all-whitespace",
            "\u{0009}\u{000a}\u{000b}\u{000c}\u{000d}\u{0020}\u{00a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}",
            "Anonymous",
        ),
        (
            "zero-width",
            "\u{200b}A\u{200b}B\u{200b}",
            "\u{200b}A\u{200b}B\u{200b}",
        ),
        ("mongolian", "\u{180e}A\u{180e}", "\u{180e}A\u{180e}"),
        (
            "mixed-unicode",
            "\u{3000}東京\u{202f}\u{00a0}🛳\u{2029}Ferry\u{feff}",
            "東京 🛳 Ferry",
        ),
        ("control", "\u{001c}A\u{001c}", "\u{001c}A\u{001c}"),
    ] {
        let label = api::leaderboards::public_leaderboard_label(value);
        assert_eq!(label, expected, "{name}");
        let mut hex = String::with_capacity(label.len() * 2);
        // encode only the actual output bytes; control characters cannot split protocol rows
        for byte in label.as_bytes() {
            write!(&mut hex, "{byte:02x}").expect("write to String");
        }
        println!("LEADERBOARD_LABEL\t{name}\t{hex}");
    }
}
