//! Exercise the raw route with inert in-memory verification and persistence ports.

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

#[allow(dead_code)]
mod body_policy;
mod js_safe_integer;
mod revenue_cat_signature;
mod revenue_cat_webhook;

use body_policy::{BodyMeta, BodyProfile, BodyRefusal, ContentCoding, DeclaredLength};
use revenue_cat_signature::{VerificationError, WebhookCredentials, WebhookMac, verify_webhook};
use revenue_cat_webhook::*;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const BODY: &[u8] = b" {\"event\":{\"id\":\"event-A\"}} ";
const DIGEST: [u8; 32] = [0x78; 32];
const SANDBOX: WebhookEnvironment = WebhookEnvironment::Sandbox;

// produce transport metadata for one exact fixture representation
fn body_meta() -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: Some("unknown"),
        declared: DeclaredLength::Decimal(BODY.len() as u64),
        coding: ContentCoding::Identity,
    }
}

// construct only the fixture's borrowed authorization values
fn headers() -> WebhookHeaders<'static> {
    WebhookHeaders {
        authorization: Some("fixture authorization"),
        signature: Some("fixture signature"),
    }
}

// retain observably identical bytes across a chunk boundary
fn request() -> RawWebhook {
    let mut request = begin_webhook(SANDBOX, || true, body_meta()).unwrap();
    request.append(&BODY[..3]).unwrap();
    request.append(&BODY[3..]).unwrap();
    request
}

/// Completes a synthetic body under the selected profile and framing metadata.
fn complete_body(
    profile: BodyProfile,
    meta: BodyMeta<'_>,
    bytes: Vec<u8>,
) -> body_policy::CompletedBody {
    let body_policy::BodyAdmission::Read(mut budget) =
        body_policy::admit(profile, meta).expect("admit body proof")
    else {
        panic!("body proof must select a reader");
    };
    budget.charge(bytes.len()).expect("charge body proof");
    budget.finish_owned(bytes).expect("complete body proof")
}

/// Move one pristine raw admission into its sole framing owner.
#[test]
fn unread_representation_moves_once_into_framing() {
    let unread = begin_webhook(SANDBOX, || true, body_meta()).unwrap();
    let (pending, mut framing) = unread.into_framing().unwrap();
    assert_eq!(pending.environment(), SANDBOX);
    assert_eq!(framing.profile(), BodyProfile::RevenueCatRaw);
    assert_eq!(framing.coding(), ContentCoding::Identity);
    assert_eq!(framing.wire_length(), body_meta().declared);
    framing.charge(BODY.len()).unwrap();
    let completed = framing.finish_owned(BODY.to_vec()).unwrap();
    assert!(pending.complete(completed).is_some());
}

/// Refuse framing after bytes or a terminal budget failure were observed.
#[test]
fn consumed_or_failed_representation_cannot_start_framing() {
    let mut partial = begin_webhook(SANDBOX, || true, body_meta()).unwrap();
    partial.append(&BODY[..3]).unwrap();
    assert!(partial.into_framing().is_none());

    let mut failed = begin_webhook(
        SANDBOX,
        || true,
        BodyMeta {
            declared: DeclaredLength::Absent,
            ..body_meta()
        },
    )
    .unwrap();
    let oversized = vec![0; BodyProfile::RevenueCatRaw.limit() + 1];
    assert_eq!(
        failed.append(&oversized),
        Err(WebhookRejection::EarlyParser(BodyRefusal::PayloadTooLarge))
    );
    assert!(failed.into_framing().is_none());
}

