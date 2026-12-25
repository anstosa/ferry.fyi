//! Authenticated PDF barcode decoding and synchronous wallet import.
use super::{
    Reply,
    feature_auth::{FeatureAuth, FeatureAuthFailure},
    postgres::{Pool, ReadinessDatabase},
};
use bytes::{Bytes, BytesMut};
use ferry_application::http::{
    application_auth::{AuthDecision, AuthFailure, AuthInput},
    rate_limit::{LimitPolicy, MemoryLimiter},
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, StatusCode, Uri, body::Incoming, header};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    env, io,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    sync::Semaphore,
    time::{Instant, timeout, timeout_at},
};

pub(super) const UPLOAD_PATH: &str = "/api/tickets/import-pdf-v1";
pub(super) const LEGACY_PATH: &str = "/api/tickets/parse-pdf";
const MAX_PDF: usize = 20 * 1024 * 1024;
pub(super) const MAX_PAGES: usize = 12;
pub(super) const MAX_CODES: usize = 50;
const UPLOAD_POLICY: LimitPolicy = LimitPolicy {
    identifier: "ticket-pdf-upload",
    environment_variable: "",
    default_limit: 12,
    window_ms: 60_000,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Invalid,
    Temporary,
}

/// Distinct saved wallet references in page order.
#[derive(Debug)]
pub(super) struct Decoded {
    pub(super) pages: usize,
    pub(super) codes: Vec<String>,
    pub(super) partial: bool,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Parser(Uri);
impl Parser {
    /// Load only the fixed private renderer origin without a legacy extraction fallback.
    pub(super) fn configure(setting: &str, deployed: bool) -> io::Result<Option<Self>> {
        match env::var(setting) {
            Ok(value) => Self::from_uri(&value, deployed).map(Some),
            Err(env::VarError::NotPresent) => Ok(None),
            Err(_) => Err(io::Error::other("invalid ticket PDF renderer origin")),
        }
    }
    /// Normalize known legacy configuration to the fixed decoder path only.
    fn from_uri(value: &str, deployed: bool) -> io::Result<Self> {
        let invalid = || io::Error::other("invalid ticket PDF renderer origin");
        let uri = value.parse::<Uri>().map_err(|_| invalid())?;
        let host = uri.host().unwrap_or_default();
        let local = host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
        let private = host.ends_with(".internal")
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'));
        // never permit credentials remote destinations or user-chosen render paths
        if uri.scheme_str() != Some("http")
            || uri.authority().is_none_or(|a| a.as_str().contains('@'))
            || uri.port_u16().is_none_or(|port| port == 0)
            || !matches!(
                uri.path_and_query().map(|v| v.as_str()),
                Some("/decode-v1" | "/render-v1" | "/parse")
            )
            || !((deployed && private) || (!deployed && local))
        {
            return Err(invalid());
        }
        let fixed = format!("http://{}/decode-v1", uri.authority().ok_or_else(invalid)?)
            .parse()
            .map_err(|_| invalid())?;
        Ok(Self(fixed))
    }
    /// Obtain only complete validated codes from the bounded private child.
    pub(super) async fn decode(
        &self,
        bytes: Bytes,
        pages: usize,
        max_codes: usize,
    ) -> Result<Decoded, Failure> {
        // reject impossible input budgets without starting a child
        if bytes.len() > MAX_PDF
            || !bytes.starts_with(b"%PDF-")
            || !(1..=MAX_PAGES).contains(&pages)
            || !(1..=MAX_CODES).contains(&max_codes)
        {
            return Err(Failure::Invalid);
        }
        let authority = self.0.authority().ok_or(Failure::Temporary)?;
        let port = authority.port_u16().ok_or(Failure::Temporary)?;
        timeout(Duration::from_secs(15), async {
            let socket = tokio::net::TcpStream::connect((authority.host(), port))
                .await
                .map_err(|_| Failure::Temporary)?;
            let (mut sender, connection) =
                hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(socket))
                    .await
                    .map_err(|_| Failure::Temporary)?;
            let _driver = AbortDriver(tokio::spawn(async move {
                let _ = connection.await;
            }));
            let request = Request::post("/decode-v1")
                .header(header::HOST, authority.as_str())
                .header(header::CONNECTION, "close")
                .header(header::CONTENT_TYPE, "application/pdf")
                .header("x-ferry-ticket-pdf-max-pages", pages.to_string())
                .header("x-ferry-ticket-pdf-max-codes", max_codes.to_string())
                .header("x-ferry-ticket-pdf-timeout-ms", "15000")
                .body(Full::new(bytes))
                .map_err(|_| Failure::Temporary)?;
            let response = sender
                .send_request(request)
                .await
                .map_err(|_| Failure::Temporary)?;
            match response.status() {
                StatusCode::OK => {}
                StatusCode::UNPROCESSABLE_ENTITY => return Err(Failure::Invalid),
                _ => return Err(Failure::Temporary),
            }
            // a legacy image response or encoded response cannot become a code result
            if response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                != Some(super::ticket_pdf_codec::MEDIA)
                || response.headers().contains_key(header::CONTENT_ENCODING)
            {
                return Err(Failure::Temporary);
            }
            let raw = collect(
                response.into_body(),
                super::ticket_pdf_codec::max_reply(max_codes),
                Instant::now() + Duration::from_secs(3),
            )
            .await
            .map_err(|_| Failure::Temporary)?;
            super::ticket_pdf_codec::decode(&raw, pages, max_codes)
        })
        .await
        .map_err(|_| Failure::Temporary)?
    }
}

