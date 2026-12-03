//! Compare typed camera route sources with the exact current TypeScript loader branch.

// the standalone oracle mounts complete production admission modules
#![allow(dead_code)]
// snapshot admission owns a private scalar module while source writers use its public sibling
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_admission;
mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route_sources;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_terminal_projection;
mod supervisor;

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use contract::{CameraFrameStatus, CameraFrameStatusEnvelope};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_camera_frames_projection::CameraFramesProjectionInput;
use snapshot_camera_frames_source::{ProjectedCameraFramesSource, project_camera_frames_source};
use snapshot_camera_route_sources::{CameraRouteSourcesInput, project_camera_route_sources};
use snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_projection::{
    ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{self, BufRead},
};

#[cfg(test)]
#[path = "snapshot_camera_route_sources_tests.rs"]
mod tests;

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct one admitted camera plan with its canonical directional binding.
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

/// Construct one accepted camera source from already-held private rows.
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

/// Observe one closed settled-input case through the production builder.
fn observe(name: &str) -> Result<String, &'static str> {
    let mate_route = name == "mate-empty";
    let terminal_identity = if mate_route {
        TerminalIdentity {
            abbreviation: "ANA",
            id: "1",
            name: "Anacortes",
        }
    } else {
        TerminalIdentity {
            abbreviation: "CLI",
            id: "5",
            name: "Clinton",
        }
    };
    let mate_identity = if mate_route {
        TerminalIdentity {
            abbreviation: "LPZ",
            id: "13",
            name: "Lopez Island",
        }
    } else {
        TerminalIdentity {
            abbreviation: "MUK",
            id: "14",
            name: "Mukilteo",
        }
    };
    let terminal_mates = [mate_identity];
    let mate_mates = [terminal_identity];
    let terminal = projected_terminal(terminal_identity, &terminal_mates);
    let mate = projected_terminal(mate_identity, &mate_mates);
    let path = if mate_route {
        "/anacortes/lopez/cameras"
    } else {
        "/clinton/cameras"
    };
    let plan = plan(path, terminal_identity.id, mate_identity.id);
    let placement_key = plan
        .ad_placement_binding
        .as_ref()
        .expect("ad binding")
        .placement_key
        .as_str();
    let has_creative = matches!(name, "terminal-value" | "non-injected-creative");
    let creative = has_creative.then(|| creative(placement_key));
    let frames = match name {
        "terminal-value" => camera_source(Some("camera-雪"), Some(1_774_999_999.0)),
        "terminal-empty-finite" => camera_source(None, Some(1.2345)),
        _ => camera_source(None, None),
    };
    let announcements = [HomeAnnouncement {
        body: "Service update",
        id: "notice-雪",
        title: "Cameras",
    }];
    let notices = if name == "terminal-value" {
        HomeNotices {
            announcements: &announcements,
            maintenance_enabled: true,
            maintenance_message: "Expected maintenance",
        }
    } else {
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        }
    };
    let selected_key = if name == "wrong-binding" {
        "cameras--14--5"
    } else {
        placement_key
    };
    let result = project_camera_route_sources(CameraRouteSourcesInput {
        ad: HomeSelectedAd {
            creative: creative.as_ref(),
            placement_key: selected_key,
        },
        camera_frames: &frames,
        mate: &mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan: &plan,
        terminal: &terminal,
    });
    // the wrong injected binding is the sole rejected oracle case
    let Ok(sources) = result else {
        return if name == "wrong-binding" {
            Ok("rejected".to_owned())
        } else {
            Err("camera route source rejection")
        };
    };
    Ok(hex(sources.json()))
}

/// Encode exact source-set bytes for line-oriented comparison.
fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    // write every byte without locale or Unicode normalization
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("string write");
    }
    output
}

/// Read closed fixture names and emit actual source-set observations.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // preserve input order for deterministic diff diagnostics
    for line in io::stdin().lock().lines() {
        let name = line?;
        println!("{name}\t{}", observe(&name)?);
    }
    Ok(())
}
