//! Dispatch only sealed notification operations and closed capability request shapes.

use super::{
    BufferedResponseSink, InvalidOutput, Name, Output, PrivateRouteContext, Value,
    native_sql::Uuid,
    notification_sql::{self, Challenge, ChallengeAdmission, Database, Error},
    push_runtime::RegistrationProof,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ferry_application::{
    api::ordinary_api_dispatch::{OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment},
    contract::generated_notifications::{
        NOTIFICATION_CAPABILITY_HEADER, NOTIFICATION_PATHS, NOTIFICATION_TARGET_MAX_LENGTH,
        NotificationBindingRequest, NotificationChallengeRequest, NotificationChallengeResponse,
        NotificationConfirmRequest, NotificationErrorResponse, NotificationInstallationResponse,
        NotificationPlatform, NotificationProofFailureResponse, NotificationProofFailureResponseError,
        NotificationProofFailureResponseProofDisposition, NotificationReadyInstallation, NotificationRefreshRequest,
        NotificationTokenRevisionRequest, NotificationTripResponse, NotificationTripStopRequest,
    },
    http::{
        api_policy::ChallengeHint,
        application_auth::{AuthDecision, AuthFailure, AuthInput},
        ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
    jobs::push_queue_submit::{PushNotSubmittedReason, PushSendResult},
};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value as JsonValue, json};

pub(super) use ferry_application::contract::generated_notifications::NotificationTripHint as TripHint;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Operation {
    Start,
    Confirm,
    Status,
    Refresh,
    Revoke,
    Bind,
    Detach,
    Trip,
    StopTrip,
}

impl Operation {
    /// match only the admitted operation ids of the notification router
    fn select(id: &str) -> Option<Self> {
        Some(match id {
            "http.api-notifications.post.api-notifications-registration-challenges" => Self::Start,
            "http.api-notifications.post.api-notifications-registration-challenges-confirm" => {
                Self::Confirm
            }
            "http.api-notifications.get.api-notifications-installation" => Self::Status,
            "http.api-notifications.put.api-notifications-installation" => Self::Refresh,
            "http.api-notifications.delete.api-notifications-installation" => Self::Revoke,
            "http.api-notifications.put.api-notifications-account" => Self::Bind,
            "http.api-notifications.delete.api-notifications-account" => Self::Detach,
            "http.api-notifications.put.api-notifications-current-trip" => Self::Trip,
            "http.api-notifications.delete.api-notifications-current-trip" => Self::StopTrip,
            _ => return None,
        })
    }
}

type Refusal = Error;

/// apply the shared closed notification error vocabulary
fn refusal_status(error: Error) -> u16 {
    match error {
        Error::InvalidRequest => 400,
        Error::Unauthorized => 401,
        Error::NotFound => 404,
        Error::Conflict | Error::DeviceLimit | Error::TripUnavailable => 409,
        Error::RateLimited => 429,
        Error::Paused | Error::Unavailable => 503,
    }
}

type Fields = serde_json::Map<String, JsonValue>;

/// admit only the fields declared for the chosen operation
fn fields<'a>(value: Option<&'a JsonValue>, allowed: &[&str]) -> Result<&'a Fields, Refusal> {
    value
        .and_then(JsonValue::as_object)
        .filter(|body| body.keys().all(|key| allowed.contains(&key.as_str())))
        .ok_or(Refusal::InvalidRequest)
}

/// require one named string from the closed request object
fn text<'a>(body: &'a Fields, key: &str) -> Result<&'a str, Refusal> {
    body.get(key)
        .and_then(JsonValue::as_str)
        .ok_or(Refusal::InvalidRequest)
}

/// mirror javascript integer semantics for decimal and exponent notation
fn integer(value: &JsonValue, maximum: u64) -> Result<u64, Refusal> {
    value
        .as_f64()
        .filter(|value| value.fract() == 0.0 && (1.0..=maximum as f64).contains(value))
        .map(|value| value as u64)
        .ok_or(Refusal::InvalidRequest)
}