struct AbortDriver(tokio::task::JoinHandle<()>);
impl Drop for AbortDriver {
    /// Close the connection driver when a caller cancels or exhausts its deadline.
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Collect only DATA frames within a fixed deadline and byte budget.
pub(super) async fn collect(
    mut body: Incoming,
    limit: usize,
    deadline: Instant,
) -> Result<Bytes, Failure> {
    let mut bytes = BytesMut::new();
    // account every frame before growing the body buffer
    while let Some(frame) = timeout_at(deadline, body.frame())
        .await
        .map_err(|_| Failure::Temporary)?
    {
        let data = frame
            .map_err(|_| Failure::Temporary)?
            .into_data()
            .map_err(|_| Failure::Invalid)?;
        // reject a frame if its bytes would overrun the route budget
        if data.len() > limit.saturating_sub(bytes.len()) {
            return Err(Failure::Invalid);
        }
        bytes.extend_from_slice(&data);
    }
    Ok(bytes.freeze())
}

pub(super) struct Upload {
    parser: Parser,
    pool: Pool,
    budget: std::sync::Mutex<MemoryLimiter<()>>,
    slot: Semaphore,
    started: Instant,
}
impl Upload {
    /// Configure synchronous uploads independently of mail processing authority.
    pub(super) fn configure(
        deployed: bool,
        fixture: bool,
        mail: Option<&Parser>,
        database: Option<&ReadinessDatabase>,
    ) -> io::Result<Option<Self>> {
        match env::var("TICKET_PDF_UPLOAD_ENABLED").as_deref() {
            Ok("1") => {}
            Ok("0") | Err(env::VarError::NotPresent) => return Ok(None),
            _ => return Err(io::Error::other("invalid ticket PDF upload gate")),
        }
        let parser = Parser::configure("TICKET_PDF_UPLOAD_URL", deployed)?
            .or_else(|| fixture.then(|| mail.cloned()).flatten())
            .ok_or_else(|| io::Error::other("ticket PDF upload requires private renderer"))?;
        // public uploads cannot consume mail rendering capacity
        if !fixture && mail.is_some_and(|other| other == &parser) {
            return Err(io::Error::other(
                "ticket PDF upload requires separate renderer capacity",
            ));
        }
        let database =
            database.ok_or_else(|| io::Error::other("ticket PDF upload requires database"))?;
        Ok(Some(Self {
            parser,
            pool: database.pool(1),
            budget: std::sync::Mutex::new(MemoryLimiter::new(UPLOAD_POLICY, None)),
            slot: Semaphore::new(1),
            started: Instant::now(),
        }))
    }
    /// Close wallet sessions after admitted HTTP work has drained.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
    /// Authenticate before collecting bytes and report only committed wallet additions.
    pub(super) async fn parse(
        &self,
        request: &Request<()>,
        incoming: Incoming,
        auth: &FeatureAuth,
        database: &ReadinessDatabase,
        origin: &str,
        admission: &AtomicBool,
    ) -> Reply {
        let deadline = Instant::now() + Duration::from_secs(40);
        let url = format!("{origin}{UPLOAD_PATH}");
        let decision = timeout(
            Duration::from_secs(6),
            auth.authorize_ticket_wallet(database, auth_input(request, &url)),
        )
        .await;
        let user = match decision {
            Ok(Ok(AuthDecision::User(user))) => user,
            Ok(Err(error)) => return auth_error(error),
            _ => return super::wallet_reply(StatusCode::UNAUTHORIZED, Some("unauthorized"), None),
        };
        let subject = user.subject().to_owned();
        let declared = match upload_head(request) {
            Ok(size) => size,
            Err((status, code)) => return super::wallet_reply(status, Some(code), None),
        };
        let Ok(_permit) = self.slot.try_acquire() else {
            return super::wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_pdf_unavailable"),
                None,
            );
        };
        let limited = self.budget.lock().map_or(true, |mut budget| {
            budget
                .hit(
                    (),
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                )
                .is_blocked()
        });
        // charge all authenticated attempts before collecting the document
        if limited {
            let mut response = super::wallet_reply(
                StatusCode::TOO_MANY_REQUESTS,
                Some("ticket_pdf_rate_limited"),
                None,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
            return response;
        }
        let bytes = match collect(
            incoming,
            declared.unwrap_or(MAX_PDF),
            (Instant::now() + Duration::from_secs(12)).min(deadline - Duration::from_secs(22)),
        )
        .await
        {
            Ok(bytes) if declared.is_none_or(|size| size == bytes.len()) => bytes,
            Ok(_) => {
                return super::wallet_reply(
                    StatusCode::BAD_REQUEST,
                    Some("invalid_ticket_pdf"),
                    None,
                );
            }
            Err(Failure::Invalid) => {
                return super::wallet_reply(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Some("ticket_pdf_too_large"),
                    None,
                );
            }
            Err(Failure::Temporary) => {
                return super::wallet_reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    Some("ticket_pdf_unavailable"),
                    None,
                );
            }
        };
        let decoded = match timeout_at(
            deadline - Duration::from_secs(7),
            self.parser.decode(bytes, MAX_PAGES, MAX_CODES),
        )
        .await
        {
            Ok(Ok(value)) => value,
            Ok(Err(Failure::Invalid)) => {
                return super::wallet_reply(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Some("unsupported_ticket_pdf"),
                    None,
                );
            }
            _ => {
                return super::wallet_reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    Some("ticket_pdf_unavailable"),
                    None,
                );
            }
        };
        let finish =
            (Instant::now() + Duration::from_secs(5)).min(deadline - Duration::from_secs(2));
        // a document without codes changes nothing and needs no account transaction
        let outcome = if decoded.codes.is_empty() {
            Ok(Ok(0))
        } else {
            timeout_at(finish, async {
            let mut nonce = [0_u8; 16];
            SystemRandom::new().fill(&mut nonce).map_err(|_| ())?;
            let lease=self.pool.checkout().await.ok_or(())?;
            lease.client().batch_execute("BEGIN; SET LOCAL statement_timeout='2s'; SET LOCAL idle_in_transaction_session_timeout='5s'").await.map_err(|_|())?;
            let hash=hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256,auth.revocation_secret()),subject.as_bytes());
            let hash=hash.as_ref().try_into().map_err(|_|())?;
            let (first,second)=ferry_application::http::application_revocation::subject_authorization_lock_keys(hash);
            lease.client().query("SELECT pg_advisory_xact_lock($1,$2)",&[&first,&second]).await.map_err(|_|())?;
            // revalidate the actual session under the account deletion fence before any wallet write
            let fresh=auth.authorize_ticket_wallet(database,auth_input(request,&url)).await.map_err(|_|())?;
            if !admission.load(Ordering::Acquire) || !matches!(fresh,AuthDecision::User(ref current) if current.subject()==subject) { return Err(()); }
            let operation=format!("pdf:{}",nonce.iter().map(|byte|format!("{byte:02x}")).collect::<String>());
            let added=super::ticket_wallet::add_uploaded(lease.client(),&subject,&operation,&decoded.codes).await.map_err(|_|())?;
            // no publication starts after observing shutdown
            if !admission.load(Ordering::Acquire) { return Err(()); }
            lease.client().batch_execute("COMMIT").await.map_err(|_|())?;
            self.pool.release(lease);
            Ok::<usize,()>(added)
            })
            .await
        };
        match outcome {
            Ok(Ok(added)) => {
                let mut reply = super::wallet_reply(StatusCode::OK, None, None);
                *reply.body_mut() = super::buffered_body(Bytes::from(
                    serde_json::json!({"body":{
                        "pageCount": decoded.pages,
                        "tickets": decoded.codes,
                        "added": added,
                        "partial": decoded.partial,
                    }})
                    .to_string(),
                ));
                reply.headers_mut().insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static("application/json"),
                );
                reply
            }
            _ => super::wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_pdf_unavailable"),
                None,
            ),
        }
    }
}

