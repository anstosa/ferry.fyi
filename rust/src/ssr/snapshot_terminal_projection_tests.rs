use crate::snapshot_terminal_projection::*;

/// Build one minimal typed terminal around borrowed nested fixtures.
fn terminal<'a>(
    info: &'a [TerminalInfoEntry<'a>],
    routes: Option<&'a [TerminalRouteEntry<'a>]>,
    wait_times: &'a [TerminalWaitTimeInput<'a>],
) -> TerminalProjectionInput<'a> {
    TerminalProjectionInput {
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
        info,
        location: TerminalLocationInput {
            address: None,
            latitude: 47.9,
            link: None,
            longitude: -122.3,
        },
        mates: None,
        popularity: 1.0,
        routes,
        terminal_url: None,
        vessel_watch_url: None,
        wait_times,
    }
}

/// Build one route with optional fields absent.
fn route<'a>(date: &'a str) -> TerminalRouteInput<'a> {
    TerminalRouteInput {
        abbreviation: "CLI-MUK",
        average_vehicle_capacity: None,
        crossing_time: 20.0,
        date,
        description: "Clinton to Mukilteo",
        galley_hours: None,
        id: "route",
        normal_vehicle_capacity: None,
        normal_vehicle_max_capacity: None,
        terminal_ids: &["5", "14"],
    }
}

/// Minimal typed terminals project every required public field without defaults.
#[test]
fn projects_minimal_terminal() {
    let projected = project_terminal(terminal(&[], None, &[]), "2026-07-28", |_, options| {
        assert_eq!(options, TERMINAL_HTML_OPTIONS);
        Ok::<String, &'static str>(String::new())
    })
    .expect("projection");
    assert_eq!(projected.mates, &[]);
    assert_eq!(projected.routes, []);
    assert_eq!(projected.location.address, None);
    let json = String::from_utf8(projected_terminal_json(&projected).expect("json")).expect("utf8");
    assert_eq!(
        json,
        r#"{"abbreviation":"CLI","id":"5","name":"Clinton","bulletins":[],"cameras":[],"hasElevator":false,"hasFood":false,"hasOverheadLoading":false,"hasRestroom":true,"hasWaitingRoom":true,"info":{},"location":{"address":null,"latitude":47.9,"link":null,"longitude":-122.3},"mates":[],"popularity":1,"routes":{},"terminalUrl":null,"vesselWatchUrl":null,"waitTimes":[]}"#
    );
}

/// String information and wait descriptions use the explicit port and ECMAScript trim.
#[test]
fn converts_and_trims_html_in_source_order() {
    let info = [TerminalInfoEntry {
        key: TerminalInfoKey::Construction,
        value: GuardedString::String("info-html"),
    }];
    let waits = [TerminalWaitTimeInput {
        description: GuardedString::String("wait-html"),
        time: 1.0,
        title: GuardedString::String("Arrival"),
    }];
    let mut calls = Vec::new();
    let projected = project_terminal(
        terminal(&info, None, &waits),
        "2026-07-28",
        |html, options| {
            assert_eq!(options, TERMINAL_HTML_OPTIONS);
            calls.push(html.to_owned());
            Ok::<_, &'static str>(format!("\u{feff}\u{00a0}{html}\u{3000}"))
        },
    )
    .expect("projection");
    assert_eq!(calls, ["info-html", "wait-html"]);
    assert_eq!(projected.info[0].value, "info-html");
    assert_eq!(projected.wait_times[0].description, "wait-html");
}

/// Deferred structural integrity still performs exact converter work without output values.
#[test]
fn defers_shape_rejection_after_shared_conversion_work() {
    let info = [TerminalInfoEntry {
        key: TerminalInfoKey::Construction,
        value: GuardedString::String("mate-info"),
    }];
    let waits = [TerminalWaitTimeInput {
        description: GuardedString::String("mate-wait"),
        time: 1.0,
        title: GuardedString::Missing,
    }];
    let complete = terminal(&info, None, &waits);
    let source = TerminalProjectionSource::DeferredIntegrity(DeferredTerminalProjectionInput {
        camera_ids: &[],
        identity: complete.identity,
        info: complete.info,
        mates: complete.mates,
        routes: complete.routes,
        wait_times: complete.wait_times,
    });
    let mut calls = Vec::new();
    let outcome = project_terminal_source(source, "2026-07-28", |html, options| {
        assert_eq!(options, TERMINAL_HTML_OPTIONS);
        calls.push(html.to_owned());
        Ok::<_, &'static str>(html.to_owned())
    })
    .expect("deferred conversion");

    assert_eq!(calls, ["mate-info", "mate-wait"]);
    assert_eq!(outcome, TerminalProjectionOutcome::deferred_integrity());
}

