#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod admission;
mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_identity;
mod snapshot_json;
mod supervisor;

use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use admission::{AdmissionError, IsolatedRenderer, validate_snapshot_for_match};
use protocol::maximum_render_input_bytes;
use route_match::{
    CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, StaticTerminalResolver,
    classify_public_route_pure, get_public_ssr_host_profile,
};
use snapshot_identity::validate_loader_route_identity;
use snapshot_json::{SnapshotJsonError, validate_render_input_json};
use supervisor::{
    EXPECTED_OPERATION_MANIFEST_VERSION, ProvisionalFixtureRendererSupervisor,
    ProvisionalRendererLaunch, RenderReply, SupervisorError,
};

const NODE: &str = "/home/ubuntu/n/bin/node";
const ABOUT_RENDER_INPUT: &[u8] = include_bytes!("about_snapshot_json_fixture.json");
const ALERT_GUIDANCE_RENDER_INPUT: &[u8] =
    include_bytes!("alert_guidance_snapshot_json_fixture.json");
const BULLETINS_RENDER_INPUT: &[u8] = include_bytes!("bulletins_snapshot_json_fixture.json");
const CAMERA_FRAMES_RENDER_INPUT: &[u8] =
    include_bytes!("camera_frames_snapshot_json_fixture.json");
const FARES_RENDER_INPUT: &[u8] = include_bytes!("fares_snapshot_json_fixture.json");
const HOME_RENDER_INPUT: &[u8] = include_bytes!("home_snapshot_json_fixture.json");
const LEADERBOARD_INDEX_RENDER_INPUT: &[u8] =
    include_bytes!("leaderboard_index_snapshot_json_fixture.json");
const LEADERBOARD_INDEX_DISABLED_RENDER_INPUT: &[u8] =
    include_bytes!("leaderboard_index_disabled_snapshot_json_fixture.json");
const LEADERBOARD_RENDER_INPUT: &[u8] = include_bytes!("leaderboard_snapshot_json_fixture.json");
const LEADERBOARD_DISABLED_RENDER_INPUT: &[u8] =
    include_bytes!("leaderboard_disabled_snapshot_json_fixture.json");
const NO_FARE_RENDER_INPUT: &[u8] = include_bytes!("no_fare_snapshot_json_fixture.json");
const NOT_FOUND_RENDER_INPUT: &[u8] = include_bytes!("snapshot_json_fixture.json");
const ROUTE_RENDER_INPUT: &[u8] = include_bytes!("route_snapshot_json_fixture.json");
const SCHEDULE_RENDER_INPUT: &[u8] = include_bytes!("schedule_snapshot_json_fixture.json");
const STATUS_RENDER_INPUT: &[u8] = include_bytes!("status_snapshot_json_fixture.json");
const TICKET_GUIDANCE_RENDER_INPUT: &[u8] =
    include_bytes!("ticket_guidance_snapshot_json_fixture.json");
const VESSELS_RENDER_INPUT: &[u8] = include_bytes!("vessels_snapshot_json_fixture.json");
const VESSEL_LEADERBOARD_RENDER_INPUT: &[u8] =
    include_bytes!("vessel_leaderboard_snapshot_json_fixture.json");

/// Whole-envelope injection belongs only to the legacy standalone test fixture.
struct PreparedRender {
    loaded_match: PublicRouteMatch,
    render_input_json: Vec<u8>,
}

#[derive(Debug, Eq, PartialEq)]
enum AdmissionOutcome {
    UnsupportedHost,
    Unknown,
    Private {
        route_id: String,
    },
    Redirect {
        redirect_to: String,
        route_id: String,
    },
    Rendered {
        canonical_path: String,
        reply: RenderReply,
        route_id: String,
    },
}

/// Exercise original envelope vectors without leaving an alternate application entry.
fn admit_and_render<L, R>(
    input: ParsedPublicUrl<'_>,
    resolver: Option<StaticTerminalResolver>,
    correlation_id: &str,
    load: L,
    renderer: &mut R,
) -> Result<AdmissionOutcome, AdmissionError>
where
    L: FnOnce(&PublicRouteMatch) -> Result<PreparedRender, ()>,
    R: IsolatedRenderer,
{
    let Some(host) = get_public_ssr_host_profile(Some(input.hostname)) else {
        return Ok(AdmissionOutcome::UnsupportedHost);
    };
    let matched = match classify_public_route_pure(input, resolver) {
        CanonicalResolution::Unknown => return Ok(AdmissionOutcome::Unknown),
        CanonicalResolution::Private(matched) => {
            return Ok(AdmissionOutcome::Private {
                route_id: matched.route.id.to_owned(),
            });
        }
        CanonicalResolution::Redirect {
            matched,
            redirect_to,
        } => {
            return Ok(AdmissionOutcome::Redirect {
                redirect_to,
                route_id: matched.route.id.to_owned(),
            });
        }
        CanonicalResolution::Eligible(matched) => matched,
    };
    let prepared = load(&matched).map_err(|()| AdmissionError::Load)?;
    validate_loader_route_identity(&matched.identity(), &prepared.loaded_match.identity())
        .map_err(AdmissionError::Identity)?;
    let identity = validate_render_input_json(correlation_id, &prepared.render_input_json)
        .map_err(AdmissionError::SnapshotJson)?;
    validate_snapshot_for_match(host, &matched, &identity)?;
    let reply = renderer
        .render_isolated(correlation_id, &prepared.render_input_json)
        .map_err(AdmissionError::Renderer)?;
    Ok(AdmissionOutcome::Rendered {
        canonical_path: matched.canonical_path,
        reply,
        route_id: matched.route.id.to_owned(),
    })
}

#[derive(Default)]
struct FakeRenderer {
    calls: usize,
    correlation_id: Option<String>,
    input: Vec<u8>,
}

impl IsolatedRenderer for FakeRenderer {
    /// Records one admitted render without interpreting its bytes.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.calls += 1;
        self.correlation_id = Some(correlation_id.to_owned());
        self.input = render_input_json.to_vec();
        Ok(RenderReply::ResultJson(
            br#"{"html":"<html>fake</html>","mode":"snapshot"}"#.to_vec(),
        ))
    }
}

/// Builds one platform-parsed request projection.
fn url<'a>(hostname: &'a str, pathname: &'a str, raw_search: &'a str) -> ParsedPublicUrl<'a> {
    ParsedPublicUrl {
        hostname,
        pathname,
        raw_search,
    }
}

/// Prepares a normal snapshot identity from the exact admitted route match.
fn normal_prepared(matched: &PublicRouteMatch, input: &[u8]) -> PreparedRender {
    PreparedRender {
        loaded_match: matched.clone(),
        render_input_json: input.to_vec(),
    }
}

/// Prepares the request-neutral Ferry FYI 404 identity and render bytes.
fn not_found_prepared(matched: &PublicRouteMatch, input: &[u8]) -> PreparedRender {
    PreparedRender {
        loaded_match: matched.clone(),
        render_input_json: input.to_vec(),
    }
}

/// Replaces only the serialized snapshot source object in one canonical fixture.
fn replace_sources(input: &str, sources: &str) -> String {
    const PREFIX: &str = r#""sources":"#;
    const SUFFIX: &str = ",\"version\":";
    let start = input.find(PREFIX).expect("fixture sources") + PREFIX.len();
    let end = input.rfind(SUFFIX).expect("fixture snapshot version");
    assert!(end > start);
    format!("{}{}{}", &input[..start], sources, &input[end..])
}

/// Replaces the first exact token after one source-specific marker.
fn replace_after(input: &str, marker: &str, target: &str, replacement: &str) -> String {
    let search_start = input.find(marker).expect("fixture source marker") + marker.len();
    // expose the exact stale fixture token when source-grounded mutations drift
    let target_start = search_start
        + input[search_start..]
            .find(target)
            .unwrap_or_else(|| panic!("fixture source target: {target}"));
    let mut output = input.to_owned();
    output.replace_range(target_start..target_start + target.len(), replacement);
    output
}

