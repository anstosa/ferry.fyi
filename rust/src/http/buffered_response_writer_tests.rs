use super::*;
use crate::http::{
    buffered_response::{BufferedResponse, plan_buffered},
    cache::CachePolicy,
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
};
use BufferedHeaderName as Name;
use BufferedHeaderValue as Value;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Event {
    Status(u16),
    Set(Name, String),
    Append(Name, String),
    Vary(String),
    Remove(Name),
    End(Option<Vec<u8>>),
    File(u8, u64, u64),
}

#[derive(Default)]
pub(crate) struct Sink {
    pub(crate) events: Vec<Event>,
    fail_append: bool,
}

/// separate staged production security from a selected owner's later output
pub(crate) fn production_security_suffix(events: &[Event], hsts: bool) -> &[Event] {
    let mut expected = vec![
        Event::Set(
            Name::PermissionsPolicy,
            "camera=(self), geolocation=(self), microphone=()".into(),
        ),
        Event::Set(
            Name::ReferrerPolicy,
            "strict-origin-when-cross-origin".into(),
        ),
        Event::Set(Name::XContentTypeOptions, "nosniff".into()),
        Event::Set(Name::ContentSecurityPolicy, "frame-ancestors 'none'".into()),
        Event::Set(Name::XFrameOptions, "DENY".into()),
    ];
    // hsts exists only for the sealed production https transport
    if hsts {
        expected.push(Event::Set(
            Name::StrictTransportSecurity,
            "max-age=15552000".into(),
        ));
    }
    assert!(events.len() >= expected.len());
    assert_eq!(&events[..expected.len()], expected);
    &events[expected.len()..]
}

/// Render typed fixture values only for event comparison, not transport output.
fn value_text(value: Value<'_>) -> String {
    match value {
        Value::Text(text) => text.into(),
        Value::Length(n) => n.to_string(),
        Value::FileLength(n) => n.to_string(),
        Value::Seconds(n) => n.to_string(),
    }
}

impl BufferedResponseSink for Sink {
    type Error = ();
    /// Observe the selected final status.
    fn status(&mut self, status: u16) -> Result<(), ()> {
        self.events.push(Event::Status(status));
        Ok(())
    }
    /// Observe ordered field replacement.
    fn set(&mut self, name: Name, value: Value<'_>) -> Result<(), ()> {
        self.events.push(Event::Set(name, value_text(value)));
        Ok(())
    }
    /// Observe ordered field append, with an inert output failure when requested.
    fn append(&mut self, name: Name, value: Value<'_>) -> Result<(), ()> {
        self.events.push(Event::Append(name, value_text(value)));
        if self.fail_append { Err(()) } else { Ok(()) }
    }
    /// Observe existing Vary token append ownership.
    fn vary(&mut self, tokens: &str) -> Result<(), ()> {
        self.events.push(Event::Vary(tokens.into()));
        Ok(())
    }
    /// Observe sender entity-field removal.
    fn remove(&mut self, name: Name) -> Result<(), ()> {
        self.events.push(Event::Remove(name));
        Ok(())
    }
    /// Observe the one selected body transmission.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), ()> {
        self.events.push(Event::End(body.map(<[u8]>::to_vec)));
        Ok(())
    }
}

/// Build one actual buffered sender plan from an inert representation.
fn plan<'a>(method: &'a str, freshness: Freshness<'a>) -> BufferedPlan<'static, 'a> {
    plan_buffered(
        BufferedResponse {
            method,
            status: 200,
            body: Some(b"fixture"),
            entity: ResponseEntity::default(),
            freshness,
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    )
}

