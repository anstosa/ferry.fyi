use super::*;
use crate::http::http_date::{HeaderDate, parse_header_date};

#[derive(Default)]
struct ObservedDateParser;

impl CameraFrameDateParseBoundary for ObservedDateParser {
    /// Return an explicit test observation without narrowing the product parser boundary.
    fn observed_milliseconds(&self, value: &str) -> Option<i64> {
        match parse_header_date(Some(value)).resolve(|_| None) {
            Ok(observed) => observed,
            Err(error) => panic!("test parser cannot collapse {error:?}"),
        }
    }
}

/// Build one configured frame source.
fn source(id: &str, url: &str) -> CameraFrameSource {
    CameraFrameSource {
        id: id.to_owned(),
        image_url: url.to_owned(),
    }
}

/// Build one successful observed HEAD response.
fn ok(headers: CameraFrameHeadHeaders) -> CameraFrameHeadOutcome {
    CameraFrameHeadOutcome::Response {
        status: 200,
        headers,
    }
}

/// Extract the pending command set and exact read custody.
fn pending(
    start: CameraFrameStatusReadStart,
) -> (Vec<CameraFrameHeadCommand>, PendingCameraFrameStatusRead) {
    match start {
        CameraFrameStatusReadStart::Pending { commands, read } => (commands, read),
        CameraFrameStatusReadStart::Ready(_) => panic!("expected pending camera frame read"),
    }
}

/// Publish one command or fail the fixture on an unexpected ownership rejection.
fn publish(
    tracker: &mut CameraFrameStatusTracker,
    command: CameraFrameHeadCommand,
    outcome: CameraFrameHeadOutcome,
    parser: &ObservedDateParser,
) -> CameraFramePublication {
    match tracker.observe_head(command, outcome, parser) {
        CameraFrameHeadObservation::Published(publication) => publication,
        CameraFrameHeadObservation::Rejected { .. } => panic!("expected exact publication"),
    }
}

/// Extract one fully settled response and preserve its source key order companion.
fn completed(observation: CameraFrameReadObservation) -> CameraFrameStatusReadResult {
    match observation {
        CameraFrameReadObservation::Completed(result) => result,
        CameraFrameReadObservation::Pending => panic!("expected completed camera frame read"),
        CameraFrameReadObservation::Rejected => panic!("expected matching publication"),
        CameraFrameReadObservation::NotPending => panic!("expected pending read custody"),
    }
}

#[test]
fn concurrent_inputs_start_distinct_heads_and_coalesce_duplicates() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut times = [10_000, 10_001, 10_002].into_iter();
    let (mut commands, mut read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![
            source("cam-a", "https://frames/a.jpg"),
            source("cam-b", "https://frames/b.jpg"),
            source("cam-a", "https://frames/a-new.jpg"),
        ],
        || times.next().expect("one clock read per input"),
    ));

    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].camera_id(), "cam-a");
    assert_eq!(commands[1].camera_id(), "cam-b");
    assert_eq!(commands[0].url(), "https://frames/a.jpg");
    assert_eq!(commands[0].method(), CameraFrameRequestMethod::Head);
    assert_eq!(commands[0].timeout_ms(), 5_000);

    let parser = ObservedDateParser;
    let a = commands.remove(0);
    let b = commands.remove(0);
    let b_publication = publish(
        &mut tracker,
        b,
        ok(CameraFrameHeadHeaders::default()),
        &parser,
    );
    assert!(matches!(
        read.observe_publication(&b_publication),
        CameraFrameReadObservation::Pending
    ));
    let a_publication = publish(
        &mut tracker,
        a,
        ok(CameraFrameHeadHeaders::default()),
        &parser,
    );
    let result = completed(read.observe_publication(&a_publication));

    assert_eq!(result.ordered_camera_ids(), ["cam-a", "cam-b"]);
    assert_eq!(result.response().len(), 2);
    assert_eq!(result.response()["cam-a"].image_url, "https://frames/a.jpg");
    assert_eq!(result.response()["cam-b"].image_url, "https://frames/b.jpg");
}

#[test]
fn cache_interval_is_strict_and_anchored_to_request_start() {
    let mut tracker = CameraFrameStatusTracker::new();
    let (mut commands, mut first_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/a.jpg")],
        || 100_000,
    ));
    let parser = ObservedDateParser;
    let publication = publish(
        &mut tracker,
        commands.remove(0),
        ok(CameraFrameHeadHeaders::default()),
        &parser,
    );
    let _ = completed(first_read.observe_publication(&publication));

    let fresh = begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/ignored.jpg")],
        || 109_499,
    );
    let CameraFrameStatusReadStart::Ready(fresh) = fresh else {
        panic!("strictly younger status must be ready");
    };
    assert_eq!(fresh.response()["cam-a"].image_url, "https://frames/a.jpg");

    let (commands, _) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/new.jpg")],
        || 109_500,
    ));
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].url(), "https://frames/new.jpg");
}