/// Replaces one source value while retaining its exact envelope and following source.
fn replace_source_value(input: &str, marker: &str, next_source: &str, replacement: &str) -> String {
    let source_start = input.find(marker).expect("fixture source marker") + marker.len();
    let value_marker = r#""value":"#;
    let value_start = source_start
        + input[source_start..]
            .find(value_marker)
            .expect("fixture source value")
        + value_marker.len();
    let value_end = value_start
        + input[value_start..]
            .find(next_source)
            .expect("following fixture source");
    let mut output = input.to_owned();
    output.replace_range(value_start..value_end, replacement);
    output
}

/// Replaces one complete named source before its following source member.
fn replace_source(input: &str, marker: &str, next_source: &str, replacement: &str) -> String {
    let source_start = input.find(marker).expect("fixture source marker");
    let source_end = source_start
        + input[source_start..]
            .find(next_source)
            .expect("following fixture source");
    let mut output = input.to_owned();
    output.replace_range(source_start..source_end, replacement);
    output
}

/// Builds the canonical pure Node renderer launch with no ambient environment.
fn actual_renderer_launch(root: &Path) -> ProvisionalRendererLaunch {
    // bind the same explicit fixture release and canonical manifest to both process and supervisor
    let build_identity = "p8-admission-fixture";
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            root.join("scripts/register-esbuild.js").into_os_string(),
            OsString::from("ssr/renderer/testProcessEntry.ts"),
            root.join("server/ssr/renderer/testRendererArtifact.ts")
                .into_os_string(),
            OsString::from(build_identity),
            OsString::from(EXPECTED_OPERATION_MANIFEST_VERSION),
        ],
        build_identity.to_owned(),
        root.join("server"),
        64,
        Duration::from_secs(10),
        Duration::from_secs(10),
    )
}

// keep private and redirect classifications outside both loader and renderer effects
#[test]
fn private_and_redirect_paths_never_load_or_render() {
    let loads = Cell::new(0);
    let mut renderer = FakeRenderer::default();
    let private = admit_and_render(
        url("ferry.fyi", "/account", ""),
        Some(StaticTerminalResolver),
        "admit:private",
        // count any incorrect private-path loader invocation
        |_| {
            loads.set(loads.get() + 1);
            Err(())
        },
        &mut renderer,
    )
    .expect("private admission");
    assert_eq!(
        private,
        AdmissionOutcome::Private {
            route_id: "account".to_owned()
        }
    );

    let redirect = admit_and_render(
        url("ferry.fyi", "/forecasting-explained", ""),
        Some(StaticTerminalResolver),
        "admit:redirect",
        // count any incorrect redirect-path loader invocation
        |_| {
            loads.set(loads.get() + 1);
            Err(())
        },
        &mut renderer,
    )
    .expect("redirect admission");
    assert_eq!(
        redirect,
        AdmissionOutcome::Redirect {
            redirect_to: "/forecasting".to_owned(),
            route_id: "forecasting-explained".to_owned(),
        }
    );
    assert_eq!(loads.get(), 0);
    assert_eq!(renderer.calls, 0);
}

// keep unsupported hosts and indeterminate terminal routes outside rendering
#[test]
fn unsupported_and_true_unknown_paths_never_load_or_render() {
    let loads = Cell::new(0);
    let mut renderer = FakeRenderer::default();
    let unsupported = admit_and_render(
        url("example.com", "/about", ""),
        Some(StaticTerminalResolver),
        "admit:host",
        // count any incorrect unsupported-host loader invocation
        |_| {
            loads.set(loads.get() + 1);
            Err(())
        },
        &mut renderer,
    )
    .expect("unsupported admission");
    assert_eq!(unsupported, AdmissionOutcome::UnsupportedHost);
    let unknown = admit_and_render(
        url("ferry.fyi", "/clinton", ""),
        None,
        "admit:unknown",
        // count any incorrect indeterminate-route loader invocation
        |_| {
            loads.set(loads.get() + 1);
            Err(())
        },
        &mut renderer,
    )
    .expect("unknown admission");
    assert_eq!(unknown, AdmissionOutcome::Unknown);
    assert_eq!(loads.get(), 0);
    assert_eq!(renderer.calls, 0);
}

