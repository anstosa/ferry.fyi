//! Exercise the common WSF JSON provider without selecting an HTTP runtime.

use crate::wsf_json_provider::*;
use std::cell::Cell;

#[derive(Debug, PartialEq)]
struct CapturedRequest {
    accept: &'static str,
    debug: String,
    logged_url: String,
    method: &'static str,
    timeout: WsfJsonTimeout,
    url: String,
}

#[derive(Default)]
struct Transport {
    attempts: Vec<CapturedRequest>,
    receipts: Vec<WsfJsonReceipt>,
    reject: Option<&'static str>,
}

impl Transport {
    /// Remove the oldest transport-owned receipt for deferred delivery.
    fn take_receipt(&mut self) -> WsfJsonReceipt {
        self.receipts.remove(0)
    }
}

impl WsfJsonTransport for Transport {
    type Error = &'static str;

    /// Copy the request before retaining its opaque delivery authority.
    fn start_wsf_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJsonReceipt,
    ) -> Result<(), Self::Error> {
        self.attempts.push(CapturedRequest {
            accept: request.accept(),
            debug: format!("{request:?}"),
            logged_url: request.logged_url().to_owned(),
            method: request.method(),
            timeout: request.timeout(),
            url: request.url().to_owned(),
        });
        // definite refusal cannot retain delivery authority
        if let Some(source) = self.reject.take() {
            return Err(source);
        }
        self.receipts.push(receipt);
        Ok(())
    }
}

const REQUEST_CASES: [(&str, &str); 26] = [
    (
        "vessels-space",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/one two",
    ),
    (
        "vessel-cache",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/cacheflushdate",
    ),
    (
        "vessel-locations",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations",
    ),
    (
        "vessel-verbose",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose",
    ),
    (
        "terminal-cache",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/cacheflushdate",
    ),
    (
        "terminal-verbose",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalverbose",
    ),
    (
        "terminal-space",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace",
    ),
    (
        "cameras",
        "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx",
    ),
    (
        "schedule-range",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/validdaterange",
    ),
    (
        "schedule-mates",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/terminalsandmates/2026-11-24",
    ),
    (
        "schedule-route",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/7/3",
    ),
    (
        "schedule",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/schedule/2026-11-24/7/3",
    ),
    (
        "fare-terminals",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminals/2026-11-24",
    ),
    (
        "fare-range",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/validdaterange",
    ),
    (
        "fare-mates",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalmates/2026-11-24/7",
    ),
    (
        "fare-combos",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalcomboverbose/2026-11-24",
    ),
    (
        "fare-cache",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/cacheflushdate",
    ),
    (
        "fare-items",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/farelineitems/2026-11-24/7/3/true",
    ),
    (
        "fare-totals",
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/faretotals/2026-11-24/7/3/true/1,9/2,4",
    ),
    (
        "unicode",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/Puyallup ☃",
    ),
    (
        "encoded-slash",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/a%2Fb",
    ),
    (
        "dot-normalized",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/a/../vesselverbose",
    ),
    (
        "userinfo-port",
        "https://user:secret@www.wsdot.wa.gov:444/ferries/api/vessels/rest/vesselverbose",
    ),
    (
        "empty-query",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?",
    ),
    (
        "empty-fragment",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose#",
    ),
    (
        "empty-query-fragment",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?#",
    ),
];

const INVALID_CASES: [(&str, &str, &str); 6] = [
    ("foreign", "https://example.test/internal", "Error"),
    (
        "http",
        "http://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose",
        "Error",
    ),
    (
        "query",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest?target=internal",
        "Error",
    ),
    (
        "fragment",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest#internal",
        "Error",
    ),
    (
        "malformed-percent",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/%zz",
        "URIError",
    ),
    (
        "relative",
        "/ferries/api/vessels/rest/vesselverbose",
        "TypeError",
    ),
];

/// Project one Rust request into the source-oracle wire format.
fn request_line(name: &str, input: &str) -> String {
    let request = WsfJsonRequest::build(
        input,
        "fake key&x",
        WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
    )
    .expect("accepted Node request must build");
    format!(
        "request\t{name}\t{}\t{}\t{}\t{}\tvalue",
        request.url(),
        request.timeout().requested_ms(),
        request.method(),
        request.accept()
    )
}

