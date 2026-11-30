//! Verify Wave2Go source semantics with inert response, document, and date fixtures only.

use std::collections::VecDeque;

use super::*;

const USER_AGENT: &str = "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)";
const TICKET_BODY: &str = "fixture-ticket-document";
const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/ticket.ts");
const NODE_TEST_SOURCE: &str = include_str!("../../../tests/server/ticket-lookup.test.ts");

#[derive(Default)]
struct Fixtures {
    requests: Vec<WsfTicketRequest>,
    responses: VecDeque<Result<WsfTicketFixtureResponse, &'static str>>,
}

impl Fixtures {
    /// Queue one inert source response.
    fn response(&mut self, status: u16, headers: &str, body: &str) {
        self.responses.push_back(Ok(WsfTicketFixtureResponse {
            body: body.to_owned(),
            headers: headers.to_owned(),
            status,
        }));
    }

    /// Queue one inert transport refusal.
    fn failure(&mut self) {
        self.responses.push_back(Err("fixture refusal"));
    }
}

impl WsfTicketFixtureSource for Fixtures {
    type Error = &'static str;

    /// Record exact request metadata before returning the scripted response.
    fn respond(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketFixtureResponse, Self::Error> {
        self.requests.push(request);
        self.responses.pop_front().expect("fixture response")
    }
}

#[derive(Default)]
struct Projection {
    calls: Vec<String>,
    date_calls: Vec<String>,
    spans: VecDeque<Result<Option<Vec<WsfTicketSpan>>, &'static str>>,
    dates: VecDeque<Result<f64, &'static str>>,
}

impl Projection {
    /// Queue one present lookup element with ordered span projections.
    fn present(&mut self, spans: Vec<WsfTicketSpan>) {
        self.spans.push_back(Ok(Some(spans)));
    }

    /// Queue one missing lookup element.
    fn missing(&mut self) {
        self.spans.push_back(Ok(None));
    }
}

impl WsfTicketProjection for Projection {
    type Error = &'static str;

    /// Return the next already-projected fixed-selector result.
    fn ticket_lookup_spans(
        &mut self,
        html: &str,
    ) -> Result<Option<Vec<WsfTicketSpan>>, Self::Error> {
        self.calls.push(html.to_owned());
        self.spans.pop_front().expect("span projection")
    }

    /// Return the next already-projected Luxon date result.
    fn expiration_millis(&mut self, text: &str) -> Result<f64, Self::Error> {
        self.date_calls.push(text.to_owned());
        self.dates.pop_front().expect("date projection")
    }
}

/// Construct one exact projected span.
fn span(data_text: &str, text_content: &str) -> WsfTicketSpan {
    WsfTicketSpan {
        data_text: Some(data_text.to_owned()),
        text_content: text_content.to_owned(),
    }
}

/// Queue the canonical landing cookie and successful ticket body.
fn successful_responses(fixtures: &mut Fixtures) {
    fixtures.response(
        200,
        "HTTP/2 200\r\nset-cookie: session=test; path=/\r\n\r\n",
        "ok",
    );
    fixtures.response(200, "HTTP/2 200\r\n\r\n", TICKET_BODY);
}

/// Construct the complete canonical ticket span list.
fn complete_spans() -> Vec<WsfTicketSpan> {
    vec![
        span("Description", "Seattle / Bainbridge Multi-Ride"),
        span("ExpirationDate", "July 30, 2026"),
        span("VisualId", "1234567890"),
        span("ItemName", "Adult Multi-Ride Pass"),
        span("Plu", "ABC123"),
        span("Price", "$45.00"),
        span("Status", "Valid"),
        span("TotalRemainingUses", "10"),
    ]
}

/// Extract one successful lookup without requiring the private failure to implement debug.
fn successful(result: Result<Option<Ticket>, TicketProviderFailure>) -> Option<Ticket> {
    // a provider failure is never accepted by success fixtures
    match result {
        Ok(ticket) => ticket,
        Err(_) => panic!("expected successful fixture lookup"),
    }
}

/// Extract one unavailable error for exact message and status assertions.
fn unavailable_parts(error: TicketProviderFailure) -> (String, Option<f64>) {
    // only source-unavailable failures are accepted by this helper
    match error {
        TicketProviderFailure::Unavailable { message, status } => (message, status),
        TicketProviderFailure::Other => panic!("expected unavailable failure"),
    }
}

/// refuse one request at the typed transport boundary
struct RefusedTransport(WsfTicketTransportError);

impl WsfTicketTransport for RefusedTransport {
    /// model a terminal transport failure without creating any process
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError> {
        assert_eq!(request.kind(), WsfTicketRequestKind::Landing);
        Err(self.0)
    }
}

/// preserve distinct source messages and prevent stale recovery for cleanup failure
#[test]
fn transport_errors_preserve_source_availability_categories() {
    // the three source transport errors remain eligible for stale account recovery
    for (error, expected) in [
        (
            WsfTicketTransportError::RequestFailed,
            "Wave2Go curl request failed",
        ),
        (
            WsfTicketTransportError::StatusMissing,
            "Wave2Go curl status was missing",
        ),
        (
            WsfTicketTransportError::StatusInvalid,
            "Wave2Go curl status was invalid",
        ),
    ] {
        let mut provider = WsfTicketProvider::new();
        let mut projection = Projection::default();
        let result = provider.fetch_ticket_transport(
            "fixture",
            USER_AGENT,
            &mut RefusedTransport(error),
            &mut projection,
        );
        let failure = result.expect_err("terminal transport failure");
        assert_eq!(unavailable_parts(failure), (expected.into(), None));
        assert!(projection.calls.is_empty());
    }
    let result = WsfTicketProvider::new().fetch_ticket_transport(
        "fixture",
        USER_AGENT,
        &mut RefusedTransport(WsfTicketTransportError::CleanupFailed),
        &mut Projection::default(),
    );
    assert!(matches!(result, Err(TicketProviderFailure::Other)));
}

/// Prove closed metadata, canonical encoding, truthful identity, and complete projection.
#[test]
fn request_and_ticket_projection_match_source() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    let mut projection = Projection::default();
    projection.present(complete_spans());
    projection.dates.push_back(Ok(1_806_038_400_000.0));