// admit one outer-schema-valid normal snapshot into the isolated renderer seam
#[test]
fn validated_wire_snapshot_identity_reaches_the_renderer_once() {
    let mut renderer = FakeRenderer::default();
    let outcome = admit_and_render(
        url("ferry.fyi", "/about", ""),
        Some(StaticTerminalResolver),
        "admit:about-1",
        // prepare the atomic identity and render bytes from the admitted match
        |matched| Ok(normal_prepared(matched, ABOUT_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("valid snapshot admission");
    assert!(matches!(
        outcome,
        AdmissionOutcome::Rendered {
            canonical_path,
            route_id,
            ..
        } if canonical_path == "/about" && route_id == "about"
    ));
    assert_eq!(renderer.calls, 1);
    assert_eq!(renderer.correlation_id.as_deref(), Some("admit:about-1"));
    assert_eq!(renderer.input, ABOUT_RENDER_INPUT);
}

// reject loader or snapshot identity drift before renderer invocation
#[test]
fn identity_mismatches_fail_before_rendering() {
    let mut renderer = FakeRenderer::default();
    let loader_mismatch = admit_and_render(
        url("ferry.fyi", "/about", ""),
        Some(StaticTerminalResolver),
        "admit:loader-mismatch",
        // change only the loader route identity after classification
        |matched| {
            let mut prepared = normal_prepared(matched, ABOUT_RENDER_INPUT);
            prepared.loaded_match.canonical_path = "/privacy".to_owned();
            Ok(prepared)
        },
        &mut renderer,
    );
    assert!(matches!(loader_mismatch, Err(AdmissionError::Identity(_))));
    let snapshot_mismatch = admit_and_render(
        url("ferry.fyi", "/about", ""),
        Some(StaticTerminalResolver),
        "admit:snapshot-mismatch",
        // change only the snapshot identity inside the actual renderer bytes
        |matched| {
            let mismatched = String::from_utf8(ABOUT_RENDER_INPUT.to_vec())
                .expect("about fixture utf8")
                .replace(r#""routeId":"about""#, r#""routeId":"privacy""#);
            Ok(normal_prepared(matched, mismatched.as_bytes()))
        },
        &mut renderer,
    );
    assert!(matches!(
        snapshot_mismatch,
        Err(AdmissionError::Identity(_))
    ));
    assert_eq!(renderer.calls, 0);
}

// reject malformed, stale, or private snapshot bytes before any renderer call
#[test]
fn malformed_outer_snapshot_data_never_reaches_renderer_ipc() {
    let base = String::from_utf8(NOT_FOUND_RENDER_INPUT.to_vec()).expect("404 fixture utf8");
    let cases = [
        base.replace(
            r#""sources":{}"#,
            r#""sources":{"terminals":{"value":[{"d\u0061taValues":{}}]}}"#,
        ),
        base.replace(r#","sources":{}"#, ""),
        base.replace(r#""version":6"#, r#""version":5"#),
        base.replace(r#""metadata":{"#, r#""metadata":{"unexpected":true,"#),
        format!("{base} trailing"),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed case must fail within admission rather than fake IPC
    for (index, input) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", "/not-real", ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-{index}"),
            // preserve the malformed bytes exactly through the isolated loader seam
            |matched| Ok(not_found_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// admit deterministic Luxon fixed-offset forms without normalizing renderer bytes
#[test]
fn deterministic_luxon_iso_forms_reach_renderer_ipc_unchanged() {
    const VALUES: [&str; 24] = [
        "2026-07-28t12:00:00z",
        "2026-07-28T12+07",
        "2026-07-28T1200+0730",
        "2026-07-28T12:00:00-07:30",
        "2026-07-28T120000,123+0000",
        "2026T12Z",
        "2026-07T12Z",
        "202607T12Z",
        "2026-0728T12Z",
        "202607-28T12Z",
        "20260728T120000Z",
        "+0020260728T12Z",
        "-000001-01-01T00:00Z",
        "2026-W31-2T12:00Z",
        "2026W312T1200+00",
        "2026-W31T12Z",
        "2026-W311T12Z",
        "2026-209T12:00Z",
        "2026209T1200Z",
        "2026-07-28T24:00:00.0001Z",
        "2026-07-28T12:00+99:99",
        "+275760-09-13T00+99:99",
        "+275760-09-13T00-00:01",
        "-271821-04-20T00+00:01",
    ];
    let home = String::from_utf8(HOME_RENDER_INPUT.to_vec()).expect("home fixture utf8");
    let mut renderer = FakeRenderer::default();
    // every TypeScript-oracle-approved fixed-offset vector must cross IPC once
    for (index, value) in VALUES.iter().enumerate() {
        let input = home.replace("2026-07-28T12:00:00.000Z", value);
        let outcome = admit_and_render(
            url("ferry.fyi", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:fixed-offset-iso-{index}"),
            // preserve the exact alternate timestamp spelling through handoff
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        )
        .expect("deterministic fixed-offset ISO admission");
        assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
        assert!(
            renderer
                .input
                .windows(value.len())
                .any(|window| window == value.as_bytes())
        );
    }
    assert_eq!(renderer.calls, VALUES.len());
}

// retain environment-dependent Luxon forms outside the dependency-free boundary
#[test]
fn system_and_named_zone_iso_forms_stop_before_renderer_ipc() {
    const UNRESOLVED: [&str; 6] = [
        "2026-07-28",
        "2026-07-28T12:00",
        "12:00Z",
        "2026-07-28T12:00[America/Los_Angeles]",
        "2026-07-28T12:00-07:00[America/Los_Angeles]",
        "2026-07-28T12:00Z[UTC]",
    ];
    const INVALID: [&str; 15] = [
        "2026-02-30T12Z",
        "2021-W53-1T12Z",
        "2026-W54-1T12Z",
        "2026-366T12Z",
        "2026-07-28T24:01Z",
        "+275760-09-14T00Z",
        "+275760-09-13T00:00:00.001Z",
        "-271821-04-19T23:59:59.999Z",
        "2026-07-28T12:00+7",
        "2026-07-28T12:00+070",
        "2026-07-28T12:00+07:0",
        "2026-07-28T12:00+07:000",
        "2026-07-28T12:30:30.1234567890123456789012345678901Z",
        "2026-07-28T12:30:30.999999999999999999999999999999Z",
        "2026-w31-2T12Z",
    ];
    let home = String::from_utf8(HOME_RENDER_INPUT.to_vec()).expect("home fixture utf8");
    let mut renderer = FakeRenderer::default();
    // unresolved environment-dependent forms fail closed without alternate semantics
    for (index, value) in UNRESOLVED.iter().enumerate() {
        let input = home.replace("2026-07-28T12:00:00.000Z", value);
        let outcome = admit_and_render(
            url("ferry.fyi", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:unresolved-zone-iso-{index}"),
            // retain the environment-dependent spelling for pre-IPC rejection
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert_eq!(
            outcome,
            Err(AdmissionError::SnapshotJson(
                SnapshotJsonError::InvalidSourceSchema
            ))
        );
    }
    // canonically invalid dates, times, offsets, and fractions also stop pre-IPC
    for (index, value) in INVALID.iter().enumerate() {
        let input = home.replace("2026-07-28T12:00:00.000Z", value);
        let outcome = admit_and_render(
            url("ferry.fyi", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-luxon-iso-{index}"),
            // retain the invalid spelling for exact boundary rejection
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert_eq!(
            outcome,
            Err(AdmissionError::SnapshotJson(
                SnapshotJsonError::InvalidSourceSchema
            ))
        );
    }
    assert_eq!(renderer.calls, 0);
}

// execute one alternate fixed-offset spelling through the canonical Node renderer
#[test]
fn renders_alternate_luxon_iso_form_through_actual_node_component() {
    let home = String::from_utf8(HOME_RENDER_INPUT.to_vec())
        .expect("home fixture utf8")
        .replace("2026-07-28T12:00:00.000Z", "2026209T1200+00");
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let outcome = admit_and_render(
        url("ferry.fyi", "/", ""),
        Some(StaticTerminalResolver),
        "admit:actual-alternate-luxon-iso",
        // pass the exact ordinal-date bytes into the canonical validator and renderer
        |matched| Ok(normal_prepared(matched, home.as_bytes())),
        &mut renderer,
    )
    .expect("actual alternate Luxon ISO admission");
    assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// enforce route-owned sources, fixed metadata, and indexing before renderer IPC
#[test]
fn route_policy_drift_never_reaches_renderer_ipc() {
    let not_found = String::from_utf8(NOT_FOUND_RENDER_INPUT.to_vec()).expect("404 fixture utf8");
    let about = String::from_utf8(ABOUT_RENDER_INPUT.to_vec()).expect("about fixture utf8");
    let cases = [
        (
            "/not-real",
            not_found.replace(
                "Page Not Found - Ferry FYI",
                "Incorrect Page Not Found Title",
            ),
        ),
        (
            "/not-real",
            replace_sources(
                &not_found,
                r#"{"editorial":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"authoritatively-unavailable","reason":"source-unavailable","sourceUpdatedAt":null}}"#,
            ),
        ),
        ("/about", replace_sources(&about, "{}")),
        (
            "/about",
            about
                .replace(
                    r#""indexability":"indexable""#,
                    r#""indexability":"noindex""#,
                )
                .replace(r#""robots":"index,follow""#, r#""robots":"noindex,follow""#),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every source or metadata drift must stop after the isolated loader
    for (index, (pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:route-policy-{index}"),
            // retain the admitted route while varying only its serialized snapshot
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert_eq!(
            outcome,
            Err(AdmissionError::SnapshotJson(
                SnapshotJsonError::InvalidRoutePolicy
            ))
        );
    }
    assert_eq!(renderer.calls, 0);
}

// admit only the generated status-host metadata and exact Today source group
#[test]
fn status_host_route_policy_uses_generated_profile() {
    let mut renderer = FakeRenderer::default();
    let outcome = admit_and_render(
        url("howmanyboats.today", "/", ""),
        Some(StaticTerminalResolver),
        "admit:status-profile",
        // pass the source-projected status fixture through the same byte boundary
        |matched| Ok(normal_prepared(matched, STATUS_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("status route admission");
    assert!(matches!(
        outcome,
        AdmissionOutcome::Rendered {
            canonical_path,
            route_id,
            ..
        } if canonical_path == "/" && route_id == "today"
    ));
    assert_eq!(renderer.calls, 1);
}

// validate complete selected source envelopes and payloads before renderer IPC
#[test]
fn selected_nested_source_schemas_are_enforced_before_renderer_ipc() {
    let mut valid_renderer = FakeRenderer::default();
    let valid = admit_and_render(
        url("ferry.fyi", "/", ""),
        Some(StaticTerminalResolver),
        "admit:home-sources",
        // load the canonical Home fixture covering every selected high-traffic source
        |matched| Ok(normal_prepared(matched, HOME_RENDER_INPUT)),
        &mut valid_renderer,
    )
    .expect("valid selected source schemas");
    assert!(matches!(valid, AdmissionOutcome::Rendered { .. }));
    assert_eq!(valid_renderer.calls, 1);

    let home = String::from_utf8(HOME_RENDER_INPUT.to_vec()).expect("home fixture utf8");
    let empty_notices = home.replace(
        r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value","sourceUpdatedAt":null,"value":{"announcements":[{"body":"Fixture notice","id":"fixture","title":"Service notice"}],"maintenance":{"enabled":false,"message":""}}}"#,
        r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty","sourceUpdatedAt":null,"value":{"announcements":[],"maintenance":{"enabled":false,"message":""}}}"#,
    );
    let stale_features = home.replace(
        r#""features":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value","sourceUpdatedAt":null,"value":{"leaderboardsEnabled":true}}"#,
        r#""features":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"stale-usable","sourceUpdatedAt":"2026-07-28T11:00:00.000Z","value":{"leaderboardsEnabled":true}}"#,
    );
    assert_ne!(empty_notices, home);
    assert_ne!(stale_features, home);
    // canonical empty and stale-usable discriminators retain their validated payloads
    for (index, input) in [empty_notices, stale_features].iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:valid-source-outcome-{index}"),
            // keep the route fixed while exercising one canonical source outcome
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut valid_renderer,
        )
        .expect("valid selected source outcome");
        assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
    }
    assert_eq!(valid_renderer.calls, 3);

    let about = String::from_utf8(ABOUT_RENDER_INPUT.to_vec()).expect("about fixture utf8");
    let status = String::from_utf8(STATUS_RENDER_INPUT.to_vec()).expect("status fixture utf8");
    let cases = [
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""leaderboardsEnabled":true"#,
                r#""leaderboardsEnabled":"true""#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""name":"Seattle""#,
                r#""name":"Seattle","privateUrl":"x""#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""outcome":"value""#,
                r#""outcome":"transiently-unavailable""#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""features":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value""#,
                r#""features":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"stale-usable""#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value""#,
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty""#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value","sourceUpdatedAt":null,"value":{"announcements":[{"body":"Fixture notice","id":"fixture","title":"Service notice"}],"maintenance":{"enabled":false,"message":""}}}"#,
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty","sourceUpdatedAt":null,"value":{"maintenance":{"enabled":false,"message":""},"announcements":[]}}"#,
            ),
        ),
        (
            "ferry.fyi",
            "/",
            home.replace(
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value","sourceUpdatedAt":null,"value":{"announcements":[{"body":"Fixture notice","id":"fixture","title":"Service notice"}],"maintenance":{"enabled":false,"message":""}}}"#,
                r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty","sourceUpdatedAt":null,"value":{"announcements":[],"maintenance":{"message":"","enabled":false}}}"#,
            ),
        ),
        (
            "ferry.fyi",
            "/about",
            about.replace(
                r#""publishedAt":null"#,
                r#""publishedAt":"not-an-iso-time""#,
            ),
        ),
        (
            "howmanyboats.today",
            "/",
            status.replace(r#""offline":false"#, r#""offline":"false""#),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed selected source must fail before the renderer seam
    for (index, (hostname, pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url(hostname, pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-source-{index}"),
            // retain route identity while varying only one nested source contract
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// execute the fully selected Home source schemas through the canonical Node validator
#[test]
fn renders_selected_home_sources_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let outcome = admit_and_render(
        url("ferry.fyi", "/", ""),
        Some(StaticTerminalResolver),
        "admit:actual-home-sources",
        // pass the exact TS-oracle-approved Home fixture into the real validator
        |matched| Ok(normal_prepared(matched, HOME_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("actual Home admission");
    match outcome {
        AdmissionOutcome::Rendered {
            reply: RenderReply::ResultJson(result),
            ..
        } => {
            let result = String::from_utf8(result).expect("renderer result utf8");
            assert!(result.contains("Rendered /"));
            assert!(result.contains("ferry-fyi-public-ssr-snapshot"));
            assert!(!result.contains("privateUrl"));
        }
        other => panic!("unexpected actual Home admission outcome: {other:?}"),
    }
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// validate complete schedule and next-schedule payloads before renderer IPC
#[test]
fn schedule_source_schemas_are_enforced_before_renderer_ipc() {
    let mut valid_renderer = FakeRenderer::default();
    let valid = admit_and_render(
        url("howmanyboats.today", "/", ""),
        Some(StaticTerminalResolver),
        "admit:schedule-sources",
        // load the TS-approved fixture with a complete schedule and transient next schedule
        |matched| Ok(normal_prepared(matched, SCHEDULE_RENDER_INPUT)),
        &mut valid_renderer,
    )
    .expect("valid schedule source schemas");
    assert!(matches!(valid, AdmissionOutcome::Rendered { .. }));
    assert_eq!(valid_renderer.calls, 1);

    let schedule =
        String::from_utf8(SCHEDULE_RENDER_INPUT.to_vec()).expect("schedule fixture utf8");
    let cases = [
        schedule.replace(r#","wuid":"fixture-slot""#, ""),
        schedule.replace(
            r#""cancellationReason":"tidal""#,
            r#""cancellationReason":"weather""#,
        ),
        schedule.replace(r#""speed":15"#, r#""speed":"fast""#),
        schedule.replace(
            r#""departureDelta":null"#,
            r#""departureDelta":"late""#,
        ),
        schedule.replace(r#""fullRisk":"unlikely""#, r#""fullRisk":"certain""#),
        schedule.replace(r#""impact":"neutral""#, r#""impact":"unknown""#),
        schedule.replace(r#""waterLevelM":0.1"#, r#""waterLevelM":"high""#),
        schedule.replace(r#","windSpeedKmh":10"#, ""),
        schedule.replace(
            r#""nextSchedule":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"transiently-unavailable","reason":"warming","sourceUpdatedAt":null}"#,
            r#""nextSchedule":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"transiently-unavailable","reason":"warming","sourceUpdatedAt":"2026-07-28T12:00:00.000Z"}"#,
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed schedule branch must stop before the renderer seam
    for (index, input) in cases.iter().enumerate() {
        assert_ne!(input, &schedule);
        let outcome = admit_and_render(
            url("howmanyboats.today", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-schedule-{index}"),
            // retain route identity while mutating one nested schedule branch
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// execute the complete schedule fixture through the canonical Node validator
#[test]
fn renders_complete_schedule_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let outcome = admit_and_render(
        url("howmanyboats.today", "/", ""),
        Some(StaticTerminalResolver),
        "admit:actual-schedule",
        // pass the exact TS-oracle-approved schedule fixture into the real validator
        |matched| Ok(normal_prepared(matched, SCHEDULE_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("actual schedule admission");
    assert!(matches!(
        outcome,
        AdmissionOutcome::Rendered {
            reply: RenderReply::ResultJson(_),
            ..
        }
    ));
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// validate complete terminal topology and public route context before renderer IPC
#[test]
fn route_source_schema_is_enforced_before_renderer_ipc() {
    let mut valid_renderer = FakeRenderer::default();
    let valid = admit_and_render(
        url("howmanyboats.today", "/", ""),
        Some(StaticTerminalResolver),
        "admit:route-source",
        // load the TS-approved fixture covering the complete public route payload
        |matched| Ok(normal_prepared(matched, ROUTE_RENDER_INPUT)),
        &mut valid_renderer,
    )
    .expect("valid route source schema");
    assert!(matches!(valid, AdmissionOutcome::Rendered { .. }));
    assert_eq!(valid_renderer.calls, 1);

    let route = String::from_utf8(ROUTE_RENDER_INPUT.to_vec()).expect("route fixture utf8");
    let cases = [
        route.replace(r#","hasFood":false"#, ""),
        route.replace(
            r#""train":"No train""#,
            r#""train":"No train","unreviewed":"private""#,
        ),
        route.replace(r#""level":"info""#, r#""level":"urgent""#),
        route.replace(r#","url":"https://wsdot.wa.gov""#, ""),
        route.replace(r#""height":720"#, r#""height":null"#),
        route.replace(
            r#""abbreviation":"MUK","id":"14","name":"Mukilteo""#,
            r#""abbreviation":"MUK","id":"14","name":"Mukilteo","slug":"mukilteo""#,
        ),
        route.replace(r#""date":"2026-07-28""#, r#""date":"2026-02-30""#),
        route.replace(r#""days":[1,2,3]"#, r#""days":["Monday"]"#),
        route.replace(r#""terminalIds":["5","14"]"#, r#""terminalIds":[5,14]"#),
        route.replace(
            r#""time":30,"title":"Travel guidance""#,
            r#""time":null,"title":"Travel guidance""#,
        ),
        route.replace(
            r#""route":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"value""#,
            r#""route":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty""#,
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed topology branch must stop before the renderer seam
    for (index, input) in cases.iter().enumerate() {
        assert_ne!(input, &route);
        let outcome = admit_and_render(
            url("howmanyboats.today", "/", ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-route-{index}"),
            // retain route identity while mutating one nested route context branch
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// execute the complete route-context fixture through the canonical Node validator
#[test]
fn renders_complete_route_context_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let outcome = admit_and_render(
        url("howmanyboats.today", "/", ""),
        Some(StaticTerminalResolver),
        "admit:actual-route-context",
        // pass the exact TS-oracle-approved route fixture into the real validator
        |matched| Ok(normal_prepared(matched, ROUTE_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("actual route-context admission");
    assert!(matches!(
        outcome,
        AdmissionOutcome::Rendered {
            reply: RenderReply::ResultJson(_),
            ..
        }
    ));
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// validate top-level bulletin and privacy-reduced camera-frame sources before renderer IPC
#[test]
fn bulletin_and_camera_frame_sources_are_enforced_before_renderer_ipc() {
    const BULLETINS_MARKER: &str = r#""bulletins":{"observedAt":"#;
    const CAMERA_FRAMES_MARKER: &str = r#""cameraFrames":{"observedAt":"#;
    const NEXT_SOURCE: &str = r#"},"notices":"#;
    let bulletins = String::from_utf8(BULLETINS_RENDER_INPUT.to_vec()).expect("bulletins utf8");
    let camera_frames =
        String::from_utf8(CAMERA_FRAMES_RENDER_INPUT.to_vec()).expect("camera frames utf8");
    let empty_bulletins = replace_after(
        &bulletins,
        BULLETINS_MARKER,
        r#""outcome":"value""#,
        r#""outcome":"empty""#,
    );
    let empty_bulletins =
        replace_source_value(&empty_bulletins, BULLETINS_MARKER, NEXT_SOURCE, "[]");
    let empty_camera_frames = replace_after(
        &camera_frames,
        CAMERA_FRAMES_MARKER,
        r#""outcome":"value""#,
        r#""outcome":"empty""#,
    );
    let empty_camera_frames = replace_source_value(
        &empty_camera_frames,
        CAMERA_FRAMES_MARKER,
        NEXT_SOURCE,
        r#"{"frames":{},"sourceUpdatedAt":null}"#,
    );

    let mut valid_renderer = FakeRenderer::default();
    let valid_inputs = [
        ("/clinton/alerts", bulletins.as_bytes()),
        ("/clinton/alerts", empty_bulletins.as_bytes()),
        ("/clinton/cameras", camera_frames.as_bytes()),
        ("/clinton/cameras", empty_camera_frames.as_bytes()),
    ];
    // value and exact empty outcomes for both sources must reach the renderer seam
    for (index, (pathname, input)) in valid_inputs.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:valid-public-source-{index}"),
            // retain canonical route identity while selecting one validated source fixture
            |matched| Ok(normal_prepared(matched, input)),
            &mut valid_renderer,
        )
        .expect("valid public source schema");
        assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
    }
    assert_eq!(valid_renderer.calls, 4);

    let cases = [
        (
            "/clinton/alerts",
            replace_after(
                &bulletins,
                BULLETINS_MARKER,
                r#""bodyHTML":"<p>Top-level service notice</p>","#,
                "",
            ),
        ),
        (
            "/clinton/alerts",
            replace_after(
                &bulletins,
                BULLETINS_MARKER,
                r#""level":"info""#,
                r#""level":"urgent""#,
            ),
        ),
        (
            "/clinton/alerts",
            replace_after(
                &bulletins,
                BULLETINS_MARKER,
                r#""url":"https://ferry.fyi/clinton/alerts""#,
                r#""url":null"#,
            ),
        ),
        (
            "/clinton/alerts",
            replace_after(
                &bulletins,
                BULLETINS_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""checkedAt":1775000000,"#,
                "",
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""status":"available""#,
                r#""status":"stale""#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""frameToken":"public-frame-token""#,
                r#""frameToken":1"#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""sourceUpdatedAt":1774999999"#,
                r#""sourceUpdatedAt":"2026-07-28T12:00:00.000Z""#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""status":"unavailable""#,
                r#""status":"unavailable","error":"provider detail""#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &empty_camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""sourceUpdatedAt":null"#,
                r#""sourceUpdatedAt":1"#,
            ),
        ),
        (
            "/clinton/cameras",
            replace_after(
                &empty_camera_frames,
                CAMERA_FRAMES_MARKER,
                r#""value":{"frames":{},"sourceUpdatedAt":null}"#,
                r#""value":{"sourceUpdatedAt":null,"frames":{}}"#,
            ),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed nested source must stop before the renderer seam
    for (index, (pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-public-source-{index}"),
            // retain route identity while mutating one nested public source branch
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// execute both complete source fixtures through the canonical Node validator
#[test]
fn renders_bulletins_and_camera_frames_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let cases = [
        (
            "/clinton/alerts",
            "admit:actual-bulletins",
            BULLETINS_RENDER_INPUT,
        ),
        (
            "/clinton/cameras",
            "admit:actual-camera-frames",
            CAMERA_FRAMES_RENDER_INPUT,
        ),
    ];
    // one bounded child must render both TS-oracle-approved snapshots serially
    for (pathname, correlation_id, input) in cases {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            correlation_id,
            // pass the complete approved source fixture into the real validator
            |matched| Ok(normal_prepared(matched, input)),
            &mut renderer,
        )
        .expect("actual nested-source admission");
        assert!(matches!(
            outcome,
            AdmissionOutcome::Rendered {
                reply: RenderReply::ResultJson(_),
                ..
            }
        ));
    }
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// validate exact fare discriminators and privacy-reduced vessels before renderer IPC
#[test]
fn fare_and_vessel_sources_are_enforced_before_renderer_ipc() {
    const FARES_MARKER: &str = r#""fares":{"observedAt":"#;
    const VESSELS_MARKER: &str = r#""vessels":{"observedAt":"#;
    const NEXT_SOURCE: &str = r#"},"notices":"#;
    const NEXT_SOURCE_MEMBER: &str = r#","notices":"#;
    let fares = String::from_utf8(FARES_RENDER_INPUT.to_vec()).expect("fares utf8");
    let no_fare = String::from_utf8(NO_FARE_RENDER_INPUT.to_vec()).expect("no-fare utf8");
    let vessels = String::from_utf8(VESSELS_RENDER_INPUT.to_vec()).expect("vessels utf8");
    let stale_fares = replace_after(
        &fares,
        FARES_MARKER,
        r#""outcome":"value""#,
        r#""outcome":"stale-usable""#,
    );
    let empty_vessels = replace_after(
        &vessels,
        VESSELS_MARKER,
        r#""outcome":"value""#,
        r#""outcome":"empty""#,
    );
    let empty_vessels = replace_source_value(&empty_vessels, VESSELS_MARKER, NEXT_SOURCE, "[]");
    // build one exact payload-free transient vessel source for either admitted reason
    let transient_vessel_source = |reason: &str| {
        format!(
            r#""vessels":{{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"transiently-unavailable","reason":"{reason}","sourceUpdatedAt":null}}"#
        )
    };
    let warming_vessels = replace_source(
        &vessels,
        r#""vessels":"#,
        NEXT_SOURCE_MEMBER,
        &transient_vessel_source("warming"),
    );
    let refreshing_vessels = replace_source(
        &vessels,
        r#""vessels":"#,
        NEXT_SOURCE_MEMBER,
        &transient_vessel_source("refreshing"),
    );

    let mut valid_renderer = FakeRenderer::default();
    let valid_inputs = [
        ("/clinton/fare", fares.as_bytes()),
        ("/clinton/fare", no_fare.as_bytes()),
        ("/clinton/fare", stale_fares.as_bytes()),
        ("/clinton/map", vessels.as_bytes()),
        ("/clinton/map", empty_vessels.as_bytes()),
        ("/clinton/map", warming_vessels.as_bytes()),
        ("/clinton/map", refreshing_vessels.as_bytes()),
    ];
    // every canonical value, stale, empty, and transient branch must reach rendering
    for (index, (pathname, input)) in valid_inputs.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:valid-fare-vessel-{index}"),
            // retain canonical route identity while selecting one validated source branch
            |matched| Ok(normal_prepared(matched, input)),
            &mut valid_renderer,
        )
        .expect("valid fare or vessel schema");
        assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
    }
    assert_eq!(valid_renderer.calls, 7);

    let cases = [
        (
            "/clinton/fare",
            replace_after(&fares, FARES_MARKER, r#""collectionDescription":null,"#, ""),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""directionIndependent":false"#,
                r#""directionIndependent":"false""#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""sourceCacheFlushDate":null"#,
                r#""sourceCacheFlushDate":1"#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""tripDate":"2026-07-28""#,
                r#""tripDate":"2026-02-30""#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""amount":5.25,"freshness""#,
                r#""amount":-1,"freshness""#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""standardVehicle":{"oneWay":{"amount":0"#,
                r#""standardVehicle":{"oneWay":{"amount":1"#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &fares,
                FARES_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &no_fare,
                FARES_MARKER,
                r#","sourceUrl":"https://wsdot.wa.gov/ferries/fares""#,
                "",
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &no_fare,
                FARES_MARKER,
                r#""kind":"no-fare""#,
                r#""kind":"catalog""#,
            ),
        ),
        (
            "/clinton/fare",
            replace_after(
                &no_fare,
                FARES_MARKER,
                r#""noFare":{"#,
                r#""defaultRates":null,"noFare":{"#,
            ),
        ),
        (
            "/clinton/map",
            replace_after(&vessels, VESSELS_MARKER, r#","inService":true"#, ""),
        ),
        (
            "/clinton/map",
            replace_after(
                &vessels,
                VESSELS_MARKER,
                r#""heading":182.5"#,
                r#""heading":null"#,
            ),
        ),
        (
            "/clinton/map",
            replace_after(&vessels, VESSELS_MARKER, r#","longitude":-122.31"#, ""),
        ),
        (
            "/clinton/map",
            replace_after(
                &vessels,
                VESSELS_MARKER,
                r#""speed":15.5"#,
                r#""speed":15.5,"error":"provider detail""#,
            ),
        ),
        (
            "/clinton/map",
            replace_after(
                &vessels,
                VESSELS_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/clinton/map",
            replace_after(
                &warming_vessels,
                VESSELS_MARKER,
                r#""sourceUpdatedAt":null"#,
                r#""sourceUpdatedAt":"2026-07-28T12:00:00.000Z""#,
            ),
        ),
        (
            "/clinton/map",
            replace_after(
                &warming_vessels,
                VESSELS_MARKER,
                r#""reason":"warming""#,
                r#""reason":"unavailable""#,
            ),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed discriminator, field, or outcome must stop before renderer IPC
    for (index, (pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-fare-vessel-{index}"),
            // retain route identity while mutating one fare or vessel contract branch
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// execute current fares, no-fare, and vessels through the canonical Node validator
#[test]
fn renders_fares_and_vessels_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let cases = [
        (
            "/clinton/fare",
            "admit:actual-current-fares",
            FARES_RENDER_INPUT,
        ),
        (
            "/clinton/fare",
            "admit:actual-no-fare",
            NO_FARE_RENDER_INPUT,
        ),
        ("/clinton/map", "admit:actual-vessels", VESSELS_RENDER_INPUT),
    ];
    // one bounded child must render all three TS-oracle-approved snapshots serially
    for (pathname, correlation_id, input) in cases {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            correlation_id,
            // pass the complete approved source fixture into the real validator
            |matched| Ok(normal_prepared(matched, input)),
            &mut renderer,
        )
        .expect("actual fare or vessel admission");
        assert!(matches!(
            outcome,
            AdmissionOutcome::Rendered {
                reply: RenderReply::ResultJson(_),
                ..
            }
        ));
    }
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// validate both guidance groups and both leaderboard families before renderer IPC
#[test]
fn guidance_and_leaderboard_sources_are_enforced_before_renderer_ipc() {
    const TICKET_MARKER: &str = r#""ticketGuidance":{"observedAt":"#;
    const ALERT_MARKER: &str = r#""alertGuidance":{"observedAt":"#;
    const INDEX_MARKER: &str = r#""leaderboardIndex":{"observedAt":"#;
    const LEADERBOARD_MARKER: &str = r#""leaderboard":{"observedAt":"#;
    const SNAPSHOT_VERSION: &str = r#"},"version":"#;
    const EMPTY_INDEX_SOURCE: &str = r#""leaderboardIndex":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"empty","sourceUpdatedAt":"2026-07-28T12:00:00.000Z","value":{"defaultPeriod":"all","entities":[]}}"#;
    let ticket = String::from_utf8(TICKET_GUIDANCE_RENDER_INPUT.to_vec()).expect("ticket utf8");
    let alert = String::from_utf8(ALERT_GUIDANCE_RENDER_INPUT.to_vec()).expect("alert utf8");
    let index = String::from_utf8(LEADERBOARD_INDEX_RENDER_INPUT.to_vec()).expect("index utf8");
    let disabled_index = String::from_utf8(LEADERBOARD_INDEX_DISABLED_RENDER_INPUT.to_vec())
        .expect("disabled index utf8");
    let leaderboard =
        String::from_utf8(LEADERBOARD_RENDER_INPUT.to_vec()).expect("leaderboard utf8");
    let empty_leaderboard = String::from_utf8(LEADERBOARD_DISABLED_RENDER_INPUT.to_vec())
        .expect("disabled leaderboard utf8");
    let vessel_leaderboard = String::from_utf8(VESSEL_LEADERBOARD_RENDER_INPUT.to_vec())
        .expect("vessel leaderboard utf8");
    let unavailable_scanner = replace_after(
        &ticket,
        TICKET_MARKER,
        r#""barcodeScanner":"available""#,
        r#""barcodeScanner":"unavailable""#,
    );
    let empty_index = replace_source(
        &index,
        r#""leaderboardIndex":"#,
        SNAPSHOT_VERSION,
        EMPTY_INDEX_SOURCE,
    );
    let noindex_index = index
        .replace(
            r#""indexability":"indexable""#,
            r#""indexability":"noindex""#,
        )
        .replace(r#""robots":"index,follow""#, r#""robots":"noindex,follow""#);
    let noindex_leaderboard = leaderboard
        .replace(
            r#""indexability":"indexable""#,
            r#""indexability":"noindex""#,
        )
        .replace(r#""robots":"index,follow""#, r#""robots":"noindex,follow""#);

    let mut valid_renderer = FakeRenderer::default();
    let valid_inputs = [
        ("/tickets", ticket.as_bytes()),
        ("/tickets", unavailable_scanner.as_bytes()),
        ("/clinton/subscribe", alert.as_bytes()),
        ("/leaderboards", index.as_bytes()),
        ("/leaderboards", noindex_index.as_bytes()),
        ("/leaderboards", empty_index.as_bytes()),
        ("/leaderboards", disabled_index.as_bytes()),
        ("/leaderboards/terminals/5", leaderboard.as_bytes()),
        ("/leaderboards/terminals/5", noindex_leaderboard.as_bytes()),
        ("/leaderboards/terminals/5", empty_leaderboard.as_bytes()),
        (
            "/leaderboards/vessels/vessel-1",
            vessel_leaderboard.as_bytes(),
        ),
    ];
    // every canonical guidance, value, and exact empty branch must reach rendering
    for (case_index, (pathname, input)) in valid_inputs.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:valid-guidance-leaderboard-{case_index}"),
            // retain canonical route identity while selecting one approved source branch
            |matched| Ok(normal_prepared(matched, input)),
            &mut valid_renderer,
        )
        .expect("valid guidance or leaderboard schema");
        assert!(matches!(outcome, AdmissionOutcome::Rendered { .. }));
    }
    assert_eq!(valid_renderer.calls, 11);

    let cases = [
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""barcodeScanner":"available","#,
                "",
            ),
        ),
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""barcodeScanner":"available""#,
                r#""barcodeScanner":"native""#,
            ),
        ),
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""savedTickets":"after-hydration""#,
                r#""savedTickets":true"#,
            ),
        ),
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""ticketLookup":"after-hydration""#,
                r#""ticketLookup":"after-hydration","serverRendering":true"#,
            ),
        ),
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""body":"Sign in after hydration to manage private tickets.""#,
                r#""body":null"#,
            ),
        ),
        (
            "/tickets",
            replace_after(
                &ticket,
                TICKET_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/clinton/subscribe",
            replace_after(&alert, ALERT_MARKER, r#","title":"Alerts""#, ""),
        ),
        (
            "/clinton/subscribe",
            replace_after(
                &alert,
                ALERT_MARKER,
                r#""title":"Alerts""#,
                r#""title":"Alerts","href":"/account""#,
            ),
        ),
        (
            "/clinton/subscribe",
            replace_after(
                &alert,
                ALERT_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(
                &index,
                INDEX_MARKER,
                r#""defaultPeriod":"week""#,
                r#""defaultPeriod":"day""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(&index, INDEX_MARKER, r#","label":"All riders""#, ""),
        ),
        (
            "/leaderboards",
            replace_after(
                &index,
                INDEX_MARKER,
                r#""kind":"system""#,
                r#""kind":"route""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(
                &index,
                INDEX_MARKER,
                r#""label":"All riders""#,
                r#""label":"All riders","slug":"all""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(
                &index,
                INDEX_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(
                &empty_index,
                INDEX_MARKER,
                r#""defaultPeriod":"all""#,
                r#""defaultPeriod":"week""#,
            ),
        ),
        (
            "/leaderboards",
            replace_after(
                &empty_index,
                INDEX_MARKER,
                r#""value":{"defaultPeriod":"all","entities":[]}"#,
                r#""value":{"entities":[],"defaultPeriod":"all"}"#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(&leaderboard, LEADERBOARD_MARKER, r#","entityId":"5""#, ""),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &leaderboard,
                LEADERBOARD_MARKER,
                r#""period":"month""#,
                r#""period":"day""#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &leaderboard,
                LEADERBOARD_MARKER,
                r#""rank":1"#,
                r#""rank":"first""#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &leaderboard,
                LEADERBOARD_MARKER,
                r#""supporterBadge":true"#,
                r#""supporterBadge":null"#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &leaderboard,
                LEADERBOARD_MARKER,
                r#""supporterBadge":true"#,
                r#""supporterBadge":true,"avatarUrl":"https://example.test/avatar"#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &leaderboard,
                LEADERBOARD_MARKER,
                r#""outcome":"value""#,
                r#""outcome":"empty""#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &empty_leaderboard,
                LEADERBOARD_MARKER,
                r#""kind":"system""#,
                r#""kind":"terminal""#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &empty_leaderboard,
                LEADERBOARD_MARKER,
                r#""entity":{"id":"","kind":"system","label":""}"#,
                r#""entity":{"kind":"system","id":"","label":""}"#,
            ),
        ),
        (
            "/leaderboards/terminals/5",
            replace_after(
                &empty_leaderboard,
                LEADERBOARD_MARKER,
                r#""value":{"entity":{"id":"","kind":"system","label":""},"entityId":"","period":"all","ranks":[]}"#,
                r#""value":{"entityId":"","entity":{"id":"","kind":"system","label":""},"period":"all","ranks":[]}"#,
            ),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // every malformed field, discriminator, optional value, or empty sentinel stops pre-IPC
    for (case_index, (pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-guidance-leaderboard-{case_index}"),
            // retain route identity while mutating one guidance or leaderboard branch
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert!(matches!(outcome, Err(AdmissionError::SnapshotJson(_))));
    }
    assert_eq!(renderer.calls, 0);
}

// enforce source-dependent leaderboard publication, entity identity, and SEO before IPC
#[test]
fn leaderboard_publication_policy_is_enforced_before_renderer_ipc() {
    const FEATURES_MARKER: &str = r#""features":{"observedAt":"#;
    const INDEX_VERSION: &str = r#"},"version":"#;
    const INDEX_UNAVAILABLE: &str = r#""leaderboardIndex":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"authoritatively-unavailable","reason":"source-unavailable","sourceUpdatedAt":null}"#;
    const NOTICES_UNAVAILABLE: &str = r#""notices":{"observedAt":"2026-07-28T12:00:00.000Z","outcome":"authoritatively-unavailable","reason":"source-unavailable","sourceUpdatedAt":null}"#;
    let index = String::from_utf8(LEADERBOARD_INDEX_RENDER_INPUT.to_vec()).expect("index utf8");
    let disabled_index = String::from_utf8(LEADERBOARD_INDEX_DISABLED_RENDER_INPUT.to_vec())
        .expect("disabled index utf8");
    let leaderboard =
        String::from_utf8(LEADERBOARD_RENDER_INPUT.to_vec()).expect("leaderboard utf8");
    let disabled_leaderboard = String::from_utf8(LEADERBOARD_DISABLED_RENDER_INPUT.to_vec())
        .expect("disabled leaderboard utf8");
    let vessel = String::from_utf8(VESSEL_LEADERBOARD_RENDER_INPUT.to_vec())
        .expect("vessel leaderboard utf8");
    let stale_features = replace_after(
        &index,
        FEATURES_MARKER,
        r#""outcome":"value""#,
        r#""outcome":"stale-usable""#,
    );
    let stale_features = replace_after(
        &stale_features,
        FEATURES_MARKER,
        r#""sourceUpdatedAt":null"#,
        r#""sourceUpdatedAt":"2026-07-28T12:00:00.000Z""#,
    );
    let unavailable_index = replace_source(
        &index,
        r#""leaderboardIndex":"#,
        INDEX_VERSION,
        INDEX_UNAVAILABLE,
    );
    let unavailable_notices = replace_source(
        &index,
        r#""notices":"#,
        r#","leaderboardIndex":"#,
        NOTICES_UNAVAILABLE,
    );
    let disabled_with_data = index
        .replace(
            r#""leaderboardsEnabled":true"#,
            r#""leaderboardsEnabled":false"#,
        )
        .replace(
            r#""indexability":"indexable""#,
            r#""indexability":"noindex""#,
        )
        .replace(r#""robots":"index,follow""#, r#""robots":"noindex,follow""#);
    let disabled_but_indexable = disabled_index
        .replace(
            r#""indexability":"noindex""#,
            r#""indexability":"indexable""#,
        )
        .replace(r#""robots":"noindex,follow""#, r#""robots":"index,follow""#);
    let enabled_empty_detail = disabled_leaderboard.replace(
        r#""leaderboardsEnabled":false"#,
        r#""leaderboardsEnabled":true"#,
    );
    let cases = [
        ("/leaderboards", stale_features),
        ("/leaderboards", unavailable_index),
        ("/leaderboards", unavailable_notices),
        ("/leaderboards", disabled_with_data),
        ("/leaderboards", disabled_but_indexable),
        (
            "/leaderboards/terminals/5",
            disabled_leaderboard.replace(
                "Washington State Ferries Schedules & Wait Reports - Ferry FYI",
                "Clinton Terminal Leaderboard - Ferry FYI",
            ),
        ),
        ("/leaderboards/terminals/5", enabled_empty_detail),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(r#""entity":{"id":"5""#, r#""entity":{"id":"7""#),
        ),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(r#""entityId":"5""#, r#""entityId":"7""#),
        ),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(r#""kind":"terminal""#, r#""kind":"vessel""#),
        ),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(r#""label":"Clinton""#, r#""label":"Wrong""#),
        ),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(
                "Clinton Terminal Leaderboard - Ferry FYI",
                "Wrong Terminal Leaderboard - Ferry FYI",
            ),
        ),
        (
            "/leaderboards/terminals/5",
            leaderboard.replace(
                "View public all-time, monthly, and weekly Ferry FYI rankings from eligible foreground check-ins at the Clinton Washington State Ferries terminal.",
                "Wrong leaderboard description.",
            ),
        ),
        (
            "/leaderboards/vessels/vessel-1",
            vessel.replace(r#""kind":"vessel""#, r#""kind":"terminal""#),
        ),
        (
            "/leaderboards/vessels/vessel-1",
            vessel.replace(
                "Kitsap Vessel Leaderboard - Ferry FYI",
                "Wrong Vessel Leaderboard - Ferry FYI",
            ),
        ),
    ];
    let mut renderer = FakeRenderer::default();
    // structurally valid but producer-incoherent snapshots must never reach renderer IPC
    for (case_index, (pathname, input)) in cases.iter().enumerate() {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            &format!("admit:invalid-leaderboard-policy-{case_index}"),
            // retain route identity while mutating one source-dependent publication fact
            |matched| Ok(normal_prepared(matched, input.as_bytes())),
            &mut renderer,
        );
        assert_eq!(
            outcome,
            Err(AdmissionError::SnapshotJson(
                SnapshotJsonError::InvalidRoutePolicy
            ))
        );
    }
    assert_eq!(renderer.calls, 0);
}

// execute all remaining source families through the canonical Node validator
#[test]
fn renders_guidance_and_leaderboards_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let cases = [
        (
            "/tickets",
            "admit:actual-ticket",
            TICKET_GUIDANCE_RENDER_INPUT,
        ),
        (
            "/clinton/subscribe",
            "admit:actual-alert-guidance",
            ALERT_GUIDANCE_RENDER_INPUT,
        ),
        (
            "/leaderboards",
            "admit:actual-leaderboard-index",
            LEADERBOARD_INDEX_RENDER_INPUT,
        ),
        (
            "/leaderboards/terminals/5",
            "admit:actual-leaderboard",
            LEADERBOARD_RENDER_INPUT,
        ),
        (
            "/leaderboards",
            "admit:actual-disabled-leaderboard-index",
            LEADERBOARD_INDEX_DISABLED_RENDER_INPUT,
        ),
        (
            "/leaderboards/terminals/5",
            "admit:actual-disabled-leaderboard",
            LEADERBOARD_DISABLED_RENDER_INPUT,
        ),
        (
            "/leaderboards/vessels/vessel-1",
            "admit:actual-vessel-leaderboard",
            VESSEL_LEADERBOARD_RENDER_INPUT,
        ),
    ];
    // one bounded child must render all seven TS-oracle-approved snapshots serially
    for (pathname, correlation_id, input) in cases {
        let outcome = admit_and_render(
            url("ferry.fyi", pathname, ""),
            Some(StaticTerminalResolver),
            correlation_id,
            // pass the complete approved source fixture into the real validator
            |matched| Ok(normal_prepared(matched, input)),
            &mut renderer,
        )
        .expect("actual guidance or leaderboard admission");
        assert!(matches!(
            outcome,
            AdmissionOutcome::Rendered {
                reply: RenderReply::ResultJson(_),
                ..
            }
        ));
    }
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}

// enforce the exact full-envelope byte budget before fake renderer invocation
#[test]
fn oversized_render_input_never_reaches_renderer_ipc() {
    let correlation_id = "admit:oversized";
    let input = vec![b' '; maximum_render_input_bytes(correlation_id.len()) + 1];
    let mut renderer = FakeRenderer::default();
    let outcome = admit_and_render(
        url("ferry.fyi", "/not-real", ""),
        Some(StaticTerminalResolver),
        correlation_id,
        // return one byte beyond the complete correlated frame budget
        |matched| Ok(not_found_prepared(matched, &input)),
        &mut renderer,
    );
    assert_eq!(
        outcome,
        Err(AdmissionError::SnapshotJson(SnapshotJsonError::ByteLimit))
    );
    assert_eq!(renderer.calls, 0);
}

// route an unknown public request through the separate neutral 404 admission path
#[test]
fn unknown_public_path_uses_neutral_not_found_identity() {
    let mut renderer = FakeRenderer::default();
    let outcome = admit_and_render(
        url("ferry.fyi", "/not-real", "?secret=canary"),
        Some(StaticTerminalResolver),
        "admit:not-found-1",
        // assert the requested path and query were discarded before snapshot load
        |matched| {
            assert_eq!(matched.canonical_path, "/404");
            assert_eq!(matched.route.id, "unknown-public-path");
            assert_eq!(matched.query.query_key().0, "");
            Ok(not_found_prepared(matched, NOT_FOUND_RENDER_INPUT))
        },
        &mut renderer,
    )
    .expect("not-found admission");
    assert!(matches!(
        outcome,
        AdmissionOutcome::Rendered {
            canonical_path,
            route_id,
            ..
        } if canonical_path == "/404" && route_id == "unknown-public-path"
    ));
    assert_eq!(renderer.calls, 1);
}

// execute the admitted neutral 404 through only the canonical isolated Node renderer
#[test]
fn renders_admitted_not_found_through_actual_node_component() {
    let root = std::env::current_dir().expect("repository root");
    let mut renderer = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn canonical isolated renderer");
    let outcome = admit_and_render(
        url("ferry.fyi", "/not-real", "?secret=canary"),
        Some(StaticTerminalResolver),
        "admit:actual-404",
        // prepare the exact validated 404 request used by the canonical component
        |matched| Ok(not_found_prepared(matched, NOT_FOUND_RENDER_INPUT)),
        &mut renderer,
    )
    .expect("actual not-found admission");
    match outcome {
        AdmissionOutcome::Rendered {
            reply: RenderReply::ResultJson(result),
            ..
        } => {
            let result = String::from_utf8(result).expect("renderer result utf8");
            assert!(result.contains("Rendered /404"));
            assert!(result.contains("ferry-fyi-public-ssr-snapshot"));
            assert!(result.contains(r#""mode":"snapshot""#));
            assert!(!result.contains("secret=canary"));
        }
        other => panic!("unexpected actual admission outcome: {other:?}"),
    }
    renderer.shutdown().expect("shutdown canonical renderer");
    assert!(renderer.is_reaped());
}
