use super::*;
use crate::{
    api::tickets::{TicketLookupOutcome, complete_get_ticket},
    http::{buffered_response::ContentLengthPlan, freshness::Freshness},
};

/// return one final ordinary status fixture
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// construct one ordinary synthetic ticket
fn ticket() -> Ticket {
    Ticket {
        description: "fixture description".to_owned(),
        expiration_date: None,
        id: "fixture-ticket".to_owned(),
        name: "Fixture ticket".to_owned(),
        plu: "fixture-plu".to_owned(),
        price: "$0.00".to_owned(),
        status: "Valid".to_owned(),
        uses_remaining: 2.0,
        source_updated_at: Some(None),
    }
}

/// decode retained bytes as UTF-8
fn wire(response: &TicketReadWireResponse) -> &str {
    std::str::from_utf8(response.representation()).expect("UTF-8 ticket response")
}

/// preserve success property order omission and final freshness overwrite
#[test]
fn success_bytes_match_controller_spread_order() {
    let response = complete_get_ticket(
        TicketLookupOutcome::Completed {
            source_updated_at: 123.5,
            ticket: Some(ticket()),
        },
        status(),
    );
    let wire_response = encode_ticket_response(&response).expect("ticket wire");
    assert_eq!(wire_response.metadata().status, 200);
    assert_eq!(
        wire(&wire_response),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"description":"fixture description","id":"fixture-ticket","name":"Fixture ticket","plu":"fixture-plu","price":"$0.00","status":"Valid","usesRemaining":2,"sourceUpdatedAt":123.5}}"#
    );
}

/// preserve route and shared error wrapper order across public failures
#[test]
fn failure_bytes_retain_exact_body_shapes() {
    let missing = encode_ticket_response(&complete_get_ticket(
        TicketLookupOutcome::Completed {
            source_updated_at: 123.0,
            ticket: None,
        },
        status(),
    ))
    .expect("missing wire");
    assert_eq!(missing.metadata().status, 404);
    assert_eq!(
        wire(&missing),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_not_found"}}"#
    );

    let failed =
        encode_ticket_response(&complete_get_ticket(TicketLookupOutcome::Failed, status()))
            .expect("failed wire");
    assert_eq!(failed.metadata().status, 500);
    assert_eq!(
        wire(&failed),
        r#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

/// omit undefined upstream status while retaining present numeric status last
#[test]
fn unavailable_bytes_distinguish_absent_and_present_status() {
    let absent = encode_ticket_response(&complete_get_ticket(
        TicketLookupOutcome::Unavailable {
            message: "fixture unavailable".to_owned(),
            status: None,
        },
        status(),
    ))
    .expect("absent status wire");
    assert_eq!(
        wire(&absent),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_lookup_unavailable","message":"fixture unavailable"}}"#
    );

    let present = encode_ticket_response(&complete_get_ticket(
        TicketLookupOutcome::Unavailable {
            message: "fixture unavailable".to_owned(),
            status: Some(429.0),
        },
        status(),
    ))
    .expect("present status wire");
    assert_eq!(
        wire(&present),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"ticket_lookup_unavailable","message":"fixture unavailable","status":429}}"#
    );
}

/// retain representation metadata while suppressing only HEAD body transmission
#[test]
fn shared_buffered_sender_handles_get_and_head() {
    let response = encode_ticket_response(&complete_get_ticket(
        TicketLookupOutcome::Completed {
            source_updated_at: 123.5,
            ticket: Some(ticket()),
        },
        status(),
    ))
    .expect("ticket wire");
    let get = response.plan_read(TicketReadMethod::Get, Freshness::default());
    assert_eq!(get.status, 200);
    assert_eq!(get.body, Some(response.representation()));
    assert_eq!(
        get.content_length,
        ContentLengthPlan::Set(response.representation().len())
    );
    assert!(get.etag.is_some());

    let head = response.plan_read(TicketReadMethod::Head, Freshness::default());
    assert_eq!(head.status, 200);
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}
