use std::{
    future::{Future, ready},
    net::Ipv4Addr,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::http::{
    application_auth::{AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize},
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::*;

/// Poll only intentionally ready inert fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated owner candidate.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|fixture".into()),
        }))
    }

    /// Keep the inert fixture token non-revoked.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain the real verified-user proof without physical authentication.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "POST",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/camera-detection/detect-current-image",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Error(&'static str);

struct Effects {
    owner: bool,
    benchmark_present: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Construct one inert source/detector owner.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            benchmark_present: true,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = Error;

    /// Freeze owner cache time.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected owner identity.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        // select the requested fixture identity
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.invalid"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|fixture".into(),
        }))
    }

    /// Keep the compatibility path unreachable.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(Error("unexpected compatibility lookup")))
    }
}

impl CameraDetectCurrentEffects for Effects {
    type ValidatedImageUrl = String;

    /// Validate only the reviewed inert WSDOT fixture spelling.
    fn validate_wsdot_image_url(
        &self,
        value: Option<&CameraDiagnosticJsonValue>,
    ) -> Result<Self::ValidatedImageUrl, Self::Error> {
        self.trace.lock().unwrap().push("validate-url".into());
        match value {
            // admit only the reviewed trusted url
            Some(CameraDiagnosticJsonValue::String(value))
                if value == "https://images.wsdot.wa.gov/fixture.jpg" =>
            {
                Ok(value.clone())
            }
            _ => Err(Error("Expected an HTTPS WSDOT camera imageUrl")),
        }
    }

    /// Return one manifest-contained benchmark frame.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        frame_id: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDetectorImage>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("frame:{frame_id}"));
        ready(Ok(self.benchmark_present.then(|| CameraDetectorImage {
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
            content_type: "image/jpeg".into(),
        })))
    }

    /// Return one inert fetched image for the validated token.
    fn fetch_wsdot_image<'effect>(
        &'effect self,
        url: &'effect Self::ValidatedImageUrl,
    ) -> impl Future<Output = Result<CameraDetectorImage, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push(format!("fetch:{url}"));
        ready(Ok(CameraDetectorImage {
            bytes: vec![1, 2, 3],
            content_type: "image/jpeg".into(),
        }))
    }

    /// Observe the exact source image and nullish-default mask values.
    fn detect<'effect>(
        &'effect self,
        image: CameraDetectorImage,
        mask: CameraDetectorMask<'effect>,
    ) -> impl Future<Output = Result<CameraDiagnosticJsonValue, Self::Error>> + Send + 'effect {
        let allowed = mask.allowed_areas.is_some();
        let excluded = mask.excluded_areas.is_some();
        self.trace.lock().unwrap().push(format!(
            "detect:{}:{}:{allowed}:{excluded}",
            image.bytes.len(),
            image.content_type
        ));
        ready(Ok(object(vec![
            ("detections", CameraDiagnosticJsonValue::Array(Vec::new())),
            ("ok", CameraDiagnosticJsonValue::Bool(true)),
        ])))
    }

    /// Retain only a bounded fixture description of the private cause.
    fn log_failure(&self, failure: &CameraDetectCurrentFailure<Self::Error>) {
        let message = match failure {
            CameraDetectCurrentFailure::Expected(message) => *message,
            CameraDetectCurrentFailure::Effect(error) => error.0,
        };
        self.trace.lock().unwrap().push(format!("log:{message}"));
    }
}

/// Build one effective decoded object in source property order.
fn object(entries: Vec<(&str, CameraDiagnosticJsonValue)>) -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

/// Build one JSON string.
fn string(value: &str) -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::String(value.into())
}

/// Execute one normal owner-development request with trusted ingress values.
fn run(
    body: CameraDiagnosticJsonValue,
    effects: &Effects,
    limits: &CameraDiagnosticRateLimits,
) -> CameraDetectCurrentResponse {
    settle(detect_current_image(
        CameraDetectCurrentAdmission {
            environment: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            authorizer: &OwnerAuthorizer::new(),
            user: &verified_user(),
            limits,
            rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: IpPartition::V4(Ipv4Addr::new(192, 0, 2, 10)),
                partition_digest: [0; 6],
            },
        },
        body,
        effects,
        || {
            effects.trace.lock().unwrap().push("status".into());
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        },
    ))
}

