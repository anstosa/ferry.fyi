use crate::{
    admission::AdmissionError,
    canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
    contract::{CameraFrameStatus, CameraFrameStatusEnvelope},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
    snapshot_camera_frames_projection::CameraFramesProjectionInput,
    snapshot_camera_frames_source::{ProjectedCameraFramesSource, project_camera_frames_source},
    snapshot_camera_route::*,
    snapshot_camera_route_sources::{CameraRouteSourcesError, CameraRouteSourcesInput},
    snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd},
    snapshot_json::{AdCampaignCreative, SnapshotJsonError},
    snapshot_terminal_projection::{
        ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
    },
};
use std::collections::BTreeMap;

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct one admitted camera plan with its canonical directional binding.
fn admitted_plan(path: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("camera route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("cameras--{departure_id}--{arrival_id}"),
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

/// Construct one minimal complete public terminal projection.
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

/// Construct one accepted camera source with an optional public frame.
fn camera_source(
    frame_id: Option<&str>,
    source_updated_at: Option<f64>,
) -> ProjectedCameraFramesSource {
    let mut frames = BTreeMap::new();
    let mut order = Vec::new();
    // retain the fixture's explicit insertion order when one frame is present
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
        OBSERVED_MILLIS,
    )
    .expect("camera source")
}

/// Construct one anonymous public creative.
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

/// Whole terminal-camera output carries exact dynamic SEO and admitted identity.
#[test]
fn produces_complete_terminal_camera_snapshot() {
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
    let plan = admitted_plan("/clinton/cameras", "5", "14");
    let frames = camera_source(Some("camera-雪"), Some(1_774_999_999.0));
    let creative = creative("cameras--5--14");
    let announcements = [HomeAnnouncement {
        body: "Service update",
        id: "notice-雪",
        title: "Cameras",
    }];
    let snapshot = produce_camera_route_snapshot(CameraRouteSourcesInput {
        ad: HomeSelectedAd {
            creative: Some(&creative),
            placement_key: "cameras--5--14",
        },
        camera_frames: &frames,
        mate: &mate,
        notices: HomeNotices {
            announcements: &announcements,
            maintenance_enabled: true,
            maintenance_message: "Expected maintenance",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &plan,
        terminal: &terminal,
    })
    .expect("camera snapshot");
    let json = std::str::from_utf8(snapshot.json()).expect("UTF-8");
    assert!(json.starts_with(r#"{"canonicalHost":"ferry.fyi","canonicalPath":"/clinton/cameras","hostProfile":"ferry.fyi","indexability":"indexable"#));
    assert!(json.contains(r#""description":"View Clinton ferry terminal cameras before trips to Mukilteo. Images may show vehicle lines; check freshness because they do not measure wait times.""#));
    assert!(json.contains(r#""title":"Clinton to Mukilteo Ferry Traffic Cameras - Ferry FYI""#));
    assert!(json.contains(r#""normalizedUrl":{"path":"/clinton/cameras","query":{}}"#));
    assert!(json.contains(r#""renderedAt":"2026-03-31T23:33:20.000Z","routeId":"terminal-cameras","routeParams":{"terminalSlug":"clinton"}"#));
    assert!(json.ends_with(r#"},"version":6}"#));
    let loaded: LoadedPublicSnapshot = snapshot.into_loaded_snapshot();
    drop(loaded);
}

/// Multi-mate camera routes preserve the explicit mate slug in path and params.
#[test]
fn produces_complete_mate_camera_snapshot() {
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
    let other_mate = TerminalIdentity {
        abbreviation: "FRS",
        id: "10",
        name: "Friday Harbor",
    };
    let terminal_mates = [mate_identity, other_mate];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = admitted_plan("/anacortes/lopez/cameras", "1", "13");
    let frames = camera_source(None, None);
    let snapshot = produce_camera_route_snapshot(CameraRouteSourcesInput {
        ad: HomeSelectedAd {
            creative: None,
            placement_key: "cameras--1--13",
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
    })
    .expect("mate snapshot");
    let json = std::str::from_utf8(snapshot.json()).unwrap();
    assert!(json.contains(r#""canonicalPath":"/anacortes/lopez/cameras""#));
    assert!(json.contains(
        r#""routeId":"mate-cameras","routeParams":{"terminalSlug":"anacortes","mateSlug":"lopez"}"#
    ));
    assert!(
        json.contains(r#""title":"Anacortes to Lopez Island Ferry Traffic Cameras - Ferry FYI""#)
    );
}

/// SEO path shape, source identity and status-host policy fail as typed boundaries.
#[test]
fn rejects_noncanonical_path_and_unsupported_host_profile() {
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
    let too_many_mates = [mate_identity, mate_identity];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &too_many_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let plan = admitted_plan("/clinton/cameras", "5", "14");
    let frames = camera_source(None, None);
    let input = CameraRouteSourcesInput {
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
        produce_camera_route_snapshot(input),
        Err(CameraRouteSnapshotError::InvalidIdentity)
    );

    let one_mate = [mate_identity];
    let terminal = projected_terminal(terminal_identity, &one_mate);
    let mut status_plan = admitted_plan("/clinton/cameras", "5", "14");
    status_plan.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        produce_camera_route_snapshot(CameraRouteSourcesInput {
            plan: &status_plan,
            terminal: &terminal,
            ..input
        }),
        Err(CameraRouteSnapshotError::Admission(
            AdmissionError::SnapshotJson(SnapshotJsonError::InvalidRoutePolicy)
        ))
    );
}

/// Source-set errors remain typed instead of accepting prewrapped source bytes.
#[test]
fn preserves_source_builder_rejections() {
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
    let plan = admitted_plan("/clinton/cameras", "5", "14");
    let frames = camera_source(None, None);
    assert_eq!(
        produce_camera_route_snapshot(CameraRouteSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "cameras--14--5",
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
        }),
        Err(CameraRouteSnapshotError::Sources(
            CameraRouteSourcesError::InvalidAdBinding
        ))
    );
}