#[test]
fn validators_keep_source_order_truthiness_and_unchanged_update_time() {
    let mut tracker = CameraFrameStatusTracker::new();
    let (mut commands, mut first_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/a.jpg")],
        || 200_000,
    ));
    let headers = CameraFrameHeadHeaders {
        etag: Some("etag-a".to_owned()),
        last_modified: Some(String::new()),
        content_length: Some("  ".to_owned()),
    };
    let parser = ObservedDateParser;
    let first_publication = publish(
        &mut tracker,
        commands.remove(0),
        ok(headers.clone()),
        &parser,
    );
    let first = completed(first_read.observe_publication(&first_publication));
    assert_eq!(
        first.response()["cam-a"].frame_token.as_deref(),
        Some("etag-a|  ")
    );
    assert_eq!(first.response()["cam-a"].frame_updated_at, Some(200.0));

    let (mut commands, mut second_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/a.jpg")],
        || 209_500,
    ));
    let second_publication = publish(&mut tracker, commands.remove(0), ok(headers), &parser);
    let second = completed(second_read.observe_publication(&second_publication));
    assert_eq!(second.response()["cam-a"].frame_updated_at, Some(200.0));
}

#[test]
fn date_parse_boundary_preserves_epoch_negative_and_malformed_rules() {
    assert_eq!(
        parse_header_date(Some("Thu, 01 Jan 1970 00:00:00 GMT")),
        HeaderDate::UtcMillis(0)
    );
    assert_eq!(
        parse_header_date(Some("Wed, 31 Dec 1969 23:59:59 GMT")),
        HeaderDate::UtcMillis(-1_000)
    );
    assert_eq!(
        parse_header_date(Some("1969-12-31T23:59:59.999Z")),
        HeaderDate::UtcMillis(-1)
    );
    assert_eq!(parse_header_date(Some("not-a-date")), HeaderDate::Ignored);

    let mut tracker = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let cases = [
        ("zero", "Thu, 01 Jan 1970 00:00:00 GMT", 100.0),
        ("negative", "Wed, 31 Dec 1969 23:59:59 GMT", -1.0),
        ("negative-floor", "1969-12-31T23:59:59.999Z", -1.0),
        ("invalid", "not-a-date", 100.0),
    ];
    // each distinct camera proves one observed Date.parse branch
    for (camera_id, date, expected) in cases {
        let (mut commands, mut read) = pending(begin_camera_frame_status_read(
            &mut tracker,
            vec![source(camera_id, "https://frames/date.jpg")],
            || 100_000,
        ));
        let publication = publish(
            &mut tracker,
            commands.remove(0),
            ok(CameraFrameHeadHeaders {
                etag: Some("token".to_owned()),
                last_modified: Some(date.to_owned()),
                content_length: None,
            }),
            &parser,
        );
        let result = completed(read.observe_publication(&publication));
        assert_eq!(
            result.response()[camera_id].frame_updated_at,
            Some(expected)
        );
    }
    assert_eq!(
        tracker
            .status("invalid")
            .and_then(|status| status.frame_token.as_deref()),
        Some("token|not-a-date")
    );
}

#[test]
fn stale_threshold_is_strict_and_unknown_epoch_remains_fresh() {
    let mut tracker = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let cases = [
        ("exact", 400_000, "Thu, 01 Jan 1970 00:01:40 GMT", false),
        ("past", 401_000, "Thu, 01 Jan 1970 00:01:40 GMT", true),
        ("epoch", 401_000, "Thu, 01 Jan 1970 00:00:00 GMT", false),
    ];
    // stale becomes true only after the exact five-minute boundary
    for (camera_id, checked_ms, date, expected_stale) in cases {
        let (mut commands, mut read) = pending(begin_camera_frame_status_read(
            &mut tracker,
            vec![source(camera_id, "https://frames/stale.jpg")],
            || checked_ms,
        ));
        let publication = publish(
            &mut tracker,
            commands.remove(0),
            ok(CameraFrameHeadHeaders {
                etag: None,
                last_modified: Some(date.to_owned()),
                content_length: None,
            }),
            &parser,
        );
        let result = completed(read.observe_publication(&publication));
        assert_eq!(result.response()[camera_id].is_stale, expected_stale);
    }
    assert_eq!(
        tracker
            .status("epoch")
            .and_then(|status| status.frame_updated_at),
        Some(401.0)
    );
}