/// Project one local refusal into the source-oracle error vocabulary.
fn invalid_line(name: &str, input: &str, node_kind: &str) -> String {
    let result = WsfJsonRequest::build(
        input,
        "fake key&x",
        WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
    );
    assert!(result.is_err());
    format!("invalid\t{name}\t{node_kind}\tno-fetch")
}

/// Emit exact source-compatible URL observations for the external checker.
#[test]
fn wsf_json_provider_oracle() {
    println!("WSF JSON provider oracle begin");
    // preserve actual source call order
    for (name, input) in REQUEST_CASES {
        println!("{}", request_line(name, input));
    }
    // preserve source rejection order
    for (name, input, node_kind) in INVALID_CASES {
        println!("{}", invalid_line(name, input, node_kind));
    }
    println!("WSF JSON provider oracle end");
}

/// Prove credentials are available only to the physical transport boundary.
#[test]
fn request_debug_and_diagnostics_never_expose_access_code() {
    let request = WsfJsonRequest::build(
        "https://user:secret@www.wsdot.wa.gov:444/ferries/api/vessels/rest/vesselverbose",
        "fake key&x",
        WsfJsonTimeout::for_environment(WsfJsonEnvironment::Development, None),
    )
    .unwrap();
    assert_eq!(request.method(), "GET");
    assert_eq!(request.accept(), "application/json");
    assert!(request.url().contains("fake%20key%26x"));
    assert!(!request.logged_url().contains("fake"));
    assert!(request.logged_url().contains("apiaccesscode=[redacted]"));
    let rendered = format!("{request:?}");
    assert!(!rendered.contains("fake"));
    assert!(!rendered.contains("user:secret"));
    assert_eq!(request.timeout().requested_ms(), 5_000.0);
    assert_eq!(request.timeout().delay_ms(), 5_000);
}

/// Prove Node delay normalization keeps the requested and runtime values distinct.
#[test]
fn timeout_projection_preserves_fraction_and_bounds_invalid_values() {
    let fractional = WsfJsonTimeout::from_number(1_250.5);
    assert_eq!(fractional.requested_ms(), 1_250.5);
    assert_eq!(fractional.node_delay_ms(), 1_250.5);
    assert_eq!(fractional.delay_ms(), 1_250);
    // invalid Node delays all use its one-millisecond warning projection
    for value in [
        f64::NAN,
        f64::INFINITY,
        -1.0,
        0.5,
        f64::from(i32::MAX) + 1.0,
    ] {
        let timeout = WsfJsonTimeout::from_number(value);
        assert_eq!(timeout.node_delay_ms(), 1.0);
        assert_eq!(timeout.delay_ms(), 1);
    }
}

/// Start one accepted request and return its retained receipt.
fn start_one(
    provider: &mut WsfJsonProvider,
    transport: &mut Transport,
    path: &str,
) -> WsfJsonReceipt {
    let started = provider
        .start(
            transport,
            path,
            "fake key&x",
            WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
        )
        .unwrap();
    assert!(started.request_id() > 0);
    assert!(provider.pending_requests() > 0);
    transport.take_receipt()
}

/// Admit one response header and return its still-timed body custody.
fn admit_body(
    provider: &mut WsfJsonProvider,
    receipt: &WsfJsonReceipt,
    status: u16,
) -> WsfJsonBodyReceipt {
    match provider
        .deliver_headers(
            receipt,
            WsfJsonDelivery::<&'static str>::Response { status },
        )
        .unwrap()
    {
        WsfJsonHeaderOutcome::Body(receipt) => receipt,
        WsfJsonHeaderOutcome::Unavailable(_) => panic!("response headers retain body custody"),
    }
}