/// Bind bearer and proof headers only to an approved fixed ticket image url.
pub(super) fn auth_input<'a>(request: &'a Request<()>, url: &'a str) -> AuthInput<'a> {
    AuthInput {
        authorization: super::header_text(request.headers(), "authorization"),
        dpop_proof: super::header_text(request.headers(), "dpop"),
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: request.method().as_str(),
        request_url: url,
    }
}

/// Preserve proof challenges without leaking authentication internals.
pub(super) fn auth_error(error: AuthFailure<FeatureAuthFailure>) -> Reply {
    use ferry_application::http::api_policy::{ApiClass, ResponseStage, api_error};
    let (AuthFailure::Validation(error) | AuthFailure::Revocation(error)) = error;
    let error = api_error(
        ApiClass::Authenticated,
        ResponseStage::AfterApiWrapper,
        error.hints(),
    );
    let mut result = super::wallet_reply(
        StatusCode::from_u16(error.status).unwrap_or(StatusCode::UNAUTHORIZED),
        Some(error.code.wire()),
        None,
    );
    // browsers need the same proof challenge as other account routes
    if let Some(value) = error
        .www_authenticate
        .and_then(|value| header::HeaderValue::from_str(value).ok())
    {
        result.headers_mut().insert(header::WWW_AUTHENTICATE, value);
        result.headers_mut().insert(
            "access-control-expose-headers",
            header::HeaderValue::from_static("WWW-Authenticate"),
        );
    }
    result
}

