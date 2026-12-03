use crate::{
    admission::validate_snapshot_for_match,
    canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
    contract::{CameraFrameStatus, CameraFrameStatusEnvelope},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
    snapshot_camera_frames_projection::CameraFramesProjectionInput,
    snapshot_camera_frames_source::{ProjectedCameraFramesSource, project_camera_frames_source},
    snapshot_camera_route_sources::*,
    snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd},
    snapshot_json::{AdCampaignCreative, validate_render_input_json},
    snapshot_terminal_projection::{
        ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
    },
};
use std::collections::BTreeMap;

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const OBSERVED_ISO: &str = "2026-03-31T23:33:20.000Z";
const CAMERA_RENDER_INPUT: &str = include_str!("camera_frames_snapshot_json_fixture.json");

/// Construct one admitted camera plan with its canonical directional ad binding.
fn plan(path: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("camera route");
    let placement_key = format!("cameras--{departure_id}--{arrival_id}");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key,
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some(arrival_id.to_owned()),
                canonical_path: matched.canonical_path.clone(),
                departure_terminal_id: Some(departure_id.to_owned()),
                route_id: matched.route.id,
            },
        }),
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one minimal complete generated terminal projection.
fn projected_terminal<'a>(
    identity: TerminalIdentity<'a>,
    mates: &'a [TerminalIdentity<'a>],
) -> ProjectedTerminal<'a> {
    ProjectedTerminal {
        identity,
        bulletins: &[],
        cameras: &[],
        has_elevator: true,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: Vec::new(),
        location: ProjectedTerminalLocation {
            address: None,
            latitude: 47.9,
            link: None,
            longitude: -122.3,
        },
        mates,
        popularity: 1.0,
        routes: Vec::new(),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: Vec::new(),
    }
}

/// Construct one accepted camera source with an optional frame.
fn camera_source(
    frame_id: Option<&str>,
    source_updated_at: Option<f64>,
    observed_at_millis: i64,
) -> ProjectedCameraFramesSource {
    let mut frames = BTreeMap::new();
    let mut order = Vec::new();
    // retain the caller's one explicit camera key when present
    if let Some(id) = frame_id {
        frames.insert(
            id.to_owned(),
            CameraFrameStatus {
                camera_id: id.to_owned(),
                checked_at: 1_775_000_000.0,
                error: None,
                frame_token: Some("public-token".to_owned()),
                frame_updated_at: Some(1_774_999_999.0),
                image_url: format!("https://ferry.fyi/{id}.jpg"),
                is_stale: false,
            },
        );
        order.push(id);
    }
    let envelope = CameraFrameStatusEnvelope {
        frames,
        source_updated_at,
    };
    project_camera_frames_source(
        CameraFramesProjectionInput {
            envelope: &envelope,
            ordered_frame_ids: &order,
        },
        observed_at_millis,
    )
    .expect("camera source")
}

/// Construct one public creative bound to the selected placement.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan a trip".to_owned(),
        campaign_id: "fixture".to_owned(),
        headline: "Sail today".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Replace only the complete source set in the existing camera render fixture.
fn admit_sources(
    plan: &PublicDocumentPlan,
    sources: &[u8],
) -> Result<(), crate::admission::AdmissionError> {
    const START: &str = r#""sources":"#;
    let start = CAMERA_RENDER_INPUT.find(START).expect("sources") + START.len();
    let end = CAMERA_RENDER_INPUT
        .rfind(r#","version":"#)
        .expect("snapshot version");
    let mut input = Vec::with_capacity(CAMERA_RENDER_INPUT.len() + sources.len());
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[..start]);
    input.extend_from_slice(sources);
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[end..]);
    let identity = validate_render_input_json("camera-route-sources:fixture", &input)
        .map_err(crate::admission::AdmissionError::SnapshotJson)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &plan.matched, &identity)
}

/// Assemble one source set for the common terminal-camera direction.
fn terminal_case<'a>(
    plan: &'a PublicDocumentPlan,
    terminal: &'a ProjectedTerminal<'a>,
    mate: &'a ProjectedTerminal<'a>,
    frames: &'a ProjectedCameraFramesSource,
    ad: HomeSelectedAd<'a>,
    notices: HomeNotices<'a>,
) -> Result<CameraRouteSources, CameraRouteSourcesError> {
    project_camera_route_sources(CameraRouteSourcesInput {
        ad,
        camera_frames: frames,
        mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan,
        terminal,
    })
}