// The URL branch validates before fetching and passes nullish masks as empty arrays.
#[test]
fn url_source_preserves_owner_rate_and_detector_order() {
    let effects = Effects::new(true);
    let response = run(
        object(vec![
            (
                "imageUrl",
                string("https://images.wsdot.wa.gov/fixture.jpg"),
            ),
            ("allowedAreas", CameraDiagnosticJsonValue::Array(Vec::new())),
            ("excludedAreas", CameraDiagnosticJsonValue::Null),
        ]),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert!(matches!(
        response.body,
        CameraDetectCurrentBody::Detector(_)
    ));
    assert_eq!(
        *effects.trace.lock().unwrap(),
        [
            "owner",
            "validate-url",
            "fetch:https://images.wsdot.wa.gov/fixture.jpg",
            "detect:3:image/jpeg:true:false",
        ]
    );
}

// A string frame ID selects only the contained benchmark branch.
#[test]
fn stored_frame_bypasses_url_validation_and_fetch() {
    let effects = Effects::new(true);
    let response = run(
        object(vec![("frameId", string("frame-fixture"))]),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects.trace.lock().unwrap(),
        [
            "owner",
            "frame:frame-fixture",
            "detect:4:image/jpeg:false:false"
        ]
    );
}

// Request and source failures are logged once but expose only the fixed 502 body.
#[test]
fn validation_and_unknown_frame_use_fixed_public_failure() {
    let invalid = Effects::new(true);
    let response = run(
        CameraDiagnosticJsonValue::Null,
        &invalid,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 502);
    assert_eq!(
        response.body,
        CameraDetectCurrentBody::Error("Detector unavailable")
    );
    assert_eq!(
        *invalid.trace.lock().unwrap(),
        ["owner", "log:Expected a detector request object"]
    );

    let mut missing = Effects::new(true);
    missing.benchmark_present = false;
    let response = run(
        object(vec![("frameId", string("missing"))]),
        &missing,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 502);
    assert_eq!(
        *missing.trace.lock().unwrap(),
        ["owner", "frame:missing", "log:Unknown benchmark frameId"]
    );
}

// A URL parser rejection is logged privately and cannot escape through the public body.
#[test]
fn invalid_url_effect_is_logged_and_redacted() {
    let effects = Effects::new(true);
    let response = run(
        object(vec![(
            "imageUrl",
            string("https://example.invalid/image.jpg"),
        )]),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 502);
    assert_eq!(
        response.body,
        CameraDetectCurrentBody::Error("Detector unavailable")
    );
    assert_eq!(
        *effects.trace.lock().unwrap(),
        [
            "owner",
            "validate-url",
            "log:Expected an HTTPS WSDOT camera imageUrl"
        ]
    );
}

// Parent owner denial stops before both limiters and samples status once.
#[test]
fn owner_denial_precedes_all_route_work() {
    let effects = Effects::new(false);
    let response = run(
        object(Vec::new()),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 403);
    assert!(response.metadata.rate_headers.is_empty());
    assert!(matches!(
        response.body,
        CameraDetectCurrentBody::OwnerError { .. }
    ));
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "status"]);
}

// Exhaustion stops before request validation, logging or source reads.
#[test]
fn limiter_refusal_precedes_handler_work() {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let partition = IpPartition::V4(Ipv4Addr::new(192, 0, 2, 10));
    for _ in 0..60 {
        assert!(
            limits
                .admit(
                    CameraDiagnosticRatePath::OwnerDebugger,
                    partition,
                    1_000,
                    [0; 6]
                )
                .admitted
        );
    }
    let response = run(CameraDiagnosticJsonValue::Null, &effects, &limits);
    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert_eq!(response.metadata.rate_headers[1].retry_after, Some(60));
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}
