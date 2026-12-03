use super::*;
use crate::http::{
    buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue},
    cache::CachePolicy,
    static_policy_documents::PublishedPolicyFile,
};

#[derive(Debug, Eq, PartialEq)]
enum Event {
    Status(u16),
    Set(Name, String),
    Append(Name, String),
    Vary(String),
    Remove(Name),
    End(Option<Vec<u8>>),
}

#[derive(Default)]
struct Sink {
    events: Vec<Event>,
}

/// render one typed fixture value only for inert event comparison.
fn value_text(value: BufferedHeaderValue<'_>) -> String {
    match value {
        BufferedHeaderValue::Text(value) => value.into(),
        BufferedHeaderValue::Length(value) => value.to_string(),
        BufferedHeaderValue::FileLength(value) => value.to_string(),
        BufferedHeaderValue::Seconds(value) => value.to_string(),
    }
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// observe the finalized status without emitting transport bytes.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.events.push(Event::Status(status));
        Ok(())
    }

    /// observe one typed field replacement.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.events.push(Event::Set(name, value_text(value)));
        Ok(())
    }

    /// observe one typed field append.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.events.push(Event::Append(name, value_text(value)));
        Ok(())
    }

    /// observe retained vary composition.
    fn vary(&mut self, value: &str) -> Result<(), Self::Error> {
        self.events.push(Event::Vary(value.into()));
        Ok(())
    }

    /// observe one finalized entity-field removal.
    fn remove(&mut self, name: BufferedHeaderName) -> Result<(), Self::Error> {
        self.events.push(Event::Remove(name));
        Ok(())
    }

    /// observe the single terminal body decision.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.events.push(Event::End(body.map(<[u8]>::to_vec)));
        Ok(())
    }
}

/// construct one independent static quota without invoking a limiter.
fn quota(blocked: bool) -> StaticPolicyQuota {
    StaticPolicyQuota {
        rate_limit: Some("limit=600, remaining=599, reset=60".into()),
        rate_limit_policy: Some("600;w=60;partition=fixture".into()),
        retry_after_secs: blocked.then_some(60),
        blocked,
    }
}

/// quota projection retains optional fields separately and borrows their storage.
#[test]
fn quota_projection_is_borrowed_and_separate() {
    let quota = quota(true);
    let projected = static_quota_headers(&quota);
    assert_eq!(projected.rate_limit, quota.rate_limit.as_deref());
    assert_eq!(
        projected.rate_limit_policy,
        quota.rate_limit_policy.as_deref()
    );
    assert_eq!(projected.retry_after_secs, Some(60));
}

/// finalized policy documents preserve cache, quota, validators, length and body.
#[test]
fn policy_send_writes_existing_final_fields() {
    let outcome = StaticPolicyOutcome::<()>::Send {
        status: 200,
        cache: CachePolicy::Discovery.headers(),
        quota: quota(false),
        content_type: Some("application/json; charset=utf-8"),
        etag: Some("\"fixture-tag\"".into()),
        content_length: Some(3),
        body: Some(b"{}\n".to_vec()),
    };
    let mut sink = Sink::default();
    let result = outcome.write(Some("max-age=15552000"), &mut sink).unwrap();
    assert!(matches!(result, StaticPolicyWriteOutcome::Written));
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(sink.events.contains(&Event::Set(
        Name::CacheControl,
        "public, max-age=300, s-maxage=300, stale-while-revalidate=60".into()
    )));
    assert!(sink.events.contains(&Event::Set(
        Name::StrictTransportSecurity,
        "max-age=15552000".into()
    )));
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimit,
        "limit=600, remaining=599, reset=60".into()
    )));
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimitPolicy,
        "600;w=60;partition=fixture".into()
    )));
    assert!(sink.events.contains(&Event::Set(
        Name::ContentType,
        "application/json; charset=utf-8".into()
    )));
    assert!(
        sink.events
            .contains(&Event::Set(Name::Etag, "\"fixture-tag\"".into()))
    );
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentLength, "3".into()))
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(b"{}\n".to_vec())))
    );
}