#[test]
fn failures_reuse_exact_previous_fields_and_fresh_failure_is_unknown() {
    let mut tracker = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let (mut commands, mut initial_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/old.jpg")],
        || 100_000,
    ));
    let initial_publication = publish(
        &mut tracker,
        commands.remove(0),
        ok(CameraFrameHeadHeaders {
            etag: Some("old-token".to_owned()),
            last_modified: None,
            content_length: None,
        }),
        &parser,
    );
    let _ = completed(initial_read.observe_publication(&initial_publication));

    let (mut commands, mut failed_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![
            source("cam-a", "https://frames/model-new.jpg"),
            source("cam-b", "https://frames/fresh.jpg"),
        ],
        || 410_001,
    ));
    let old_failure = publish(
        &mut tracker,
        commands.remove(0),
        CameraFrameHeadOutcome::Response {
            status: 418,
            headers: CameraFrameHeadHeaders::default(),
        },
        &parser,
    );
    assert!(matches!(
        failed_read.observe_publication(&old_failure),
        CameraFrameReadObservation::Pending
    ));
    let fresh_failure = publish(
        &mut tracker,
        commands.remove(0),
        CameraFrameHeadOutcome::Failure {
            error: "null".to_owned(),
        },
        &parser,
    );
    let result = completed(failed_read.observe_publication(&fresh_failure));
    let old = &result.response()["cam-a"];
    assert_eq!(old.image_url, "https://frames/old.jpg");
    assert_eq!(old.frame_token.as_deref(), Some("old-token"));
    assert_eq!(old.frame_updated_at, Some(100.0));
    assert_eq!(old.error.as_deref(), Some("HEAD 418"));
    assert!(old.is_stale);
    let fresh = &result.response()["cam-b"];
    assert_eq!(fresh.image_url, "https://frames/fresh.jpg");
    assert_eq!(fresh.frame_token, None);
    assert_eq!(fresh.frame_updated_at, None);
    assert_eq!(fresh.error.as_deref(), Some("null"));
    assert!(!fresh.is_stale);
}

#[test]
fn exact_publication_survives_newer_replacement_before_waiter_observes() {
    let mut tracker = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let (mut old_commands, mut old_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/old.jpg")],
        || 0,
    ));
    let old_publication = publish(
        &mut tracker,
        old_commands.remove(0),
        ok(CameraFrameHeadHeaders {
            etag: Some("old".to_owned()),
            ..CameraFrameHeadHeaders::default()
        }),
        &parser,
    );

    let (mut new_commands, mut new_read) = pending(begin_camera_frame_status_read(
        &mut tracker,
        vec![source("cam-a", "https://frames/new.jpg")],
        || 9_500,
    ));
    let new_publication = publish(
        &mut tracker,
        new_commands.remove(0),
        ok(CameraFrameHeadHeaders {
            etag: Some("new".to_owned()),
            ..CameraFrameHeadHeaders::default()
        }),
        &parser,
    );
    let new_result = completed(new_read.observe_publication(&new_publication));
    let old_result = completed(old_read.observe_publication(&old_publication));

    assert_eq!(
        new_result.response()["cam-a"].frame_token.as_deref(),
        Some("new")
    );
    assert_eq!(
        old_result.response()["cam-a"].frame_token.as_deref(),
        Some("old")
    );
    assert_eq!(
        tracker
            .status("cam-a")
            .and_then(|status| status.frame_token.as_deref()),
        Some("new")
    );
}

#[test]
fn foreign_publication_rejects_without_consuming_either_waiter() {
    let mut first_tracker = CameraFrameStatusTracker::new();
    let mut second_tracker = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let (mut first_commands, mut first_read) = pending(begin_camera_frame_status_read(
        &mut first_tracker,
        vec![source("cam-a", "https://frames/first.jpg")],
        || 0,
    ));
    let (mut second_commands, mut second_read) = pending(begin_camera_frame_status_read(
        &mut second_tracker,
        vec![source("cam-a", "https://frames/second.jpg")],
        || 0,
    ));
    let second_publication = publish(
        &mut second_tracker,
        second_commands.remove(0),
        ok(CameraFrameHeadHeaders::default()),
        &parser,
    );
    assert!(matches!(
        first_read.observe_publication(&second_publication),
        CameraFrameReadObservation::Rejected
    ));
    let second = completed(second_read.observe_publication(&second_publication));
    assert_eq!(
        second.response()["cam-a"].image_url,
        "https://frames/second.jpg"
    );

    let first_publication = publish(
        &mut first_tracker,
        first_commands.remove(0),
        ok(CameraFrameHeadHeaders::default()),
        &parser,
    );
    let first = completed(first_read.observe_publication(&first_publication));
    assert_eq!(
        first.response()["cam-a"].image_url,
        "https://frames/first.jpg"
    );
}

#[test]
fn foreign_tracker_returns_exact_command_and_outcome_custody() {
    let mut owner = CameraFrameStatusTracker::new();
    let mut foreign = CameraFrameStatusTracker::new();
    let parser = ObservedDateParser;
    let (mut commands, mut read) = pending(begin_camera_frame_status_read(
        &mut owner,
        vec![source("cam-a", "https://frames/a.jpg")],
        || 1_000,
    ));
    let command = commands.remove(0);
    let rejected = foreign.observe_head(
        command,
        CameraFrameHeadOutcome::Failure {
            error: "AbortError: source timeout".to_owned(),
        },
        &parser,
    );
    let CameraFrameHeadObservation::Rejected { command, outcome } = rejected else {
        panic!("foreign tracker must not publish");
    };
    assert!(foreign.status("cam-a").is_none());

    let publication = publish(&mut owner, command, outcome, &parser);
    let result = completed(read.observe_publication(&publication));
    assert_eq!(
        result.response()["cam-a"].error.as_deref(),
        Some("AbortError: source timeout")
    );
}
