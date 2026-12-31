//! Authenticate the current account before reading or requesting mailbox verification.

use super::{
    CAMERA_DEVELOPMENT_HOST, CAMERA_DEVELOPMENT_ORIGIN, Reply, State, buffered_body, collect_body,
    deployment_profile, header_text, wallet_reply,
};
use bytes::Bytes;
use ferry_application::http::{
    api_policy::{ApiClass, ResponseStage, api_error},
    application_auth::{AuthDecision, AuthFailure, AuthInput},
    ingress_dispatch::BoundIngress,
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryIngressAdmission,
        admit_ordinary_after_parser,
    },
    rate_limit::IpPartition,
};
use hyper::{
    Method, Request, StatusCode,
    body::{Body, Incoming},
    header::{self, HeaderValue},
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

pub(super) const PATH: &str = "/api/user/email-verification";
const MAX_COMMAND_BYTES: usize = 256;
const RESEND_DELAY: Duration = Duration::from_secs(60);
const MAX_TRACKED_ACCOUNTS: usize = 4_096;
const UNAVAILABLE: &str = "email_verification_unavailable";
const INVALID_REQUEST: &str = "invalid_email_verification_request";

#[derive(Serialize)]
pub(super) struct Verification {
    pub(super) email: Option<String>,
    pub(super) verified: bool,
}

#[derive(Default)]
pub(super) struct Cooldown(Mutex<HashMap<[u8; 32], Instant>>);

impl Cooldown {
    /// reserve one request per minute without retaining account identifiers
    fn reserve(&self, subject: &str, now: Instant) -> Result<(), u64> {
        let mut entries = self.0.lock().map_err(|_| RESEND_DELAY.as_secs())?;
        let key = Sha256::digest(subject.as_bytes()).into();
        // leave the original deadline intact when a resend is throttled
        if let Some(deadline) = entries.get(&key).filter(|deadline| **deadline > now) {
            return Err(deadline.duration_since(now).as_millis().div_ceil(1_000) as u64);
        }
        entries.retain(|_, deadline| *deadline > now);
        // bound memory while keeping the cooldown for every live account entry
        if entries.len() >= MAX_TRACKED_ACCOUNTS {
            return Err(RESEND_DELAY.as_secs());
        }
        entries.insert(key, now + RESEND_DELAY);
        Ok(())
    }
}

/// preserve HEAD metadata without transmitting a private response body
pub(super) async fn dispatch(
    request: &Request<()>,
    incoming: Incoming,
    secure: bool,
    peer: SocketAddr,
    ingress: &BoundIngress<'_>,
    state: &State,
) -> Reply {
    let mut response = handle(request, incoming, secure, peer, ingress, state).await;
    // preserve the matched GET representation length on an authenticated HEAD
    if request.method() == Method::HEAD {
        let length = response.body().size_hint().exact().unwrap_or_default();
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(length));
        *response.body_mut() = buffered_body(Bytes::new());
    }
    response
}