/// Refuse a completed proof from another profile, codec, or declaration.
#[test]
fn pending_route_rejects_mismatched_completed_proofs() {
    let (wrong_profile, _) = begin_webhook(SANDBOX, || true, body_meta())
        .unwrap()
        .into_framing()
        .unwrap();
    let profile_proof = complete_body(
        BodyProfile::CommonJson,
        BodyMeta {
            charset: None,
            ..body_meta()
        },
        BODY.to_vec(),
    );
    assert!(wrong_profile.complete(profile_proof).is_none());

    let (wrong_coding, _) = begin_webhook(SANDBOX, || true, body_meta())
        .unwrap()
        .into_framing()
        .unwrap();
    let coding_proof = complete_body(
        BodyProfile::RevenueCatRaw,
        BodyMeta {
            coding: ContentCoding::Gzip,
            ..body_meta()
        },
        BODY.to_vec(),
    );
    assert!(wrong_coding.complete(coding_proof).is_none());

    let compressed_meta = BodyMeta {
        declared: DeclaredLength::Decimal(37),
        coding: ContentCoding::Gzip,
        ..body_meta()
    };
    let (wrong_declaration, _) = begin_webhook(SANDBOX, || true, compressed_meta)
        .unwrap()
        .into_framing()
        .unwrap();
    let declaration_proof = complete_body(
        BodyProfile::RevenueCatRaw,
        BodyMeta {
            declared: DeclaredLength::Decimal(38),
            ..compressed_meta
        },
        BODY.to_vec(),
    );
    assert!(wrong_declaration.complete(declaration_proof).is_none());
}

/// Reject an owned vector whose length differs from the sole charged budget.
#[test]
fn completed_proof_rejects_an_owned_count_mismatch() {
    let (_, mut budget) = begin_webhook(
        SANDBOX,
        || true,
        BodyMeta {
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Gzip,
            ..body_meta()
        },
    )
    .unwrap()
    .into_framing()
    .unwrap();
    budget.charge(BODY.len()).unwrap();
    assert!(matches!(
        budget.finish_owned(BODY[..BODY.len() - 1].to_vec()),
        Err(BodyRefusal::LengthMismatch)
    ));
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Scenario {
    Success,
    Duplicate,
    InvalidSignature,
    ConfigFailure,
    InvalidEnvelope,
    ParseFailure,
    WrongEnvironment,
    CommitFailure,
    AcknowledgeFailure,
}

struct Effects {
    scenario: Scenario,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Effects {
    // make a fixture with a trace independent of the async caller borrow
    fn new(scenario: Scenario) -> Self {
        Self {
            scenario,
            trace: Arc::default(),
        }
    }

    // record only effect names and acknowledgement class
    fn step(&self, name: &'static str) {
        self.trace.lock().unwrap().push(name);
    }
}

impl WebhookEffects for Effects {
    type DurableId = &'static str;
    type Error = &'static str;

    // observe both raw inputs and the selected sandbox binding
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::Error> {
        self.step("verify");
        assert_eq!(environment, SANDBOX);
        assert_eq!(headers.authorization, Some("fixture authorization"));
        assert_eq!(headers.signature, Some("fixture signature"));
        assert_eq!(body, BODY);
        match self.scenario {
            Scenario::ConfigFailure => Err("config"),
            Scenario::InvalidSignature => Ok(false),
            _ => Ok(true),
        }
    }

    // normalize only after successful verification
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> Result<Option<WebhookEnvelope>, Self::Error> {
        self.step("parse");
        assert_eq!(environment, SANDBOX);
        assert_eq!(body, BODY);
        // represent malformed json and route-environment disagreement separately
        if self.scenario == Scenario::InvalidEnvelope {
            return Ok(None);
        }
        // decoded scalar coercion rejection is not an invalid-event response
        if self.scenario == Scenario::ParseFailure {
            return Err("scalar coercion");
        }
        let environment = if self.scenario == Scenario::WrongEnvironment {
            WebhookEnvironment::Production
        } else {
            environment
        };
        Ok(Some(WebhookEnvelope {
            app_id: None,
            app_user_ids: Vec::new(),
            environment,
            event_id: "event-A".into(),
            event_timestamp_ms: 123,
            event_type: "TEST".into(),
        }))
    }

    // hash the representation, not the privacy-minimal envelope
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        self.step("hash");
        assert_eq!(body, BODY);
        DIGEST
    }

    // simulate one suspended persistence call before commit or rejection
    fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> impl Future<Output = Result<PersistedWebhook<Self::DurableId>, Self::Error>> + Send {
        self.step("begin-ingest");
        assert_eq!(envelope.app_id, None);
        assert!(envelope.app_user_ids.is_empty());
        assert_eq!(envelope.environment, SANDBOX);
        assert_eq!(envelope.event_id, "event-A");
        assert_eq!(envelope.event_timestamp_ms, 123);
        assert_eq!(envelope.event_type, "TEST");
        assert_eq!(digest, DIGEST);
        let scenario = self.scenario;
        let mut pending = true;
        let trace = Arc::clone(&self.trace);
        // the first poll must not acknowledge an unfinished commit
        poll_fn(move |context| {
            if std::mem::take(&mut pending) {
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            trace.lock().unwrap().push("finish-ingest");
            // forbid acknowledgement when persistence rejects
            if scenario == Scenario::CommitFailure {
                return Poll::Ready(Err("commit"));
            }
            Poll::Ready(Ok(PersistedWebhook {
                event_id: "durable-row",
                duplicate: scenario == Scenario::Duplicate,
            }))
        })
    }

    // record acknowledgement after persistence, including duplicates
    fn acknowledge(&mut self, duplicate: bool) -> Result<(), Self::Error> {
        self.step(if duplicate { "duplicate" } else { "ack" });
        // a synchronous send failure leaves follow-up to durable recovery
        if self.scenario == Scenario::AcknowledgeFailure {
            return Err("response");
        }
        Ok(())
    }

    // schedule the committed durable id rather than retaining request data
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, id: &'static str) {
        assert_eq!(id, "durable-row");
        assert_eq!(environment, SANDBOX);
        self.step("defer");
    }
}

// prove streamed fallback and framed completion preserve the effect contract
#[test]
fn direct_and_completed_dispatch_have_identical_effects() {
    let mut direct_effects = Effects::new(Scenario::Success);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut direct = pin!(dispatch_webhook(request(), headers(), &mut direct_effects));
        assert!(direct.as_mut().poll(&mut context).is_pending());
        assert_eq!(direct.as_mut().poll(&mut context), Poll::Ready(Ok(())));
    }

    let (pending, mut budget) = begin_webhook(SANDBOX, || true, body_meta())
        .unwrap()
        .into_framing()
        .unwrap();
    budget.charge(BODY.len()).unwrap();
    let completed = pending
        .complete(budget.finish_owned(BODY.to_vec()).unwrap())
        .unwrap();
    let mut completed_effects = Effects::new(Scenario::Success);
    {
        let mut framed = pin!(completed.dispatch(headers(), &mut completed_effects));
        assert!(framed.as_mut().poll(&mut context).is_pending());
        assert_eq!(framed.as_mut().poll(&mut context), Poll::Ready(Ok(())));
    }

    assert_eq!(
        direct_effects.trace.lock().unwrap().as_slice(),
        completed_effects.trace.lock().unwrap().as_slice()
    );
}

