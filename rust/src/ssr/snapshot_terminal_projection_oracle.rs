//! Compare typed terminal projection with the exact current TypeScript closure.

#![allow(dead_code)]
#![forbid(unsafe_code)]

mod snapshot_scalars;
mod snapshot_terminal_projection;

use snapshot_terminal_projection::*;
use std::io::{self, BufRead};

const HTML_CONSTRUCTION: &str =
    "<p>Use the <strong>south lane</strong> &amp; follow signs.</p><p>Expect delays.</p>";
const TEXT_CONSTRUCTION: &str = "Use the south lane & follow signs.\n\nExpect delays.";
const HTML_WAIT: &str =
    "<p>Arrive <strong>early</strong> &amp; check conditions.</p><p>Allow extra time.</p>";
const TEXT_WAIT: &str = "Arrive early & check conditions.\n\nAllow extra time.";
const HTML_SPACED: &str = "  <div> spaced&nbsp;text </div>  ";
const TEXT_SPACED: &str = "spaced\u{00a0}text";
const HTML_BREAK: &str = "<p>line one<br>line two</p>";
const TEXT_BREAK: &str = "line one\nline two";
const HTML_VISIBLE: &str = "<script>private()</script><p>Visible</p>";

static MATES: [TerminalIdentity<'static>; 2] = [
    TerminalIdentity {
        abbreviation: "MUK",
        id: "14",
        name: "Mukilteo",
    },
    TerminalIdentity {
        abbreviation: "COU",
        id: "11",
        name: "Coupeville",
    },
];

static BULLETINS: [TerminalBulletin<'static>; 3] = [
    TerminalBulletin {
        body_html: "<p>Low</p>",
        body_text: "Low",
        date: 1_785_000_000.0,
        level: BulletinLevel::Low,
        route_prefix: "cli-muk",
        terminal_id: "5",
        title: "Low notice",
        url: None,
    },
    TerminalBulletin {
        body_html: "<p>Info</p>",
        body_text: "Info",
        date: 1_785_000_001.0,
        level: BulletinLevel::Info,
        route_prefix: "cli-muk",
        terminal_id: "5",
        title: "Info notice",
        url: Some("https://ferry.fyi/info"),
    },
    TerminalBulletin {
        body_html: "<p>High</p>",
        body_text: "High",
        date: 1_785_000_002.0,
        level: BulletinLevel::High,
        route_prefix: "cli-muk",
        terminal_id: "5",
        title: "High notice",
        url: None,
    },
];

static CAMERAS: [TerminalCamera<'static>; 2] = [
    TerminalCamera {
        car_capacity: NullableNumber::Number(20.0),
        cars_to_boat: NullableNumber::Null,
        id: "camera-1",
        image: TerminalCameraImage {
            height: 720.0,
            url: "https://ferry.fyi/camera-1.jpg",
            width: 1280.0,
        },
        is_active: true,
        location: TerminalCameraPoint {
            latitude: 47.9,
            longitude: -122.3,
        },
        order_from_terminal: 1.0,
        owner: Some(TerminalCameraOwner {
            name: "WSDOT",
            url: "https://wsdot.wa.gov",
        }),
        terminal_id: "5",
        title: "Holding lanes",
    },
    TerminalCamera {
        car_capacity: NullableNumber::Null,
        cars_to_boat: NullableNumber::Number(3.0),
        id: "camera-2",
        image: TerminalCameraImage {
            height: 480.0,
            url: "https://ferry.fyi/camera-2.jpg",
            width: 640.0,
        },
        is_active: false,
        location: TerminalCameraPoint {
            latitude: 48.0,
            longitude: -122.4,
        },
        order_from_terminal: 2.0,
        owner: None,
        terminal_id: "5",
        title: "Approach",
    },
];

static INFO_HTML: [TerminalInfoEntry<'static>; 3] = [
    TerminalInfoEntry {
        key: TerminalInfoKey::Construction,
        value: GuardedString::String(HTML_CONSTRUCTION),
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Food,
        value: GuardedString::NonString,
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Parking,
        value: GuardedString::String(HTML_SPACED),
    },
];