/// require a positive integer in the database revision range
fn revision(body: &Fields, key: &str) -> Result<i32, Refusal> {
    integer(
        body.get(key).ok_or(Refusal::InvalidRequest)?,
        i32::MAX as u64,
    )
    .map(|value| value as i32)
}

/// decode a fixed setup attempt without transport or policy fields
fn parse_start(value: Option<&JsonValue>) -> Result<NotificationChallengeRequest, Refusal> {
    let body = fields(
        value,
        &["attemptId", "platform", "target", "expectedInstallationId", "expectedTokenRevision"],
    )?;
    let expected_token_revision = body.get("expectedTokenRevision")
        .map(|value| integer(value, i32::MAX as u64).map(|value| value as i32)).transpose()?;
    let expected_installation_id = body.get("expectedInstallationId")
        .map(|value| value.as_str().ok_or(Refusal::InvalidRequest).and_then(uuid).map(|id| id.text()))
        .transpose()?;
    // a rotation needs both parts of its generation fence
    if expected_installation_id.is_some() != expected_token_revision.is_some() {
        return Err(Refusal::InvalidRequest);
    }
    Ok(NotificationChallengeRequest {
        attempt_id: text(body, "attemptId")?.to_owned(),
        platform: NotificationPlatform::parse(text(body, "platform")?)
            .ok_or(Refusal::InvalidRequest)?,
        target: target(body)?,
        expected_token_revision,
        expected_installation_id
    })
}

/// decode the independent proof received by the intended installation
fn parse_confirm(value: Option<&JsonValue>) -> Result<NotificationConfirmRequest, Refusal> {
    let body = fields(value, &["attemptId", "nonce"])?;
    let nonce = text(body, "nonce")?;
    // both possession credentials use the same exact base64url domain
    if !valid_secret(nonce) {
        return Err(Refusal::InvalidRequest);
    }
    Ok(NotificationConfirmRequest {
        attempt_id: text(body, "attemptId")?.to_owned(),
        nonce: nonce.to_owned(),
    })
}

/// validate a distinct directed trip containing only public wsf identity
fn parse_trip(value: Option<&JsonValue>) -> Result<(Uuid, TripHint), Refusal> {
    let body = fields(
        value,
        &[
            "vesselId",
            "departureTerminalId",
            "arrivalTerminalId",
            "departedAt",
            "expectedInstallationId"
        ],
    )?;
    let id = |key| {
        text(body, key).and_then(|value| {
            (value.len() <= 10
                && !value.is_empty()
                && !value.starts_with('0')
                && value.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| value.to_owned())
            .ok_or(Refusal::InvalidRequest)
        })
    };
    let departure_terminal_id = id("departureTerminalId")?;
    let arrival_terminal_id = id("arrivalTerminalId")?;
    // reject a hint without a directed crossing
    if departure_terminal_id == arrival_terminal_id {
        return Err(Refusal::InvalidRequest);
    }
    Ok((uuid(text(body, "expectedInstallationId")?)?, TripHint {
        arrival_terminal_id,
        departure_terminal_id,
        vessel_id: id("vesselId")?,
        departed_at: integer(
            body.get("departedAt").ok_or(Refusal::InvalidRequest)?,
            253_402_300_799,
        )?,
    }))
}

/// decode only one canonical 32-byte credential
fn valid_secret(text: &str) -> bool {
    text.len() == 43
        && URL_SAFE_NO_PAD
            .decode(text)
            .ok()
            .is_some_and(|bytes| bytes.len() == 32 && URL_SAFE_NO_PAD.encode(&bytes) == text)
}

/// decode a canonical lowercase version four uuid
fn uuid(text: &str) -> Result<Uuid, Refusal> {
    // preserve the exact variant and version required by the wire contract
    if text.as_bytes().get(14) != Some(&b'4')
        || !matches!(text.as_bytes().get(19), Some(b'8' | b'9' | b'a' | b'b'))
    {
        return Err(Refusal::InvalidRequest);
    }
    Uuid::parse(text).map_err(|_| Refusal::InvalidRequest)
}