// recognize real mounted paths without matching JSON API or prototype aliases
#[test]
fn binds_environment_only_for_registered_posts() {
    assert_eq!(
        webhook_environment("POST", "/API/SUPPORTER/revenuecat/WEBHOOK/sandbox/?x=0"),
        Some(SANDBOX)
    );
    assert_eq!(
        webhook_environment("POST", "/api/supporter/revenuecat/webhook/production"),
        Some(WebhookEnvironment::Production)
    );
    // distinguish route misses from raw parser rejections
    for target in [
        "/api/supporter/revenuecat/webhook",
        "/api/supporter/revenuecat/webhook//sandbox",
        "/api/supporter/revenuecat/webhook/sandbox//",
        "/api/supporter/revenuecat/webhook/%73andbox",
    ] {
        assert_eq!(webhook_environment("POST", target), None);
    }
    assert_eq!(
        webhook_environment("GET", "/api/supporter/revenuecat/webhook/production"),
        None
    );
}

// refuse rate-limited and unselected input without observing request bytes
#[test]
fn limiter_precedes_raw_selection_and_size() {
    let limit = BodyProfile::RevenueCatRaw.limit();
    let oversized = BodyMeta {
        declared: DeclaredLength::Decimal((limit + 1) as u64),
        ..body_meta()
    };
    assert!(matches!(
        begin_webhook(SANDBOX, || false, oversized),
        Err(WebhookRejection::RateLimited)
    ));
    assert!(matches!(
        begin_webhook(SANDBOX, || true, oversized),
        Err(WebhookRejection::EarlyParser(BodyRefusal::PayloadTooLarge))
    ));
    assert!(matches!(
        begin_webhook(
            SANDBOX,
            || true,
            BodyMeta {
                application_json: false,
                ..oversized
            }
        ),
        Err(WebhookRejection::InvalidBody)
    ));
    assert_eq!(
        WebhookRejection::InvalidBody.raw_response(),
        Some((400, "invalid_body"))
    );
    assert_eq!(
        WebhookRejection::RateLimited.raw_response(),
        Some((429, "rate_limited"))
    );
}