static INFO_MORE: [TerminalInfoEntry<'static>; 4] = [
    TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String(HTML_BREAK),
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Airport,
        value: GuardedString::Missing,
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Bicycle,
        value: GuardedString::Null,
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Security,
        value: GuardedString::String(HTML_VISIBLE),
    },
];

static WAIT_TIMES: [TerminalWaitTimeInput<'static>; 3] = [
    TerminalWaitTimeInput {
        description: GuardedString::String(HTML_WAIT),
        time: 1_688_212_800.0,
        title: GuardedString::String("Clinton / Mukilteo"),
    },
    TerminalWaitTimeInput {
        description: GuardedString::NonString,
        time: 1_688_212_801.0,
        title: GuardedString::Null,
    },
    TerminalWaitTimeInput {
        description: GuardedString::String(""),
        time: 1_688_212_802.0,
        title: GuardedString::Missing,
    },
];

static GALLEY_DAYS: [f64; 3] = [1.0, 3.0, 5.0];
static GALLEY: [GalleyHoursRule<'static>; 1] = [GalleyHoursRule {
    vessel_position: 1.0,
    days: &GALLEY_DAYS,
    start_time: "06:00",
    end_time: "09:00",
}];
static EMPTY_GALLEY: [GalleyHoursRule<'static>; 0] = [];
static TERMINAL_IDS: [&str; 2] = ["5", "14"];

static ROUTES: [TerminalRouteEntry<'static>; 3] = [
    TerminalRouteEntry {
        key: "valid",
        route: TerminalRouteInput {
            abbreviation: "CLI-MUK",
            average_vehicle_capacity: Some(100.0),
            crossing_time: 20.0,
            date: "2024-02-29",
            description: "Clinton to Mukilteo",
            galley_hours: Some(&GALLEY),
            id: "route-valid",
            normal_vehicle_capacity: Some(120.0),
            normal_vehicle_max_capacity: Some(144.0),
            terminal_ids: &TERMINAL_IDS,
        },
    },
    TerminalRouteEntry {
        key: "invalid-leap",
        route: TerminalRouteInput {
            abbreviation: "CLI-MUK",
            average_vehicle_capacity: Some(f64::INFINITY),
            crossing_time: 21.0,
            date: "2026-02-29",
            description: "Invalid leap date",
            galley_hours: Some(&EMPTY_GALLEY),
            id: "route-invalid",
            normal_vehicle_capacity: Some(f64::NAN),
            normal_vehicle_max_capacity: None,
            terminal_ids: &TERMINAL_IDS,
        },
    },
    TerminalRouteEntry {
        key: "invalid-shape",
        route: TerminalRouteInput {
            abbreviation: "CLI-MUK",
            average_vehicle_capacity: None,
            crossing_time: 22.0,
            date: "2026-7-01",
            description: "Invalid shape",
            galley_hours: None,
            id: "route-shape",
            normal_vehicle_capacity: Some(-0.0),
            normal_vehicle_max_capacity: Some(0.0),
            terminal_ids: &TERMINAL_IDS,
        },
    },
];

static NONFINITE_BULLETINS: [TerminalBulletin<'static>; 1] = [TerminalBulletin {
    body_html: "",
    body_text: "",
    date: f64::NAN,
    level: BulletinLevel::Info,
    route_prefix: "",
    terminal_id: "5",
    title: "Nonfinite",
    url: None,
}];
static NONFINITE_CAMERAS: [TerminalCamera<'static>; 1] = [TerminalCamera {
    car_capacity: NullableNumber::Number(f64::INFINITY),
    cars_to_boat: NullableNumber::Number(f64::NEG_INFINITY),
    id: "camera-nonfinite",
    image: TerminalCameraImage {
        height: f64::NAN,
        url: "",
        width: f64::INFINITY,
    },
    is_active: true,
    location: TerminalCameraPoint {
        latitude: f64::NAN,
        longitude: f64::INFINITY,
    },
    order_from_terminal: f64::NEG_INFINITY,
    owner: None,
    terminal_id: "5",
    title: "Nonfinite",
}];

/// Execute the shared fixture matrix in its declared order.
fn main() {
    // keep every Node-provided case independent and deterministic
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture input");
        println!("{}", observe(&line));
    }
}