/// constrain the provider destination without interpreting its opaque contents
fn target(body: &Fields) -> Result<String, Refusal> {
    let value = text(body, "target")?;
    (!value.is_empty()
        && value.len() <= NOTIFICATION_TARGET_MAX_LENGTH as usize
        && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)))
    .then(|| value.to_owned())
    .ok_or(Refusal::InvalidRequest)
}

/// read exactly one device header to prevent ambiguous token selection
fn capability(headers: &hyper::HeaderMap) -> Result<String, Refusal> {
    let mut headers = headers.get_all(NOTIFICATION_CAPABILITY_HEADER).iter();
    let value = headers
        .next()
        .and_then(|header| header.to_str().ok())
        .ok_or(Refusal::Unauthorized)?;
    // refuse a malformed or repeated credential before opening effects
    if headers.next().is_some() || !valid_secret(value) {
        return Err(Refusal::Unauthorized);
    }
    Ok(notification_sql::digest(value))
}

/// encode only the fields shared with receiving clients
fn installation_json(ready: NotificationReadyInstallation) -> JsonValue {
    json!({
        "accountBound": ready.account_bound,
        "bindingRevision": ready.binding_revision,
        "expiresAtMs": ready.expires_at_ms,
        "installationId": ready.installation_id,
        "status": ready.status.as_str(),
        "tokenRevision": ready.token_revision
    })
}

struct Reply(u16, Option<JsonValue>);

impl Reply {
    /// encode the pending proof or its already-confirmed installation
    fn challenge(value: NotificationChallengeResponse) -> Self {
        let status = value.status();
        match value {
            NotificationChallengeResponse::Ready(value) => {
                Self::installation(NotificationInstallationResponse::Ready(value))
            }
            NotificationChallengeResponse::Pending { attempt_id } => {
                Self(202, Some(json!({"status":status,"attemptId":attempt_id})))
            }
        }
    }

    /// disclose the retry deadline only for a recorded definitive no-send
    fn refused_proof(error: Refusal, deadline: std::time::SystemTime) -> Result<Self, Refusal> {
        let response = NotificationProofFailureResponse {
            error: NotificationProofFailureResponseError::parse(error.as_str()).ok_or(Refusal::Unavailable)?,
            proof_disposition: NotificationProofFailureResponseProofDisposition::NotSubmitted,
            retry_at_ms: notification_sql::millis(deadline)?
        };
        Ok(Self(refusal_status(error), Some(json!({
            "error": response.error.as_str(),
            "proofDisposition": response.proof_disposition.as_str(),
            "retryAtMs": response.retry_at_ms
        }))))
    }

    /// encode device readiness without the destination
    fn installation(value: NotificationInstallationResponse) -> Self {
        let status = value.status();
        let value = match value {
            NotificationInstallationResponse::Ready(ready) => installation_json(ready),
            NotificationInstallationResponse::TargetRejected {
                account_bound, binding_revision, expires_at_ms, installation_id, token_revision
            } => json!({
                "accountBound": account_bound,
                "bindingRevision": binding_revision,
                "expiresAtMs": expires_at_ms,
                "installationId": installation_id,
                "status": status,
                "tokenRevision": token_revision
            }),
            NotificationInstallationResponse::Unregistered => json!({"status":status}),
        };
        Self(200, Some(value))
    }

    /// project only a public handle and deadline for a current trip
    fn trip(value: NotificationTripResponse) -> Self {
        Self(
            200,
            Some(json!({
                "expiresAtMs": value.expires_at_ms,
                "status": value.status.as_str(),
                "tripId": value.trip_id
            })),
        )
    }

    /// match the current express no-content result for deletes
    fn no_content() -> Self {
        Self(204, None)
    }
}

