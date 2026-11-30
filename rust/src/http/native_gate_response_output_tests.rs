use super::*;
use crate::http::{
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue,
        tests::{Event, Sink},
    },
    native_ingress_gate::{NativeGateCode, NativeGateRefusal},
};

/// Read the final buffered body from the inert sink.
fn final_body(sink: &Sink) -> Option<&[u8]> {
    // the sender always terminates with one final event
    match sink.events.last() {
        Some(Event::End(Some(body))) => Some(body),
        _ => None,
    }
}

/// Guard refusals retain exact private metadata and body-free envelope order.
#[test]
fn writes_body_free_guard_refusal_with_exact_metadata() {
    let mut sink = Sink::default();
    write_native_gate_refusal(
        "GET",
        NativeGateRefusal {
            status: 403,
            code: NativeGateCode::NativeError("https_required"),
        },
        Freshness::default(),
        Some("max-age=15552000"),
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
    // all three installed cache fields remain no-store
    for name in [
        Name::CacheControl,
        Name::CdnCacheControl,
        Name::SurrogateControl,
    ] {
        assert!(sink.events.contains(&Event::Set(name, "no-store".into())));
    }
    assert!(sink.events.contains(&Event::Set(
        Name::StrictTransportSecurity,
        "max-age=15552000".into(),
    )));
    assert!(
        sink.events
            .contains(&Event::Set(Name::XRobotsTag, "noindex, noarchive".into(),))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::ContentType,
        "application/json; charset=utf-8".into(),
    )));
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Set(Name::WwwAuthenticate, _)))
    );
    assert_eq!(
        final_body(&sink),
        Some(
            br#"{"error":"https_required","schemaVersion":1,"serverPolicyGeneration":null}"#
                .as_slice()
        )
    );
}

/// Candidate guards keep their candidate envelope while HEAD remains bodyless.
#[test]
fn preserves_endpoint_and_method_specific_guard_output() {
    let mut candidate = Sink::default();
    write_native_gate_refusal(
        "POST",
        NativeGateRefusal {
            status: 403,
            code: NativeGateCode::CandidateOutcome(AutomaticCheckinOutcome::AuthenticationFailed),
        },
        Freshness::default(),
        None,
        &mut candidate,
    )
    .unwrap();
    assert_eq!(
        final_body(&candidate),
        Some(
            br#"{"credited":false,"disposition":"final","outcome":"authentication_failed","schemaVersion":1,"serverPolicyGeneration":null}"#
                .as_slice()
        )
    );

    let mut head = Sink::default();
    write_native_gate_refusal(
        "HEAD",
        NativeGateRefusal {
            status: 404,
            code: NativeGateCode::NativeError("not_found"),
        },
        Freshness::default(),
        None,
        &mut head,
    )
    .unwrap();
    assert_eq!(head.events.last(), Some(&Event::End(None)));
    assert!(
        head.events.contains(&Event::Set(
            Name::ContentLength,
            br#"{"error":"not_found","schemaVersion":1,"serverPolicyGeneration":null}"#
                .len()
                .to_string(),
        ))
    );
}

/// Parser failures emit only native errors and leave other owners untouched.
#[test]
fn writes_native_body_refusal_without_claiming_outer_errors() {
    let mut sink = Sink::default();
    assert_eq!(
        write_native_early_body_refusal(
            "POST",
            EarlyBodyError::Native(NativeWireFailure::Candidate {
                status: 413,
                outcome: AutomaticCheckinOutcome::PayloadTooLarge,
            }),
            Freshness::default(),
            None,
            &mut sink,
        )
        .unwrap(),
        NativeEarlyBodyResponseOutput::Written
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(413)));
    assert_eq!(
        final_body(&sink),
        Some(
            br#"{"credited":false,"disposition":"final","outcome":"payload_too_large","schemaVersion":1,"serverPolicyGeneration":null}"#
                .as_slice()
        )
    );

    let mut untouched = Sink::default();
    let error = EarlyBodyError::OuterDefault { status: 400 };
    assert_eq!(
        write_native_early_body_refusal("POST", error, Freshness::default(), None, &mut untouched,)
            .unwrap(),
        NativeEarlyBodyResponseOutput::Handoff(error)
    );
    assert!(untouched.events.is_empty());
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FailedStatus;

#[derive(Default)]
struct FailingSink {
    calls: usize,
}

impl BufferedResponseSink for FailingSink {
    type Error = FailedStatus;

    /// Fail before any response metadata can be installed.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.calls += 1;
        Err(FailedStatus)
    }

    /// No header can follow a failed status selection.
    fn set(&mut self, _: Name, _: BufferedHeaderValue<'_>) -> Result<(), Self::Error> {
        panic!("header after failed status")
    }

    /// Guard output has no append-owned fields.
    fn append(&mut self, _: Name, _: BufferedHeaderValue<'_>) -> Result<(), Self::Error> {
        panic!("append after failed status")
    }

    /// Guard output has no vary fields.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("vary after failed status")
    }

    /// No removal can follow a failed status selection.
    fn remove(&mut self, _: Name) -> Result<(), Self::Error> {
        panic!("remove after failed status")
    }

    /// No body can follow a failed status selection.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body after failed status")
    }
}

/// Physical sink failure remains explicit and does not trigger a second send.
#[test]
fn surfaces_output_failure_once() {
    let mut sink = FailingSink::default();
    assert_eq!(
        write_native_gate_refusal(
            "GET",
            NativeGateRefusal {
                status: 404,
                code: NativeGateCode::NativeError("not_found"),
            },
            Freshness::default(),
            None,
            &mut sink,
        ),
        Err(NativeGateResponseOutputError::Sink(FailedStatus))
    );
    assert_eq!(sink.calls, 1);
}