/// Preserve readiness while success and decode failure update only offline state.
#[test]
fn successful_and_failed_decode_set_only_source_offline_state() {
    let path = "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    provider.set_core_ready(true);
    provider.set_warming(false);
    let receipt = start_one(&mut provider, &mut transport, path);
    let body_receipt = admit_body(&mut provider, &receipt, 200);
    let body_reads = Cell::new(0);
    let decode_reads = Cell::new(0);
    let outcome = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || {
                body_reads.set(body_reads.get() + 1);
                b"{\"ok\":true}".as_slice()
            },
            |bytes| {
                decode_reads.set(decode_reads.get() + 1);
                assert_eq!(bytes, b"{\"ok\":true}");
                Ok::<_, &'static str>("decoded")
            },
        )
        .unwrap();
    assert_eq!(outcome, WsfJsonOutcome::Value("decoded"));
    assert_eq!((body_reads.get(), decode_reads.get()), (1, 1));
    assert!(provider.status().core_ready());
    assert!(!provider.status().warming());
    assert!(!provider.status().offline());

    let receipt = start_one(&mut provider, &mut transport, path);
    let body_receipt = admit_body(&mut provider, &receipt, 200);
    let outcome = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"invalid".as_slice(),
            |_| Err::<(), _>("invalid json"),
        )
        .unwrap();
    assert_eq!(
        outcome,
        WsfJsonOutcome::Unavailable(WsfJsonFailure::Decode("invalid json"))
    );
    assert!(provider.status().offline());
    assert!(provider.status().core_ready());
    assert!(!provider.status().warming());
}

/// Prove response headers update shared offline state before body custody is read.
#[test]
fn response_header_state_precedes_body_and_preserves_newer_concurrent_failure() {
    let path = "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    let first = start_one(&mut provider, &mut transport, path);
    let second = start_one(&mut provider, &mut transport, path);
    let body_receipt = match provider
        .deliver_headers(
            &first,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .unwrap()
    {
        WsfJsonHeaderOutcome::Body(receipt) => receipt,
        WsfJsonHeaderOutcome::Unavailable(_) => panic!("successful headers retain body custody"),
    };
    let mut foreign = WsfJsonProvider::new();
    let foreign_read = Cell::new(false);
    let foreign_result: Result<WsfJsonOutcome<'_, (), &'static str, &'static str>, _> = foreign
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::Bytes,
            || {
                foreign_read.set(true);
                &[]
            },
            |_| {
                foreign_read.set(true);
                Ok(())
            },
        );
    assert_eq!(foreign_result, Err(WsfJsonDeliveryError::ForeignReceipt));
    assert!(!foreign_read.get());
    assert!(!provider.status().offline());
    let timeout = provider
        .deliver_headers(&second, WsfJsonDelivery::<&'static str>::Timeout)
        .unwrap();
    assert!(matches!(
        timeout,
        WsfJsonHeaderOutcome::Unavailable(WsfJsonHeaderFailure::Timeout)
    ));
    assert!(provider.status().offline());
    let outcome = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"{}".as_slice(),
            |_| Ok::<_, &'static str>(()),
        )
        .unwrap();
    assert_eq!(outcome, WsfJsonOutcome::Value(()));
    assert!(provider.status().offline());
    let replay_read = Cell::new(false);
    let replay: Result<WsfJsonOutcome<'_, (), &'static str, &'static str>, _> = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::Bytes,
            || {
                replay_read.set(true);
                &[]
            },
            |_| {
                replay_read.set(true);
                Ok(())
            },
        );
    assert_eq!(replay, Err(WsfJsonDeliveryError::ReplayedReceipt));
    assert!(!replay_read.get());
    assert_eq!(provider.pending_requests(), 0);
}

/// Prove HTTP errors read text once while transport and timeout never read a body.
#[test]
fn unavailable_paths_are_terminal_and_do_not_retry_or_overread() {
    let path = "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    let receipt = start_one(&mut provider, &mut transport, path);
    let body_receipt = admit_body(&mut provider, &receipt, 503);
    assert!(provider.status().offline());
    let body_reads = Cell::new(0);
    let decode_reads = Cell::new(0);
    let outcome = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || {
                body_reads.set(body_reads.get() + 1);
                b"upstream body".as_slice()
            },
            |_| {
                decode_reads.set(decode_reads.get() + 1);
                Ok::<_, &'static str>(())
            },
        )
        .unwrap();
    assert_eq!(
        outcome,
        WsfJsonOutcome::Unavailable(WsfJsonFailure::Http {
            status: 503,
            body: b"upstream body",
        })
    );
    assert_eq!((body_reads.get(), decode_reads.get()), (1, 0));

    // terminal transport outcomes settle before any body custody exists
    for delivery in [
        WsfJsonDelivery::Timeout,
        WsfJsonDelivery::Transport("socket failed"),
    ] {
        let receipt = start_one(&mut provider, &mut transport, path);
        let outcome = provider.deliver_headers(&receipt, delivery).unwrap();
        assert!(matches!(outcome, WsfJsonHeaderOutcome::Unavailable(_)));
    }
    assert_eq!(transport.attempts.len(), 3);
    assert_eq!(provider.pending_requests(), 0);
    assert!(provider.status().offline());
}