/// Live insertion order and the actual whole admission accept the source set.
#[test]
fn assembles_terminal_camera_sources_in_live_order() {
    let terminal_identity = TerminalIdentity {
        abbreviation: "CLI",
        id: "5",
        name: "Clinton",
    };
    let mate_identity = TerminalIdentity {
        abbreviation: "MUK",
        id: "14",
        name: "Mukilteo",
    };
    let terminal_mates = [mate_identity];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = plan("/clinton/cameras", "5", "14");
    let frames = camera_source(Some("camera-雪"), Some(1_774_999_999.0), OBSERVED_MILLIS);
    let sources = terminal_case(
        &plan,
        &terminal,
        &mate,
        &frames,
        HomeSelectedAd {
            creative: None,
            placement_key: "cameras--5--14",
        },
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
    )
    .expect("camera route sources");
    let json = std::str::from_utf8(sources.json()).expect("UTF-8");
    let positions = ["route", "ad", "cameraFrames", "notices"]
        .map(|key| json.find(&format!("\"{key}\":")).expect("source key"));
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(json.starts_with(r#"{"route":{"outcome":"value"#));
    assert!(json.contains(r#""route":{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null"#));
    assert!(json.contains(r#""cameraFrames":{"outcome":"value"#));
    assert!(json.ends_with(r#""notices":{"outcome":"empty","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":{"announcements":[],"maintenance":{"enabled":false,"message":""}}}}"#));
    assert_eq!(admit_sources(&plan, sources.json()), Ok(()));
}

/// Explicit mate routes retain their exact canonical path and direction binding.
#[test]
fn accepts_mate_camera_route_identity() {
    let terminal_identity = TerminalIdentity {
        abbreviation: "ANA",
        id: "1",
        name: "Anacortes",
    };
    let mate_identity = TerminalIdentity {
        abbreviation: "LPZ",
        id: "13",
        name: "Lopez Island",
    };
    let terminal_mates = [mate_identity];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = plan("/anacortes/lopez/cameras", "1", "13");
    assert_eq!(plan.matched.route.id, "mate-cameras");
    let frames = camera_source(None, None, OBSERVED_MILLIS);
    let sources = terminal_case(
        &plan,
        &terminal,
        &mate,
        &frames,
        HomeSelectedAd {
            creative: None,
            placement_key: "cameras--1--13",
        },
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
    )
    .expect("mate camera sources");
    assert!(
        std::str::from_utf8(sources.json())
            .unwrap()
            .contains(r#""cameraFrames":{"outcome":"empty"#)
    );
}

/// Creative and nonempty notices retain their public typed shapes only.
#[test]
fn serializes_creative_and_value_notices() {
    let terminal_identity = TerminalIdentity {
        abbreviation: "CLI",
        id: "5",
        name: "Clinton",
    };
    let mate_identity = TerminalIdentity {
        abbreviation: "MUK",
        id: "14",
        name: "Mukilteo",
    };
    let terminal_mates = [mate_identity];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = plan("/clinton/cameras", "5", "14");
    let frames = camera_source(None, Some(1.2345), OBSERVED_MILLIS);
    let creative = creative("cameras--5--14");
    let announcements = [HomeAnnouncement {
        body: "Service update",
        id: "notice-雪",
        title: "Cameras",
    }];
    let sources = terminal_case(
        &plan,
        &terminal,
        &mate,
        &frames,
        HomeSelectedAd {
            creative: Some(&creative),
            placement_key: "cameras--5--14",
        },
        HomeNotices {
            announcements: &announcements,
            maintenance_enabled: true,
            maintenance_message: "Expected maintenance",
        },
    )
    .expect("value sources");
    let json = std::str::from_utf8(sources.json()).unwrap();
    assert!(json.contains(r#""creative":{"advertiserName":"Ferry FYI","body":"Plan a trip","campaignId":"fixture","headline":"Sail today","placementKey":"cameras--5--14","targetUrl":"https://ferry.fyi/about"}"#));
    assert!(json.contains(r#""notices":{"outcome":"value"#));
    assert!(json.contains("notice-雪"));
}

/// Binding, creative, mate and clock mismatches fail before bytes are returned.
#[test]
fn rejects_identity_and_clock_drift() {
    let terminal_identity = TerminalIdentity {
        abbreviation: "CLI",
        id: "5",
        name: "Clinton",
    };
    let mate_identity = TerminalIdentity {
        abbreviation: "MUK",
        id: "14",
        name: "Mukilteo",
    };
    let no_mates = [];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &no_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = plan("/clinton/cameras", "5", "14");
    let frames = camera_source(None, None, OBSERVED_MILLIS);
    let base = CameraRouteSourcesInput {
        ad: HomeSelectedAd {
            creative: None,
            placement_key: "cameras--5--14",
        },
        camera_frames: &frames,
        mate: &mate,
        notices: HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &plan,
        terminal: &terminal,
    };
    assert_eq!(
        project_camera_route_sources(base),
        Err(CameraRouteSourcesError::InvalidIdentity)
    );

    let terminal_mates = [mate_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let stale_frames = camera_source(None, None, OBSERVED_MILLIS + 1);
    assert_eq!(
        project_camera_route_sources(CameraRouteSourcesInput {
            camera_frames: &stale_frames,
            terminal: &terminal,
            ..base
        }),
        Err(CameraRouteSourcesError::InvalidIdentity)
    );
    assert_eq!(
        project_camera_route_sources(CameraRouteSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "cameras--14--5",
            },
            terminal: &terminal,
            ..base
        }),
        Err(CameraRouteSourcesError::InvalidAdBinding)
    );
}