/// finalized not-modified responses remove entity fields without regenerating validators.
#[test]
fn policy_not_modified_preserves_final_suppression() {
    let outcome = StaticPolicyOutcome::<()>::Send {
        status: 304,
        cache: CachePolicy::Discovery.headers(),
        quota: StaticPolicyQuota::default(),
        content_type: None,
        etag: Some("\"fixture-tag\"".into()),
        content_length: None,
        body: None,
    };
    let mut sink = Sink::default();
    outcome.write(None, &mut sink).unwrap();
    assert!(sink.events.contains(&Event::Remove(Name::ContentLength)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentType)));
    assert!(sink.events.contains(&Event::Remove(Name::TransferEncoding)));
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}

/// policy automatic options writes exact allow, nosniff, length and body without quota.
#[test]
fn policy_options_uses_installed_automatic_reply() {
    let outcome = StaticPolicyOutcome::<()>::Options(StaticOptions {
        cache: CachePolicy::Discovery.headers(),
    });
    let mut sink = Sink::default();
    let result = outcome.write(None, &mut sink).unwrap();
    assert!(matches!(result, StaticPolicyWriteOutcome::Written));
    assert!(
        sink.events
            .contains(&Event::Set(Name::Allow, StaticOptions::ALLOW.into()))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::XContentTypeOptions,
        StaticOptions::CONTENT_TYPE_OPTIONS.into()
    )));
    assert!(sink.events.contains(&Event::Set(
        Name::ContentLength,
        StaticOptions::CONTENT_LENGTH.to_string()
    )));
    assert!(!sink.events.iter().any(|event| matches!(
        event,
        Event::Append(Name::RateLimit | Name::RateLimitPolicy, _)
    )));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(StaticOptions::ALLOW.as_bytes().to_vec())))
    );
}

/// browser automatic options reuses the exact reply with its separate browser quota.
#[test]
fn browser_options_appends_selected_browser_quota() {
    let options = StaticOptions {
        cache: CachePolicy::RouteOwned.headers(),
    };
    let mut sink = Sink::default();
    options.write(&quota(true), None, &mut sink).unwrap();
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimit,
        "limit=600, remaining=599, reset=60".into()
    )));
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimitPolicy,
        "600;w=60;partition=fixture".into()
    )));
    assert!(
        sink.events
            .contains(&Event::Set(Name::RetryAfter, "60".into()))
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(b"GET, HEAD".to_vec())))
    );
}

/// unrelated static routes remain nonterminal and leave the sink untouched.
#[test]
fn continue_does_not_write_output() {
    let outcome = StaticPolicyOutcome::<()>::Continue;
    let mut sink = Sink::default();
    let result = outcome.write(None, &mut sink).unwrap();
    assert!(matches!(result, StaticPolicyWriteOutcome::Continue));
    assert!(sink.events.is_empty());
}

/// policy failures retain failure, cache and quota ownership without output side effects.
#[test]
fn forward_returns_existing_owner_fields() {
    let outcome = StaticPolicyOutcome::<()>::Forward {
        failure: StaticPolicyFailure::Missing(PublishedPolicyFile::OpenApiRoot),
        cache: CachePolicy::Discovery.headers(),
        quota: quota(false),
    };
    let mut sink = Sink::default();
    let result = outcome.write(None, &mut sink).unwrap();
    let StaticPolicyWriteOutcome::Forward {
        failure,
        cache,
        quota,
    } = result
    else {
        panic!("static policy failure did not remain forwarded")
    };
    assert_eq!(
        failure,
        &StaticPolicyFailure::Missing(PublishedPolicyFile::OpenApiRoot)
    );
    assert_eq!(cache, CachePolicy::Discovery.headers());
    assert_eq!(
        quota.rate_limit.as_deref(),
        Some("limit=600, remaining=599, reset=60")
    );
    assert!(sink.events.is_empty());
}