/// dispatch a sealed request and write its private envelope after effects settle
pub(super) async fn write(
    request: BoundOrdinaryApplicationRequest<'_, JsonValue>,
    environment: OrdinaryRuntimeEnvironment,
    context: PrivateRouteContext<'_>,
    output: &mut Output,
) -> Result<bool, InvalidOutput> {
    let OrdinaryApiResolutionKind::Endpoint(endpoint) = request.resolution(environment).kind()
    else {
        return Ok(false);
    };
    let Some(operation) = Operation::select(endpoint.id()) else {
        return Ok(false);
    };
    output.set(Name::CacheControl, Value::Text("no-store"))?;
    output.set(Name::XRobotsTag, Value::Text("noindex, noarchive"))?;
    let mut challenge = None;
    let input = request.ingress().request();
    let result = if operation == Operation::Bind
        && (input.method != "PUT"
            || input.target.split('?').next() != Some(NOTIFICATION_PATHS.account))
    {
        Err(Refusal::Unauthorized)
    } else {
        execute(operation, request.body(), &context, &mut challenge).await
    };
    // retain the signed bearer challenge supplied by the verifier
    if let Some(challenge) = challenge.as_deref() {
        output.set(Name::WwwAuthenticate, Value::Text(challenge))?;
    }
    let reply = match result {
        Ok(result) => result,
        Err(refusal) => {
            let result = NotificationErrorResponse { error: refusal };
            Reply(
                refusal_status(result.error),
                Some(json!({"error":result.error.as_str()})),
            )
        }
    };
    output.status(reply.0)?;
    let Some(body) = reply.1 else {
        output.end(None)?;
        return Ok(true);
    };
    let status = context.state.wsf_status();
    let mut wire_status = json!({"offline":status.offline});
    // preserve omission for unavailable wsf status fields
    if let Some(core_ready) = status.core_ready {
        wire_status["coreReady"] = json!(core_ready);
    }
    if let Some(warming) = status.warming {
        wire_status["warming"] = json!(warming);
    }
    let bytes = serde_json::to_vec(&json!({"wsfStatus":wire_status,"body":body}))
        .map_err(|_| InvalidOutput)?;
    output.set(
        Name::ContentType,
        Value::Text("application/json; charset=utf-8"),
    )?;
    output.set(Name::ContentLength, Value::Length(bytes.len()))?;
    // head carries the same metadata without a response body
    let head = request.ingress().request();
    output.end((head.method != "HEAD").then_some(bytes.as_slice()))?;
    Ok(true)
}