/// enforce transport and quota before handing the request to account verification
async fn handle(
    request: &Request<()>,
    incoming: Incoming,
    secure: bool,
    peer: SocketAddr,
    ingress: &BoundIngress<'_>,
    state: &State,
) -> Reply {
    let (host, origin) = if state.development_host {
        (CAMERA_DEVELOPMENT_HOST, CAMERA_DEVELOPMENT_ORIGIN)
    } else {
        (
            deployment_profile::BASE_AUTHORITY,
            deployment_profile::BASE_ORIGIN,
        )
    };
    let headers = request.headers();
    let supplied_origin = header_text(headers, "origin");
    // accept only the deployed host and one valid same-origin browser assertion
    if !secure
        || header_text(headers, "host") != Some(host)
        || headers.get_all("origin").iter().count() > usize::from(supplied_origin.is_some())
        || supplied_origin.is_some_and(|value| value != origin)
    {
        return verification_reply(
            StatusCode::FORBIDDEN,
            json!({"error": "untrusted_origin"}),
            None,
            state,
        );
    }
    let failure =
        |status, error| verification_reply(status, json!({"error": error}), supplied_origin, state);
    // reject selectors in the URL before any provider or database work
    if request.uri().query().is_some() {
        return failure(StatusCode::BAD_REQUEST, INVALID_REQUEST);
    }
    // allow only the fixed private route's read and resend preflight
    if request.method() == Method::OPTIONS {
        let mut response = wallet_reply(StatusCode::NO_CONTENT, None, supplied_origin);
        response.headers_mut().insert(
            header::ALLOW,
            HeaderValue::from_static("GET, HEAD, POST, OPTIONS"),
        );
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST"),
        );
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("authorization,content-type,dpop"),
        );
        return response;
    }
    // a neighboring method cannot use this account proof target
    if !matches!(*request.method(), Method::GET | Method::HEAD | Method::POST) {
        let mut response = failure(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
        response.headers_mut().insert(
            header::ALLOW,
            HeaderValue::from_static("GET, HEAD, POST, OPTIONS"),
        );
        return response;
    }
    let source = deployment_profile::client_ip(state.deployed, peer, headers);
    let partition =
        IpPartition::from_trusted_text(&source.to_string()).expect("valid socket address");
    let digest = Sha256::digest(partition.to_string().as_bytes());
    let rate = OrdinaryApiRateInput {
        partition,
        partition_digest: digest[..6].try_into().expect("sha256 width"),
        now_ms: state.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
    };
    // apply the ordinary quota before issuer, revocation and body work
    let rate_headers = match admit_ordinary_after_parser(
        ingress,
        OrdinaryApiOriginInput {
            origin_header: supplied_origin,
            requested_method: None,
            requested_headers: None,
            trusted_origins: &[],
        },
        rate,
        &state.limits,
    ) {
        OrdinaryIngressAdmission::Admitted(admitted) => admitted.rate_headers,
        OrdinaryIngressAdmission::RateLimited { headers, .. } => {
            let mut response = failure(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
            add_rate_headers(&mut response, headers);
            return response;
        }
        _ => return failure(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE),
    };
    let mut response = handle_admitted(request, incoming, origin, supplied_origin, state).await;
    // expose the ordinary quota metadata for every result that consumed it
    if let Some(headers) = rate_headers {
        add_rate_headers(&mut response, headers);
    }
    response
}

/// authenticate the admitted account before reading its command or contacting the provider
async fn handle_admitted(
    request: &Request<()>,
    incoming: Incoming,
    origin: &str,
    supplied_origin: Option<&str>,
    state: &State,
) -> Reply {
    let headers = request.headers();
    // map rejected account actions to the private verification envelope
    let failure =
        |status, error| verification_reply(status, json!({"error": error}), supplied_origin, state);
    let (Some(auth), Some(database), Some(accounts)) =
        (&state.feature_auth, &state.database, &state.accounts)
    else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE);
    };
    let request_url = format!("{origin}{PATH}");
    let input = AuthInput {
        authorization: header_text(headers, "authorization"),
        dpop_proof: header_text(headers, "dpop"),
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: request.method().as_str(),
        request_url: &request_url,
    };
    let user = match auth.authorize_email_verification(database, input).await {
        Ok(AuthDecision::User(user)) => user,
        Ok(_) => return failure(StatusCode::UNAUTHORIZED, "unauthorized"),
        Err(AuthFailure::Validation(error) | AuthFailure::Revocation(error)) => {
            let error = api_error(
                ApiClass::Authenticated,
                ResponseStage::AfterApiWrapper,
                error.hints(),
            );
            let mut response = failure(
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                error.code.wire(),
            );
            // preserve the installed signed-token challenge and its cors exposure
            if let Some(value) = error
                .www_authenticate
                .and_then(|value| HeaderValue::from_str(value).ok())
            {
                response
                    .headers_mut()
                    .insert(header::WWW_AUTHENTICATE, value);
                response.headers_mut().insert(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    HeaderValue::from_static("WWW-Authenticate"),
                );
            }
            return response;
        }
    };
    let resend = request.method() == Method::POST;
    // the resend route has a small JSON command and the read route is bodyless
    if resend {
        // keep development and a draining server from opening provider effects
        if !auth.permits_account_verification_email(state.deployed)
            || !state.accepting_effects.load(Ordering::Acquire)
        {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "email_verification_resend_unavailable",
            );
        }
        let media = header_text(headers, "content-type")
            .and_then(|value| value.split(';').next())
            .map(str::trim);
        // accept only the small, uncompressed JSON command
        if media != Some("application/json") || headers.contains_key(header::CONTENT_ENCODING) {
            return failure(StatusCode::UNSUPPORTED_MEDIA_TYPE, INVALID_REQUEST);
        }
        let body = match collect_body(incoming, MAX_COMMAND_BYTES).await {
            Ok(body) => body,
            Err(status) => return failure(status, INVALID_REQUEST),
        };
        // the account always comes from the authorization decision
        if !matches!(serde_json::from_slice(&body), Ok(Value::Object(fields)) if fields.is_empty())
        {
            return failure(StatusCode::BAD_REQUEST, INVALID_REQUEST);
        }
    } else if !incoming.is_end_stream() {
        return failure(StatusCode::BAD_REQUEST, INVALID_REQUEST);
    }
    // read provider status independently of outbound capability
    if !resend {
        match auth.account_email_verification(user.subject()).await {
            Ok(verification) => {
                verification_reply(StatusCode::OK, verification, supplied_origin, state)
            }
            Err(_) => failure(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE),
        }
    } else if let Err(seconds) = state
        .account_email_resend
        .reserve(user.subject(), Instant::now())
    {
        let mut response = failure(
            StatusCode::TOO_MANY_REQUESTS,
            "email_verification_rate_limited",
        );
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        response
    } else {
        let result = accounts
            .with_account_session(&user, async {
                let status = auth
                    .account_email_verification(user.subject())
                    .await
                    .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE))?;
                // skip email for accounts that are already verified
                if status.verified {
                    return Ok("already-verified");
                }
                // a missing mailbox has no destination the account can verify
                if status.email.is_none() {
                    return Err((StatusCode::CONFLICT, "email_address_required"));
                }
                // check drain again after provider reads and before submitting the job
                if !state.accepting_effects.load(Ordering::Acquire) {
                    return Err((
                        StatusCode::SERVICE_UNAVAILABLE,
                        "email_verification_resend_unavailable",
                    ));
                }
                auth.send_account_verification_email(user.subject())
                    .await
                    .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE))?;
                Ok("sent")
            })
            .await;
        match result {
            Ok(Some(Ok(status))) => verification_reply(
                StatusCode::OK,
                json!({"status": status}),
                supplied_origin,
                state,
            ),
            Ok(Some(Err((status, code)))) => failure(status, code),
            Ok(None) => failure(StatusCode::UNAUTHORIZED, "unauthorized"),
            Err(_) => failure(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE),
        }
    }
}