    let ticket =
        successful(provider.fetch_ticket("123 /ü?", USER_AGENT, &mut fixtures, &mut projection))
            .expect("complete ticket");

    assert_eq!(fixtures.requests.len(), 2);
    let landing = &fixtures.requests[0];
    assert_eq!(landing.kind(), WsfTicketRequestKind::Landing);
    assert_eq!(landing.method(), "GET");
    assert_eq!(landing.url(), WAVE2GO_LANDING_URL);
    assert_eq!(landing.accept(), WAVE2GO_ACCEPT);
    assert_eq!(landing.accept_language(), WAVE2GO_ACCEPT_LANGUAGE);
    assert_eq!(landing.user_agent(), USER_AGENT);
    assert_eq!(landing.timeout_seconds(), 20);
    assert!(landing.follows_redirects());
    assert_eq!(landing.cookie(), None);
    assert_eq!(landing.referer(), None);
    let lookup = &fixtures.requests[1];
    assert_eq!(lookup.kind(), WsfTicketRequestKind::Ticket);
    assert_eq!(
        lookup.url(),
        "https://wave2go.wsdot.com/webstore/account/ticketLookup.aspx?VisualID=123%20%2F%C3%BC%3F"
    );
    assert_eq!(lookup.cookie(), Some("session=test"));
    assert_eq!(lookup.referer(), Some(WAVE2GO_LANDING_URL));
    assert_eq!(projection.calls, [TICKET_BODY]);
    assert_eq!(projection.date_calls, ["July 30, 2026"]);
    assert_eq!(ticket.description, "Seattle / Bainbridge Multi-Ride");
    assert_eq!(ticket.expiration_date, Some(1_806_038_400_000.0));
    assert_eq!(ticket.id, "1234567890");
    assert_eq!(ticket.name, "Adult Multi-Ride Pass");
    assert_eq!(ticket.plu, "ABC123");
    assert_eq!(ticket.price, "$45.00");
    assert_eq!(ticket.status, "Valid");
    assert_eq!(ticket.uses_remaining, 10.0);
    assert_eq!(ticket.source_updated_at, None);
}