// charge compressed representations and reject partial identity before verification
#[test]
fn body_errors_never_start_verification() {
    let mut context = Context::from_waker(Waker::noop());
    let mut effects = Effects::new(Scenario::Success);
    let empty = begin_webhook(SANDBOX, || true, body_meta()).unwrap();
    assert_eq!(
        pin!(dispatch_webhook(empty, headers(), &mut effects)).poll(&mut context),
        Poll::Ready(Err(WebhookDispatchError::Rejected(
            WebhookRejection::EarlyParser(BodyRefusal::LengthMismatch,)
        )))
    );
    let mut compressed = begin_webhook(
        SANDBOX,
        || true,
        BodyMeta {
            declared: DeclaredLength::Decimal(37),
            coding: ContentCoding::Gzip,
            ..body_meta()
        },
    )
    .unwrap();
    assert_eq!(compressed.coding(), ContentCoding::Gzip);
    compressed
        .append(&vec![0; BodyProfile::RevenueCatRaw.limit()])
        .unwrap();
    assert_eq!(
        compressed.append(b"x"),
        Err(WebhookRejection::EarlyParser(BodyRefusal::PayloadTooLarge))
    );
    assert_eq!(
        pin!(dispatch_webhook(compressed, headers(), &mut effects)).poll(&mut context),
        Poll::Ready(Err(WebhookDispatchError::Rejected(
            WebhookRejection::EarlyParser(BodyRefusal::PayloadTooLarge,)
        )))
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}

// all authorization and parse refusals close before hash or storage
#[test]
fn verification_and_parse_rejections_are_separate() {
    use WebhookDispatchError::{Parse, Rejected, Verification};
    let scenarios = [
        (Scenario::ConfigFailure, Verification("config"), false),
        (
            Scenario::InvalidSignature,
            Rejected(WebhookRejection::InvalidSignature),
            false,
        ),
        (
            Scenario::InvalidEnvelope,
            Rejected(WebhookRejection::InvalidEvent),
            true,
        ),
        (Scenario::ParseFailure, Parse("scalar coercion"), true),
        (
            Scenario::WrongEnvironment,
            Rejected(WebhookRejection::InvalidEvent),
            true,
        ),
    ];
    let mut context = Context::from_waker(Waker::noop());
    // exercise each typed response/error continuation with no effect past parse
    for (scenario, rejection, parsed) in scenarios {
        let mut effects = Effects::new(scenario);
        assert_eq!(
            pin!(dispatch_webhook(request(), headers(), &mut effects)).poll(&mut context),
            Poll::Ready(Err(rejection))
        );
        let trace = effects.trace.lock().unwrap();
        assert_eq!(
            trace.as_slice(),
            if parsed {
                &["verify", "parse"][..]
            } else {
                &["verify"]
            }
        );
    }
}

// pending or failed persistence cannot acknowledge or defer a durable event
#[test]
fn commit_precedes_acknowledgement_and_deferred_reconciliation() {
    let mut context = Context::from_waker(Waker::noop());
    // cover both successful response values and the error adapter continuation
    for scenario in [
        Scenario::Success,
        Scenario::Duplicate,
        Scenario::CommitFailure,
        Scenario::AcknowledgeFailure,
    ] {
        let mut effects = Effects::new(scenario);
        let trace = Arc::clone(&effects.trace);
        let mut work = pin!(dispatch_webhook(request(), headers(), &mut effects));
        assert!(work.as_mut().poll(&mut context).is_pending());
        assert_eq!(
            trace.lock().unwrap().as_slice(),
            ["verify", "parse", "hash", "begin-ingest"]
        );
        let result = work.as_mut().poll(&mut context);
        let trace = trace.lock().unwrap();
        assert_eq!(trace[4], "finish-ingest");
        // committed duplicates are also acknowledged and reconciled
        if scenario == Scenario::CommitFailure {
            assert_eq!(
                result,
                Poll::Ready(Err(WebhookDispatchError::Ingest("commit")))
            );
            assert_eq!(trace.len(), 5);
        } else if scenario == Scenario::AcknowledgeFailure {
            assert_eq!(
                result,
                Poll::Ready(Err(WebhookDispatchError::Acknowledge("response")))
            );
            assert_eq!(&trace[5..], ["ack"]);
        } else {
            assert_eq!(result, Poll::Ready(Ok(())));
            let ack = if scenario == Scenario::Duplicate {
                "duplicate"
            } else {
                "ack"
            };
            assert_eq!(&trace[5..], [ack, "defer"]);
        }
    }
}

struct SignatureFixture {
    prefix: String,
    authorization_compared: std::cell::Cell<bool>,
}

impl WebhookMac for SignatureFixture {
    // observe the authorization projection without claiming native cryptography
    fn authorization_matches(&self, provided: &[u8], configured: &[u8]) -> bool {
        self.authorization_compared.set(true);
        provided == configured
    }

    // accept only the same exact signing input and normalized fixture tag
    fn hmac_matches(&self, key: &[u8], prefix: &[u8], body: &[u8], tag: &[u8; 32]) -> bool {
        key == b"local signature fixture"
            && prefix == self.prefix.as_bytes()
            && body == BODY
            && tag == &[0xab; 32]
    }
}

// replay the current Node signature vectors with a bounded test-only MAC port
#[test]
fn matches_signature_policy_observations() {
    let exact = BODY;
    let changed = [BODY, b"\n"].concat();
    // honor the last field and protect the original bytes across every vector
    for line in include_str!("revenue_cat_signature_cases.tsv").lines() {
        let [case, now, signed_at, header, auth, body_mode, expected]: [&str; 7] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let signature = header
            .replace("TAG", &"ab".repeat(32))
            .replace("UP", &"AB".repeat(32));
        let authorization = match auth {
            "valid" => Some("fixture authorization"),
            "none" => None,
            "wrong" => Some("Fixture authorization"),
            _ => panic!("unknown auth fixture"),
        };
        let mac = SignatureFixture {
            prefix: format!("{signed_at}."),
            authorization_compared: false.into(),
        };
        let body = if body_mode == "exact" {
            exact
        } else {
            &changed
        };
        let test_credentials = WebhookCredentials {
            authorization: " fixture authorization ",
            hmac_key: " local signature fixture ",
        };
        assert_eq!(
            verify_webhook(
                test_credentials,
                WebhookHeaders {
                    authorization,
                    signature: Some(&signature)
                },
                body,
                now.parse().unwrap(),
                &mac,
            ),
            Ok(expected == "yes"),
            "{case}"
        );
        assert_eq!(mac.authorization_compared.get(), auth != "none", "{case}");
    }
}

// report absent configuration before comparing any request header bytes
#[test]
fn requires_both_trimmed_credential_values() {
    let mac = SignatureFixture {
        prefix: String::new(),
        authorization_compared: false.into(),
    };
    let credentials = WebhookCredentials {
        authorization: "\u{feff}",
        hmac_key: " ",
    };
    assert_eq!(
        verify_webhook(credentials, headers(), BODY, 0, &mac),
        Err(VerificationError::MissingAuthorization)
    );
    let credentials = WebhookCredentials {
        authorization: "fixture authorization",
        hmac_key: "",
    };
    assert_eq!(
        verify_webhook(credentials, headers(), BODY, 0, &mac),
        Err(VerificationError::MissingHmacKey)
    );
    assert!(!mac.authorization_compared.get());
}