/// Classify aborts during successful JSON and unsuccessful text reads as timeouts.
#[test]
fn body_stage_timeout_is_typed_and_never_reads_bytes_or_decoder() {
    let path = "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    // both response.json and response.text remain under the same request timer
    for status in [200, 503] {
        let receipt = start_one(&mut provider, &mut transport, path);
        let body_receipt = admit_body(&mut provider, &receipt, status);
        let read = Cell::new(false);
        let outcome: WsfJsonOutcome<'_, (), &'static str, &'static str> = provider
            .deliver_body(
                &body_receipt,
                WsfJsonBodyDelivery::Timeout,
                || {
                    read.set(true);
                    &[]
                },
                |_| {
                    read.set(true);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(
            outcome,
            WsfJsonOutcome::Unavailable(WsfJsonFailure::Timeout)
        );
        assert!(!read.get());
        assert!(provider.status().offline());
        let replay = provider.deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || {
                read.set(true);
                &[]
            },
            |_| {
                read.set(true);
                Ok::<_, &'static str>(())
            },
        );
        assert!(matches!(replay, Err(WsfJsonDeliveryError::ReplayedReceipt)));
        assert!(!read.get());
    }
    let receipt = start_one(&mut provider, &mut transport, path);
    let body_receipt = admit_body(&mut provider, &receipt, 200);
    let outcome: WsfJsonOutcome<'_, (), &'static str, &'static str> = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::Body("body read failed"),
            || panic!("typed body failure cannot read bytes"),
            |_| panic!("typed body failure cannot decode"),
        )
        .unwrap();
    assert_eq!(
        outcome,
        WsfJsonOutcome::Unavailable(WsfJsonFailure::Body("body read failed"))
    );
    assert_eq!(transport.attempts.len(), 3);
    assert_eq!(provider.pending_requests(), 0);
}

/// Prove foreign and replayed receipts cannot inspect deferred body or decoder closures.
#[test]
fn receipt_authority_precedes_deferred_result_inspection() {
    let path = "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
    let mut first = WsfJsonProvider::new();
    let mut second = WsfJsonProvider::new();
    let mut transport = Transport::default();
    let receipt = start_one(&mut first, &mut transport, path);
    let result = second.deliver_headers(
        &receipt,
        WsfJsonDelivery::<&'static str>::Response { status: 200 },
    );
    assert!(matches!(result, Err(WsfJsonDeliveryError::ForeignReceipt)));
    assert_eq!(first.pending_requests(), 1);

    let outcome = first
        .deliver_headers(&receipt, WsfJsonDelivery::<&'static str>::Timeout)
        .unwrap();
    assert!(matches!(
        outcome,
        WsfJsonHeaderOutcome::Unavailable(WsfJsonHeaderFailure::Timeout)
    ));
    let replay = first.deliver_headers(
        &receipt,
        WsfJsonDelivery::<&'static str>::Response { status: 200 },
    );
    assert!(matches!(replay, Err(WsfJsonDeliveryError::ReplayedReceipt)));
}

/// Prove validation and definite local refusal never leave a deliverable attempt.
#[test]
fn invalid_request_and_local_refusal_leave_no_pending_request() {
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    let invalid = provider.start(
        &mut transport,
        "https://example.test/internal?apiaccesscode=secret",
        "fake key&x",
        WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
    );
    let Err(WsfJsonStartError::Request(error)) = invalid else {
        panic!("foreign origin must be rejected locally")
    };
    assert!(!format!("{error:?}").contains("secret"));
    assert_eq!(transport.attempts.len(), 0);
    assert_eq!(provider.pending_requests(), 0);

    transport.reject = Some("local refusal");
    let rejected = provider.start(
        &mut transport,
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose",
        "fake key&x",
        WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
    );
    assert_eq!(rejected, Err(WsfJsonStartError::Transport("local refusal")));
    assert_eq!(transport.attempts.len(), 1);
    assert_eq!(provider.pending_requests(), 0);
    assert_eq!(transport.receipts.len(), 0);
    assert!(provider.status().offline());
    assert!(transport.attempts[0].debug.contains("[redacted]"));
}