/// authorize the selected method before constructing a single scoped effect
async fn execute(
    operation: Operation,
    value: Option<&JsonValue>,
    context: &PrivateRouteContext<'_>,
    authentication_challenge: &mut Option<String>,
) -> Result<Reply, Refusal> {
    let state = context.state;
    let database = state.notifications.as_ref().ok_or(Refusal::Unavailable)?;
    let user = if operation == Operation::Bind {
        let auth = state.feature_auth.as_ref().ok_or(Refusal::Unavailable)?;
        let source = state.database.as_ref().ok_or(Refusal::Unavailable)?;
        let target = if state.development_host {
            "https://dev.ferry.fyi/api/notifications/account"
        } else {
            "https://ferry.fyi/api/notifications/account"
        };
        let decision = auth
            .authorize_notification_binding(
                source,
                AuthInput {
                    authorization: super::header_text(context.headers, "authorization"),
                    dpop_proof: super::header_text(context.headers, "dpop"),
                    query_access_token: None,
                    body_access_token: None,
                    form_encoded: false,
                    method: "PUT",
                    request_url: target,
                },
            )
            .await;
        match decision {
            Ok(AuthDecision::User(user)) => Some(user),
            Ok(_) => return Err(Refusal::Unauthorized),
            Err(AuthFailure::Validation(failure) | AuthFailure::Revocation(failure)) => {
                let hints = failure.hints();
                // distinguish a rejected token from transport failure
                if hints.status == Some(401.0) {
                    if let ChallengeHint::Text(value) = hints.lowercase_challenge {
                        *authentication_challenge = Some(value.to_owned());
                    }
                    return Err(Refusal::Unauthorized);
                }
                return Err(Refusal::Unavailable);
            }
        }
    } else {
        None
    };
    let capability = capability(context.headers)?;
    match operation {
        Operation::Start => send_proof(context, database, &capability, parse_start(value)?).await,
        Operation::Confirm => {
            let input = parse_confirm(value)?;
            let id = uuid(&input.attempt_id)?;
            let project = database.project().ok_or(Refusal::Unavailable)?;
            let result = database
                .confirm(
                    &id,
                    &capability,
                    &notification_sql::digest(&input.nonce),
                    project,
                )
                .await?;
            Ok(Reply::installation(
                NotificationInstallationResponse::Ready(result),
            ))
        }
        Operation::Status => Ok(Reply::installation(database.get(&capability).await?)),
        Operation::Refresh => {
            let body = fields(value, &["expectedInstallationId", "expectedTokenRevision", "target"])?;
            let input = NotificationRefreshRequest {
                expected_installation_id: text(body, "expectedInstallationId")?.to_owned(),
                expected_token_revision: revision(body, "expectedTokenRevision")?,
                target: target(body)?,
            };
            let result = database
                .set_target(
                    &capability,
                    &uuid(&input.expected_installation_id)?,
                    input.expected_token_revision,
                    Some(&input.target),
                )
                .await?
                .ok_or(Refusal::Unavailable)?;
            Ok(Reply::installation(
                NotificationInstallationResponse::Ready(result),
            ))
        }
        Operation::Revoke => {
            let body = fields(value, &["expectedInstallationId", "expectedTokenRevision"])?;
            let input = NotificationTokenRevisionRequest {
                expected_installation_id: text(body, "expectedInstallationId")?.to_owned(),
                expected_token_revision: revision(body, "expectedTokenRevision")?,
            };
            database
                .set_target(&capability, &uuid(&input.expected_installation_id)?, input.expected_token_revision, None)
                .await?;
            Ok(Reply::no_content())
        }
        Operation::Bind | Operation::Detach => {
            let body = fields(value, &["expectedInstallationId", "expectedBindingRevision"])?;
            let input = NotificationBindingRequest {
                expected_installation_id: text(body, "expectedInstallationId")?.to_owned(),
                expected_binding_revision: revision(body, "expectedBindingRevision")?,
            };
            match database
                .change_binding(&capability, &uuid(&input.expected_installation_id)?, input.expected_binding_revision, user.as_ref())
                .await?
            {
                Some(result) => Ok(Reply::installation(
                    NotificationInstallationResponse::Ready(result),
                )),
                None => Ok(Reply::no_content()),
            }
        }
        Operation::Trip => {
            let (generation, input) = parse_trip(value)?;
            let crossing = match state.terminals.as_ref() {
                Some(actor) => actor.notification_crossing(input).await,
                None => None,
            };
            // missing live evidence is a trip refusal only for a ready device
            let Some(crossing) = crossing else {
                return Err(match database.get(&capability).await? {
                    NotificationInstallationResponse::Ready(ready) if ready.installation_id == generation.text() => Error::TripUnavailable,
                    NotificationInstallationResponse::Ready(_) => Error::Conflict,
                    NotificationInstallationResponse::TargetRejected { .. } | NotificationInstallationResponse::Unregistered => Error::NotFound
                });
            };
            Ok(Reply::trip(
                database.start_trip(&capability, &generation, &crossing).await?,
            ))
        }
        Operation::StopTrip => {
            let body = fields(value, &["tripId"])?;
            let input = NotificationTripStopRequest {
                trip_id: text(body, "tripId")?.to_owned(),
            };
            database
                .stop_trip(&capability, &uuid(&input.trip_id)?)
                .await?;
            Ok(Reply::no_content())
        }
    }
}