/// Prove multi-header extraction, same-identity reuse, and changed-identity isolation.
#[test]
fn cookie_session_matches_source_identity_rules() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(
        200,
        "HTTP/2 200\nSet-Cookie: first=1; Path=/\nset-cookie:\tsecond=2; Secure\n",
        "ok",
    );
    fixtures.response(200, "", TICKET_BODY);
    fixtures.response(200, "", TICKET_BODY);
    fixtures.response(200, "set-cookie: changed=3; Path=/\n", "ok");
    fixtures.response(200, "", TICKET_BODY);
    let mut projection = Projection::default();
    projection.missing();
    projection.missing();
    projection.missing();

    assert!(matches!(
        provider.fetch_ticket("one", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert!(matches!(
        provider.fetch_ticket("two", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert_eq!(fixtures.requests[2].cookie(), Some("first=1; second=2"));
    assert!(matches!(
        provider.fetch_ticket("three", "FerryFYI/1.0", &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert_eq!(fixtures.requests[3].kind(), WsfTicketRequestKind::Landing);
    assert_eq!(fixtures.requests[4].cookie(), Some("changed=3"));
}

/// Prove one stale-cookie refresh and no second retry after the refreshed result.
#[test]
fn stale_cookie_refresh_is_bounded_to_one_retry() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(200, "set-cookie: session=old; Path=/\n", "ok");
    fixtures.response(403, "", "blocked");
    fixtures.response(200, "set-cookie: session=new; Path=/\n", "ok");
    fixtures.response(401, "", "still blocked");
    let mut projection = Projection::default();

    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("second status is terminal");

    assert_eq!(fixtures.requests.len(), 4);
    assert_eq!(fixtures.requests[1].cookie(), Some("session=old"));
    assert_eq!(fixtures.requests[3].cookie(), Some("session=new"));
    assert_eq!(
        unavailable_parts(error),
        (LOOKUP_ERROR.to_owned(), Some(401.0))
    );
    assert!(projection.calls.is_empty());
}

/// Prove landing status, missing cookie, and fixture refusal preserve exact categories.
#[test]
fn landing_and_transport_failures_are_exact() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(503, "", "unavailable");
    let mut projection = Projection::default();
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("landing failure");
    assert_eq!(
        unavailable_parts(error),
        (LANDING_ERROR.to_owned(), Some(503.0))
    );

    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(200, "HTTP/2 200\r\n\r\n", "ok");
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("missing cookie");
    assert_eq!(
        unavailable_parts(error),
        (LANDING_COOKIE_ERROR.to_owned(), None)
    );

    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.failure();
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("fixture refusal");
    assert_eq!(unavailable_parts(error), (TRANSPORT_ERROR.to_owned(), None));
}

/// Prove challenge content is a terminal refusal with no projection or identity fallback.
#[test]
fn anti_bot_challenge_fails_closed() {
    // only successful ticket documents use the source challenge classification
    for status in [200, 204] {
        let mut provider = WsfTicketProvider::new();
        let mut fixtures = Fixtures::default();
        fixtures.response(200, "set-cookie: session=test; Path=/\n", "ok");
        fixtures.response(status, "", "<title>jUsT A MoMeNt...</title>");
        let mut projection = Projection::default();
        let error = provider
            .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
            .expect_err("challenge refusal");
        assert_eq!(fixtures.requests.len(), 2);
        assert_eq!(
            unavailable_parts(error),
            (CHALLENGE_ERROR.to_owned(), Some(f64::from(status)))
        );
        assert!(projection.calls.is_empty());
    }
    // an unauthorized challenge first refreshes the stale session exactly once
    for status in [401, 403] {
        let mut provider = WsfTicketProvider::new();
        let mut fixtures = Fixtures::default();
        fixtures.response(200, "set-cookie: session=old; Path=/\n", "ok");
        fixtures.response(status, "", "<title>Just a moment</title>");
        fixtures.response(200, "set-cookie: session=new; Path=/\n", "ok");
        fixtures.response(200, "", "<title>Just a moment</title>");
        let mut projection = Projection::default();
        let error = provider
            .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
            .expect_err("refreshed challenge refusal");
        assert_eq!(fixtures.requests.len(), 4);
        assert_eq!(fixtures.requests[1].cookie(), Some("session=old"));
        assert_eq!(fixtures.requests[3].cookie(), Some("session=new"));
        assert_eq!(
            unavailable_parts(error),
            (CHALLENGE_ERROR.to_owned(), Some(200.0))
        );
        assert!(projection.calls.is_empty());
    }
    // a non-success ticket response keeps its status error even when its body is a challenge
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(200, "set-cookie: session=test; Path=/\n", "ok");
    fixtures.response(503, "", "<title>Just a moment</title>");
    let mut projection = Projection::default();
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("ticket status refusal");
    assert_eq!(fixtures.requests.len(), 2);
    assert_eq!(
        unavailable_parts(error),
        (LOOKUP_ERROR.to_owned(), Some(503.0))
    );
    assert!(projection.calls.is_empty());

    // landing pages are classified before the source reaches ticket challenge inspection
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    fixtures.response(403, "", "<title>Just a moment</title>");
    let mut projection = Projection::default();
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("landing challenge refusal");
    assert_eq!(fixtures.requests.len(), 1);
    assert_eq!(
        unavailable_parts(error),
        (LANDING_ERROR.to_owned(), Some(403.0))
    );
}

/// Prove missing and empty fixed-selector results are both absent tickets.
#[test]
fn missing_or_empty_lookup_is_null() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    fixtures.response(200, "", TICKET_BODY);
    let mut projection = Projection::default();
    projection.missing();
    projection.present(Vec::new());

    assert!(matches!(
        provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert!(matches!(
        provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
}

/// Prove later duplicates win while sparse metadata and empty numbers retain source behavior.
#[test]
fn duplicate_and_sparse_projection_matches_source() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    let mut projection = Projection::default();
    projection.present(vec![
        span("VisualId", "old"),
        span("Ignored", "ignored"),
        WsfTicketSpan {
            data_text: None,
            text_content: "ignored".to_owned(),
        },
        span("VisualId", "1234567890"),
        span("ExpirationDate", ""),
        span("Status", "Valid"),
        span("TotalRemainingUses", ""),
    ]);

    let ticket =
        successful(provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection))
            .expect("sparse ticket");

    assert_eq!(ticket.id, "1234567890");
    assert_eq!(ticket.description, "");
    assert_eq!(ticket.expiration_date, None);
    assert_eq!(ticket.name, "");
    assert_eq!(ticket.plu, "");
    assert_eq!(ticket.price, "");
    assert_eq!(ticket.status, "Valid");
    assert_eq!(ticket.uses_remaining.to_bits(), 0.0_f64.to_bits());
    assert!(projection.date_calls.is_empty());
}

/// Prove missing required fields and every nonfinite derived value fail closed.
#[test]
fn incomplete_and_nonfinite_tickets_are_null() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    fixtures.response(200, "", TICKET_BODY);
    fixtures.response(200, "", TICKET_BODY);
    let mut projection = Projection::default();
    projection.present(vec![span("VisualId", "123")]);
    projection.present(vec![
        span("VisualId", "123"),
        span("Status", "Valid"),
        span("TotalRemainingUses", "Infinity"),
    ]);
    projection.present(vec![
        span("VisualId", "123"),
        span("Status", "Valid"),
        span("TotalRemainingUses", "1"),
        span("ExpirationDate", "not a date"),
    ]);
    projection.dates.push_back(Ok(f64::NAN));

    assert!(matches!(
        provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert!(matches!(
        provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
    assert!(matches!(
        provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection),
        Ok(None)
    ));
}

/// Prove source JavaScript number coercion keeps exact whitespace and radix behavior.
#[test]
fn uses_remaining_uses_exact_javascript_number_coercion() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    let mut projection = Projection::default();
    projection.present(vec![
        span("VisualId", "123"),
        span("Status", "Valid"),
        span("TotalRemainingUses", "\u{feff}\u{a0}0x10\u{3000}"),
    ]);

    let ticket =
        successful(provider.fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection))
            .expect("complete ticket");

    assert_eq!(ticket.uses_remaining, 16.0);
}

/// Prove projection implementation failures remain private non-upstream failures.
#[test]
fn projection_failure_is_other() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    successful_responses(&mut fixtures);
    let mut projection = Projection::default();
    projection.spans.push_back(Err("fixture projection"));

    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("projection failure");

    assert!(matches!(error, TicketProviderFailure::Other));
}

/// Prove oversized request identity and cookie state fail before unbounded retention.
#[test]
fn request_and_session_state_are_bounded() {
    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    let mut projection = Projection::default();
    let oversized_id = "x".repeat(WAVE2GO_MAX_LOOKUP_ID_BYTES + 1);
    let error = provider
        .fetch_ticket(&oversized_id, USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("oversized lookup id");
    assert!(matches!(error, TicketProviderFailure::Other));
    assert!(fixtures.requests.is_empty());

    let mut provider = WsfTicketProvider::new();
    let mut fixtures = Fixtures::default();
    let oversized_cookie = format!(
        "set-cookie: session={}",
        "x".repeat(WAVE2GO_MAX_COOKIE_BYTES)
    );
    fixtures.response(200, &oversized_cookie, "ok");
    let error = provider
        .fetch_ticket("123", USER_AGENT, &mut fixtures, &mut projection)
        .expect_err("oversized cookie");
    assert!(matches!(error, TicketProviderFailure::Other));
    assert_eq!(fixtures.requests.len(), 1);
}

/// Prove exact source literals and mocked behavioral anchors remain current.
#[test]
fn metadata_matches_current_typescript_source() {
    assert!(NODE_SOURCE.contains(WAVE2GO_LANDING_URL));
    assert!(NODE_SOURCE.contains(WAVE2GO_TICKET_URL_PREFIX));
    assert!(NODE_SOURCE.contains("const CURL_TIMEOUT_SECONDS = \"20\""));
    assert!(
        NODE_SOURCE.contains("Just a moment|challenges\\.cloudflare\\.com|cf-browser-verification")
    );
    assert!(NODE_SOURCE.contains("TotalRemainingUses = \"usesRemaining\""));
    assert!(NODE_SOURCE.contains("DateTime.fromFormat(ticket.expirationDate, \"LLLL d, yyyy\")"));
    assert!(NODE_TEST_SOURCE.contains("refreshes stale Wave2Go cookies once"));
    assert!(NODE_TEST_SOURCE.contains("reports Cloudflare ticket pages as unavailable"));
}