/// Non-string information is filtered and non-string wait descriptions become empty.
#[test]
fn applies_runtime_string_guards_without_conversion() {
    let info = [
        TerminalInfoEntry {
            key: TerminalInfoKey::Food,
            value: GuardedString::Null,
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Parking,
            value: GuardedString::NonString,
        },
    ];
    let waits = [TerminalWaitTimeInput {
        description: GuardedString::NonString,
        time: 1.0,
        title: GuardedString::Null,
    }];
    let projected = project_terminal(terminal(&info, None, &waits), "2026-07-28", |_, _| {
        Err::<String, _>("unexpected conversion")
    })
    .expect("projection");
    assert!(projected.info.is_empty());
    assert_eq!(projected.wait_times[0].description, "");
    assert_eq!(projected.wait_times[0].title, None);
}

/// Conversion failures propagate instead of exposing raw HTML or a substitute.
#[test]
fn propagates_html_conversion_failure() {
    let info = [TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String("<p>private</p>"),
    }];
    let result = project_terminal(terminal(&info, None, &[]), "2026-07-28", |_, _| {
        Err::<String, _>("converter unavailable")
    });
    assert_eq!(
        result,
        Err(TerminalProjectionError::HtmlToPlainText(
            "converter unavailable"
        ))
    );
}

/// Impossible duplicate record properties fail closed.
#[test]
fn rejects_duplicate_info_and_route_keys() {
    let duplicate_info = [
        TerminalInfoEntry {
            key: TerminalInfoKey::Ada,
            value: GuardedString::Missing,
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Ada,
            value: GuardedString::Null,
        },
    ];
    let result = project_terminal(
        terminal(&duplicate_info, None, &[]),
        "2026-07-28",
        |_, _| Ok::<_, &'static str>(String::new()),
    );
    assert_eq!(result, Err(TerminalProjectionError::DuplicateInfoKey));

    let duplicate_routes = [
        TerminalRouteEntry {
            key: "same",
            route: route("2026-07-28"),
        },
        TerminalRouteEntry {
            key: "same",
            route: route("2026-07-29"),
        },
    ];
    let result = project_terminal(
        terminal(&[], Some(&duplicate_routes), &[]),
        "2026-07-28",
        |_, _| Ok::<_, &'static str>(String::new()),
    );
    assert_eq!(result, Err(TerminalProjectionError::DuplicateRouteKey));
}

/// Route dates use exact UTC calendar validity and optional capacities require finiteness.
#[test]
fn projects_route_date_and_capacity_guards() {
    let mut valid = route("2024-02-29");
    valid.average_vehicle_capacity = Some(-0.0);
    let mut invalid = route("2026-02-29");
    invalid.average_vehicle_capacity = Some(f64::INFINITY);
    invalid.normal_vehicle_capacity = Some(f64::NAN);
    let routes = [
        TerminalRouteEntry {
            key: "valid",
            route: valid,
        },
        TerminalRouteEntry {
            key: "invalid",
            route: invalid,
        },
    ];
    let projected = project_terminal(terminal(&[], Some(&routes), &[]), "2026-07-28", |_, _| {
        Ok::<_, &'static str>(String::new())
    })
    .expect("projection");
    assert_eq!(projected.routes[0].route.date, "2024-02-29");
    assert_eq!(projected.routes[1].route.date, "2026-07-28");
    assert_eq!(
        projected.routes[0]
            .route
            .average_vehicle_capacity
            .map(f64::to_bits),
        Some((-0.0_f64).to_bits())
    );
    assert_eq!(projected.routes[1].route.average_vehicle_capacity, None);
    assert_eq!(projected.routes[1].route.normal_vehicle_capacity, None);
}

/// Containing snapshot writers can append terminal bytes without an intermediate buffer.
#[test]
fn appends_projected_terminal_into_parent_writer() {
    let projected = project_terminal(terminal(&[], None, &[]), "2026-07-28", |_, _| {
        Ok::<_, &'static str>(String::new())
    })
    .expect("projection");
    let expected = projected_terminal_json(&projected).expect("json");
    let mut output = br#"{"terminal":"#.to_vec();
    push_projected_terminal(&mut output, &projected).expect("append");
    output.push(b'}');
    let mut wrapped = br#"{"terminal":"#.to_vec();
    wrapped.extend_from_slice(&expected);
    wrapped.push(b'}');
    assert_eq!(output, wrapped);
}