/// preserve the ordinary draft-eight quota response fields
fn add_rate_headers(
    response: &mut Reply,
    headers: ferry_application::http::rate_limit::Draft8Headers,
) {
    let output = response.headers_mut();
    output.insert(
        "ratelimit",
        HeaderValue::from_str(&headers.rate_limit).expect("valid rate limit"),
    );
    output.insert(
        "ratelimit-policy",
        HeaderValue::from_str(&headers.policy).expect("valid rate limit policy"),
    );
    // retain the window deadline when the ordinary quota refused admission
    if let Some(seconds) = headers.retry_after {
        output.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    }
}

/// emit the existing private response envelope without caching mailbox data
fn verification_reply(
    status: StatusCode,
    value: impl Serialize,
    origin: Option<&str>,
    state: &State,
) -> Reply {
    let mut response = wallet_reply(status, None, origin);
    let status = state.wsf_status();
    let mut wire_status = json!({"offline": status.offline});
    // retain the optional source readiness flags when available
    if let Some(value) = status.core_ready {
        wire_status["coreReady"] = json!(value);
    }
    if let Some(value) = status.warming {
        wire_status["warming"] = json!(value);
    }
    let body = serde_json::to_vec(&json!({"wsfStatus": wire_status, "body": value}))
        .expect("verification serialization");
    *response.body_mut() = buffered_body(Bytes::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}