/// Use the reviewed outer and route-owned response fields.
fn headers<'a>(rates: &'a [&'a Draft8Headers]) -> BufferedResponseHeaders<'a> {
    BufferedResponseHeaders {
        cache: CachePolicy::Live.headers(),
        allow_origin: Some("https://ferry.fyi"),
        strict_transport_security: Some("max-age=15552000"),
        vary_append: &["Origin", "Accept-Encoding"],
        rate: rates,
        nested_rate: &[],
        retry_after: None,
        www_authenticate: None,
        robots: None,
        content_disposition: None,
        content_type: Some("application/json; charset=utf-8"),
        x_content_type_options: None,
        additional: &[],
    }
}

/// Emit one GET with exact body and ordered independent limiter metadata.
#[test]
fn write_get_retains_nested_rate_and_vary_order() {
    let one = Draft8Headers {
        rate_limit: "outer".into(),
        policy: "outer-policy".into(),
        retry_after: None,
    };
    let two = Draft8Headers {
        rate_limit: "inner".into(),
        policy: "inner-policy".into(),
        retry_after: Some(60),
    };
    let mut sink = Sink::default();
    write_buffered_response(
        &mut sink,
        headers(&[&one, &two]),
        plan("GET", Freshness::default()),
    )
    .unwrap();
    let related: Vec<_> = sink
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                Event::Vary(_) | Event::Append(_, _) | Event::Set(Name::RetryAfter, _)
            )
        })
        .collect();
    assert_eq!(
        related,
        [
            &Event::Vary("Origin".into()),
            &Event::Vary("Accept-Encoding".into()),
            &Event::Append(Name::RateLimit, "outer".into()),
            &Event::Append(Name::RateLimitPolicy, "outer-policy".into()),
            &Event::Append(Name::RateLimit, "inner".into()),
            &Event::Append(Name::RateLimitPolicy, "inner-policy".into()),
            &Event::Set(Name::RetryAfter, "60".into())
        ]
    );
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentLength, "7".into()))
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(b"fixture".to_vec())))
    );
}

/// HEAD and revalidation retain the real sender's length and entity decisions.
#[test]
fn write_head_and_not_modified_follow_sender_plan() {
    let mut head = Sink::default();
    write_buffered_response(&mut head, headers(&[]), plan("HEAD", Freshness::default())).unwrap();
    assert!(
        head.events
            .contains(&Event::Set(Name::ContentLength, "7".into()))
    );
    assert_eq!(head.events.last(), Some(&Event::End(None)));
    let mut cached = Sink::default();
    write_buffered_response(
        &mut cached,
        headers(&[]),
        plan(
            "GET",
            Freshness {
                if_none_match: Some("*"),
                ..Default::default()
            },
        ),
    )
    .unwrap();
    assert_eq!(cached.events.first(), Some(&Event::Status(304)));
    assert!(cached.events.contains(&Event::Remove(Name::ContentLength)));
    assert!(cached.events.contains(&Event::Remove(Name::ContentType)));
    assert!(
        cached
            .events
            .contains(&Event::Remove(Name::TransferEncoding))
    );
    assert_eq!(cached.events.last(), Some(&Event::End(None)));
}

/// An output failure ends the current attempt before writing any body.
#[test]
fn output_failure_never_replays_or_ends() {
    let rate = Draft8Headers {
        rate_limit: "fixture".into(),
        policy: "fixture-policy".into(),
        retry_after: None,
    };
    let mut sink = Sink {
        fail_append: true,
        ..Default::default()
    };
    assert!(
        write_buffered_response(
            &mut sink,
            headers(&[&rate]),
            plan("GET", Freshness::default())
        )
        .is_err()
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::Append(Name::RateLimit, "fixture".into()))
    );
}

/// Nested route rates append after ordinary limits and a route delay retains final precedence.
#[test]
fn nested_rates_and_route_retry_preserve_observation_order() {
    let outer = Draft8Headers {
        rate_limit: "outer".into(),
        policy: "outer-policy".into(),
        retry_after: None,
    };
    let nested = [Draft8Headers {
        rate_limit: "nested".into(),
        policy: "nested-policy".into(),
        retry_after: Some(30),
    }];
    let outer_rates = [&outer];
    let mut fields = headers(&outer_rates);
    fields.nested_rate = &nested;
    fields.retry_after = Some(90);
    fields.x_content_type_options = Some("nosniff");
    let mut sink = Sink::default();
    write_buffered_response(&mut sink, fields, plan("GET", Freshness::default())).unwrap();
    let related: Vec<_> = sink
        .events
        .iter()
        .filter(|event| matches!(event, Event::Append(_, _) | Event::Set(Name::RetryAfter, _)))
        .collect();
    assert_eq!(
        related,
        [
            &Event::Append(Name::RateLimit, "outer".into()),
            &Event::Append(Name::RateLimitPolicy, "outer-policy".into()),
            &Event::Append(Name::RateLimit, "nested".into()),
            &Event::Append(Name::RateLimitPolicy, "nested-policy".into()),
            &Event::Set(Name::RetryAfter, "30".into()),
            &Event::Set(Name::RetryAfter, "90".into())
        ]
    );
    assert!(
        sink.events
            .contains(&Event::Set(Name::XContentTypeOptions, "nosniff".into()))
    );
}