/// issue a committed fixed setup challenge through the shared final sender
async fn send_proof(
    context: &PrivateRouteContext<'_>,
    database: &Database,
    capability: &str,
    input: NotificationChallengeRequest,
) -> Result<Reply, Refusal> {
    let id = uuid(&input.attempt_id)?;
    let project = database.project().ok_or(Refusal::Unavailable)?;
    let expected_installation = input.expected_installation_id.as_deref().map(uuid).transpose()?;
    let mut nonce = [0_u8; 32];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| Refusal::Unavailable)?;
    let nonce = URL_SAFE_NO_PAD.encode(nonce);
    let nonce_digest = notification_sql::digest(&nonce);
    let proof = Challenge {
        id: &id,
        capability_digest: capability,
        nonce_digest: &nonce_digest,
        platform: input.platform.as_str(),
        target: &input.target,
        project,
        expected_installation: expected_installation.as_ref(),
        expected: input.expected_token_revision,
    };
    let admission = database
        .create_challenge(&proof, &context.source.to_string())
        .await?;
    // replay reconciles the original receipt or refusal without opening a second send
    let failure = match admission {
        ChallengeAdmission::Pending => None,
        ChallengeAdmission::Refused(error, deadline) => Some((error, Some(deadline))),
        ChallengeAdmission::Send(expires) => {
            let sender = context.state.push.as_ref().filter(|push| push.registration_project() == Some(project));
            let result = match sender {
                Some(push) => push.submit_registration_proof(RegistrationProof {
                    database, id: &id, target: &input.target, nonce: &nonce, expires
                }).await.map_err(|_| Refusal::Unavailable)?,
                None => PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable)
            };
            let error = match result {
                PushSendResult::AcceptedByProvider | PushSendResult::Unknown => None,
                PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused) => Some(Error::Paused),
                PushSendResult::NotSubmitted(_) => Some(Error::Unavailable)
            };
            match error {
                Some(error) => Some((error, database.record_proof_failure(&proof, error).await?)),
                None => None
            }
        }
    };
    // a receipt can arrive and commit before the initiating response
    if let Some(ready) = database.confirmed(&proof).await? {
        return Ok(Reply::challenge(NotificationChallengeResponse::Ready(
            ready,
        )));
    }
    match failure {
        None => {
            Ok(Reply::challenge(NotificationChallengeResponse::Pending {
                attempt_id: input.attempt_id,
            }))
        }
        Some((error, Some(deadline))) => Reply::refused_proof(error, deadline),
        Some((error, None)) => Err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// validate shared number semantics and forbidden opaque fields
    #[test]
    fn admits_only_the_shared_notification_json_domains() {
        let hint = serde_json::from_str::<JsonValue>(
            r#"{"vesselId":"74","departureTerminalId":"7","arrivalTerminalId":"3","departedAt":1e3,"expectedInstallationId":"11111111-1111-4111-8111-111111111111"}"#
        ).unwrap();
        assert_eq!(parse_trip(Some(&hint)).unwrap().1.departed_at, 1_000);
        // preserve exact integer and installation generation validation
        for invalid in [0.0, 1.5, 1_799_999_971_000.0] {
            let mut wrong = hint.clone();
            wrong["departedAt"] = json!(invalid);
            assert!(matches!(parse_trip(Some(&wrong)), Err(Refusal::InvalidRequest)));
        }
        let start = json!({
            "attemptId":"11111111-1111-4111-8111-111111111111",
            "platform":"ios",
            "target":"escape-\\-ok",
            "expectedInstallationId":"22222222-2222-4222-8222-222222222222",
            "expectedTokenRevision":2.0
        });
        assert_eq!(
            parse_start(Some(&start)).unwrap().expected_token_revision,
            Some(2)
        );
        let mut wrong = start.clone();
        wrong.as_object_mut().unwrap().remove("expectedInstallationId");
        assert_eq!(parse_start(Some(&wrong)), Err(Refusal::InvalidRequest));
        wrong = start.clone();
        wrong["expectedTokenRevision"] = JsonValue::Null;
        assert_eq!(parse_start(Some(&wrong)), Err(Refusal::InvalidRequest));
        wrong = start.clone();
        wrong["target"] = json!("invalid\n");
        assert_eq!(parse_start(Some(&wrong)), Err(Refusal::InvalidRequest));
        wrong = start.clone();
        wrong["title"] = json!("extra");
        assert_eq!(parse_start(Some(&wrong)), Err(Refusal::InvalidRequest));
        assert!(uuid("AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA").is_err());
        assert!(uuid("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").is_ok());
        assert!(valid_secret(&"A".repeat(43)));
        assert!(!valid_secret(&format!("{}B", "A".repeat(42))));
        assert!(!valid_secret(&format!("{}=", "A".repeat(43))));
    }
}
