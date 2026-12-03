#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;

use document_cache::HostProfile;
use route_match::{ROUTES, RouteDefinition};
use snapshot_home::{
    HomeAddress, HomeAnnouncement, HomeNotices, HomeSelectedAd, HomeSnapshot, HomeSnapshotInput,
    HomeTerminalLocation, HomeTerminalSummary, produce_home_snapshot,
};
use snapshot_json::AdCampaignCreative;
use std::io::{self, BufRead, Write};

const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

/// select the generated canonical home route.
fn home_route() -> &'static RouteDefinition {
    ROUTES
        .iter()
        .find(|route| route.id == "home")
        .expect("generated home route")
}

/// construct one selected public creative.
fn creative(
    advertiser_name: &str,
    body: &str,
    campaign_id: &str,
    headline: &str,
    target_url: &str,
) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: advertiser_name.to_owned(),
        body: body.to_owned(),
        campaign_id: campaign_id.to_owned(),
        headline: headline.to_owned(),
        placement_key: "home".to_owned(),
        target_url: target_url.to_owned(),
    }
}

/// construct one sanitized terminal summary.
fn terminal<'a>(
    source_key: &'a str,
    abbreviation: &'a str,
    id: &'a str,
    location: HomeTerminalLocation<'a>,
    name: &'a str,
) -> HomeTerminalSummary<'a> {
    HomeTerminalSummary {
        abbreviation,
        id,
        location,
        name,
        source_key,
    }
}

/// construct one terminal location projection.
const fn location<'a>(
    latitude: f64,
    longitude: f64,
    address: Option<HomeAddress<'a>>,
    link: Option<&'a str>,
) -> HomeTerminalLocation<'a> {
    HomeTerminalLocation {
        address,
        latitude,
        link,
        longitude,
    }
}

/// produce one home snapshot through the public owner-input boundary.
fn produce<'a>(
    clock: i64,
    creative: Option<&'a AdCampaignCreative>,
    terminals: &'a [HomeTerminalSummary<'a>],
    leaderboards_enabled: bool,
    notices: HomeNotices<'a>,
) -> HomeSnapshot {
    produce_home_snapshot(
        home_route(),
        HostProfile::FerryFyi,
        clock,
        HomeSnapshotInput {
            ad: HomeSelectedAd {
                creative,
                placement_key: "home",
            },
            leaderboards_enabled,
            notices,
            terminals,
        },
    )
    .expect("canonical home fixture")
}

/// produce the canonical empty home case.
fn empty() -> HomeSnapshot {
    produce(0, None, &[], false, EMPTY_NOTICES)
}

/// produce populated sources with integer-key enumeration.
fn populated() -> HomeSnapshot {
    let selected = creative(
        "Island Coffee",
        "Fresh coffee",
        "campaign",
        "Sail awake",
        "https://example.com/coffee",
    );
    let address = HomeAddress {
        city: Some("Two City"),
        line1: Some("2 Dock"),
        line2: None,
        state: Some("WA"),
        zip: Some("98002"),
    };
    let terminals = [
        terminal(
            "beta",
            "beta",
            "beta",
            location(47.1, -122.1, None, None),
            "beta",
        ),
        terminal(
            "10",
            "ten",
            "ten",
            location(47.2, -122.2, None, None),
            "ten",
        ),
        terminal(
            "2",
            "TWO",
            "two",
            location(47.3, -122.3, Some(address), Some("https://example.com/two")),
            "Terminal Two",
        ),
        terminal(
            "alpha",
            "alpha",
            "alpha",
            location(47.4, -122.4, None, None),
            "alpha",
        ),
    ];
    let announcements = [HomeAnnouncement {
        body: "Open",
        id: "notice",
        title: "Service update",
    }];
    produce(
        1_775_000_000_000,
        Some(&selected),
        &terminals,
        true,
        HomeNotices {
            announcements: &announcements,
            ..EMPTY_NOTICES
        },
    )
}

/// produce edge property names and finite binary64 values.
fn property_order() -> HomeSnapshot {
    let terminals = [
        terminal(
            "4294967295",
            "max-string",
            "max-string",
            location(1e20, -1e20, None, None),
            "max-string",
        ),
        terminal(
            "01",
            "leading-zero",
            "leading-zero",
            location(0.1, -0.1, None, None),
            "leading-zero",
        ),
        terminal(
            "4294967294",
            "max-index",
            "max-index",
            location(1e21, f64::from_bits(1), None, None),
            "max-index",
        ),
        terminal(
            "0",
            "zero",
            "zero",
            location(-0.0, 1e-7, None, None),
            "zero",
        ),
        terminal(
            "00",
            "double-zero",
            "double-zero",
            location(1e-6, -1e-6, None, None),
            "double-zero",
        ),
    ];
    produce(
        -1,
        None,
        &terminals,
        false,
        HomeNotices {
            maintenance_enabled: true,
            ..EMPTY_NOTICES
        },
    )
}

/// produce escaped unicode owner inputs.
fn unicode() -> HomeSnapshot {
    let selected = creative(
        "Café \"Ferry\"",
        "Line one\n雪",
        "campaign\\unicode",
        "Sail ☕",
        "https://example.com/é?q=雪",
    );
    let address = HomeAddress {
        city: Some("Montréal"),
        line1: Some("1 Dock\nLane"),
        line2: None,
        state: None,
        zip: Some("H0H 0H0"),
    };
    let terminals = [terminal(
        "é",
        "É\\",
        "é\n\"",
        location(2.980_232_238_769_531_2e-8, -5.25e-7, Some(address), None),
        "雪 Ferry",
    )];
    let announcements = [HomeAnnouncement {
        body: "Body\n雪",
        id: "id\\1",
        title: "Title \"one\"",
    }];
    produce(
        -62_167_219_200_000,
        Some(&selected),
        &terminals,
        false,
        HomeNotices {
            announcements: &announcements,
            maintenance_enabled: false,
            maintenance_message: "é",
        },
    )
}

/// produce a nonempty notice solely from its message.
fn notice_message() -> HomeSnapshot {
    produce(
        8_640_000_000_000_000,
        None,
        &[],
        true,
        HomeNotices {
            maintenance_enabled: false,
            maintenance_message: "Planned maintenance",
            ..EMPTY_NOTICES
        },
    )
}

/// dispatch one explicitly reviewed differential case.
fn observe(name: &str) -> HomeSnapshot {
    match name {
        "empty" => empty(),
        "populated" => populated(),
        "property-order" => property_order(),
        "unicode" => unicode(),
        "notice-message" => notice_message(),
        _ => panic!("unsupported scenario: {name}"),
    }
}

/// stream one exact snapshot line per named case.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut output = io::BufWriter::new(io::stdout().lock());
    // retain the caller's named case order
    for line in stdin.lock().lines() {
        let snapshot = observe(&line?);
        output.write_all(snapshot.snapshot_json())?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(())
}