/// Project one named fixture and encode converter calls plus JSON bytes.
fn observe(line: &str) -> String {
    let fields: Vec<_> = line.split('\t').collect();
    let [id, mode, route_date] = fields.as_slice() else {
        panic!("bad terminal projection fixture");
    };
    let mut calls = Vec::new();
    let terminal = project_terminal(fixture(mode), route_date, |html, options| {
        assert_eq!(options, TERMINAL_HTML_OPTIONS);
        calls.push(html.to_owned());
        convert_html(html)
    })
    .expect("fixture projection");
    let json = projected_terminal_json(&terminal).expect("fixture json");
    let trace = if calls.is_empty() {
        "-".to_owned()
    } else {
        calls
            .iter()
            .map(|value| hex(value.as_bytes()))
            .collect::<Vec<_>>()
            .join(",")
    };
    format!("{id}\t{trace}\t{}", hex(&json))
}

/// Build one typed terminal fixture without application or provider state.
fn fixture(mode: &str) -> TerminalProjectionInput<'static> {
    let mut terminal = TerminalProjectionInput {
        identity: TerminalIdentity {
            abbreviation: "CLI",
            id: "5",
            name: "Clinton",
        },
        bulletins: &[],
        cameras: &[],
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: &[],
        location: TerminalLocationInput {
            address: None,
            latitude: 47.9,
            link: None,
            longitude: -122.3,
        },
        mates: None,
        popularity: 1.0,
        routes: None,
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: &[],
    };
    // vary only typed fields admitted by the exact terminal projector
    match mode {
        "minimal" => {}
        "html" => {
            terminal.info = &INFO_HTML;
            terminal.wait_times = &WAIT_TIMES;
        }
        "full" => {
            terminal.bulletins = &BULLETINS;
            terminal.cameras = &CAMERAS;
            terminal.has_elevator = true;
            terminal.has_food = true;
            terminal.has_overhead_loading = true;
            terminal.info = &INFO_MORE;
            terminal.location.address = Some(TerminalAddressInput {
                city: Some("Clinton"),
                line1: Some("64 South Ferry Dock Road"),
                line2: None,
                state: Some("WA"),
                zip: Some("98236"),
            });
            terminal.location.link = Some("https://maps.example/clinton");
            terminal.mates = Some(&MATES);
            terminal.popularity = 9.0;
            terminal.routes = Some(&ROUTES);
            terminal.terminal_url = Some("https://ferry.fyi/clinton/terminal");
            terminal.vessel_watch_url = Some("https://ferry.fyi/clinton/vessels");
            terminal.wait_times = &WAIT_TIMES;
        }
        "empty-address" => {
            terminal.location.address = Some(TerminalAddressInput {
                city: None,
                line1: None,
                line2: None,
                state: None,
                zip: None,
            });
            terminal.mates = Some(&[]);
            terminal.routes = Some(&[]);
        }
        "nonfinite" => {
            terminal.bulletins = &NONFINITE_BULLETINS;
            terminal.cameras = &NONFINITE_CAMERAS;
            terminal.location.latitude = f64::NAN;
            terminal.location.longitude = f64::INFINITY;
            terminal.popularity = f64::NEG_INFINITY;
        }
        _ => panic!("bad terminal mode"),
    }
    terminal
}

/// Reproduce actual html-to-text outputs for the closed fixture corpus.
fn convert_html(html: &str) -> Result<String, &'static str> {
    let text = match html {
        HTML_CONSTRUCTION => TEXT_CONSTRUCTION,
        HTML_WAIT => TEXT_WAIT,
        HTML_SPACED => TEXT_SPACED,
        HTML_BREAK => TEXT_BREAK,
        HTML_VISIBLE => "Visible",
        "" => "",
        _ => return Err("unknown fixture html"),
    };
    Ok(text.to_owned())
}

/// Encode exact output bytes without JSON or tab ambiguity.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // append two lowercase hexadecimal digits for every byte
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    output
}

#[cfg(test)]
#[path = "snapshot_terminal_projection_tests.rs"]
mod tests;