/// Allow raw PDF only, rejecting oversized declared lengths before reading.
fn upload_head(request: &Request<()>) -> Result<Option<usize>, (StatusCode, &'static str)> {
    let headers = request.headers();
    // no content decoding or multipart processing belongs on this route
    if headers.get_all(header::CONTENT_TYPE).iter().count() != 1
        || super::header_text(headers, "content-type") != Some("application/pdf")
        || headers.contains_key(header::CONTENT_ENCODING)
    {
        return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_ticket_pdf"));
    }
    // allow a streamed request only under the same maximum and deadline
    if !headers.contains_key(header::CONTENT_LENGTH) {
        return Ok(None);
    }
    let Some(length) =
        super::header_text(headers, "content-length").and_then(|value| value.parse::<u64>().ok())
    else {
        return Err((StatusCode::BAD_REQUEST, "invalid_ticket_pdf"));
    };
    // keep the body-size limit identical for public and email transports
    if length > MAX_PDF as u64 {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "ticket_pdf_too_large"));
    }
    Ok(Some(length as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Only reviewed private renderer locations and known legacy config normalize.
    #[test]
    fn renderer_origin_is_fixed() {
        assert!(Parser::from_uri("http://127.0.0.1:8080/decode-v1", false).is_ok());
        // earlier image and extraction configuration reaches only the decoder
        for legacy in ["/parse", "/render-v1"] {
            assert_eq!(
                Parser::from_uri(&format!("http://127.0.0.1:8080{legacy}"), false)
                    .unwrap()
                    .0
                    .path(),
                "/decode-v1"
            );
        }
        assert!(
            Parser::from_uri("http://ticket-pdf.example.internal:8080/decode-v1", true).is_ok()
        );
        // arbitrary destinations and suffixes cannot reach the worker
        for uri in [
            "http://127.0.0.1:8080/decode-v1?next=/",
            "http://user@127.0.0.1:8080/decode-v1",
            "http://example.com:8080/decode-v1",
        ] {
            assert!(Parser::from_uri(uri, false).is_err());
        }
    }
    /// Reject unsupported media and oversized declarations before reading.
    #[test]
    fn upload_head_is_bounded() {
        let request = Request::post(UPLOAD_PATH).body(()).unwrap();
        assert_eq!(
            upload_head(&request).unwrap_err().0,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        let request = Request::post(UPLOAD_PATH)
            .header("content-type", "application/pdf")
            .header("content-length", (MAX_PDF + 1).to_string())
            .body(())
            .unwrap();
        assert_eq!(
            upload_head(&request).unwrap_err().0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
}
