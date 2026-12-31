//! Fixed-origin Forward Email receipt sending and alias-scoped reconciliation.

use super::production_http;
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::{Bytes, BytesMut};
use http_body_util::{BodyExt, Full};
use hyper::{
    Method, Request, StatusCode,
    body::Body,
    header::{self, HeaderValue},
};
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use serde::{Deserialize, Serialize};
use std::{
    env, io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

const HOST: &str = "api.forwardemail.net";
const EMAILS_PATH: &str = "/v1/emails";
const FIXED_FROM: &str = "tickets@ferry.fyi";
const PASSWORD_ENV: &str = "TICKET_EMAIL_FORWARD_EMAIL_PASSWORD";
const MAX_MIME: usize = 30 * 1024 * 1024;
const MAX_API_JSON: usize = 40 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(20);

pub(super) struct Provider {
    authorization: HeaderValue,
    tls: TlsConnector,
    fixture_endpoint: Option<SocketAddr>,
    auth_pause_until: AtomicU64,
}

pub(super) enum SendResult {
    Accepted(String),
    Rejected,
    Retry,
    Unknown,
}

pub(super) struct Delivery {
    pub provider_id: String,
    pub state: &'static str,
}

#[derive(Serialize)]
struct RawSubmission<'a> {
    raw: &'a str,
}

#[derive(Deserialize)]
struct EmailRecord<'a> {
    id: &'a str,
    #[serde(rename = "messageId")]
    message_id: &'a str,
    status: &'a str,
    #[serde(borrow)]
    envelope: Envelope<'a>,
    #[serde(default, borrow)]
    accepted: Vec<&'a str>,
}

#[derive(Deserialize)]
struct Envelope<'a> {
    from: &'a str,
    #[serde(borrow)]
    to: Vec<&'a str>,
}

impl Provider {
    /// read only the configured ticket alias password
    pub(super) fn configure() -> io::Result<Self> {
        let password = env::var(PASSWORD_ENV).map_err(|_| invalid())?;
        let roots = production_http::load_system_roots().map_err(|_| invalid())?;
        Self::with_roots(&password, roots)
    }

    /// bind the disposable provider to a synthetic password and explicit loopback peer
    pub(super) fn fixture(endpoint: SocketAddr, roots: RootCertStore) -> io::Result<Self> {
        // a fixture may never resolve or contact a real provider endpoint
        if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
            return Err(invalid());
        }
        let mut provider = Self::with_roots("synthetic alias password", roots)?;
        provider.fixture_endpoint = Some(endpoint);
        Ok(provider)
    }

    /// bind the alias credential to verified tls transport
    fn with_roots(password: &str, roots: RootCertStore) -> io::Result<Self> {
        // accept one bounded provider-generated password
        if password.is_empty()
            || password.len() > 512
            || password.trim() != password
            || !password.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
            || roots.is_empty()
        {
            return Err(invalid());
        }
        let mut authorization = HeaderValue::from_str(&format!(
            "Basic {}",
            STANDARD.encode(format!("{FIXED_FROM}:{password}"))
        ))
        .map_err(|_| invalid())?;
        authorization.set_sensitive(true);
        let tls =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| invalid())?
                .with_root_certificates(roots)
                .with_no_client_auth();
        Ok(Self {
            authorization,
            tls: TlsConnector::from(Arc::new(tls)),
            fixture_endpoint: None,
            auth_pause_until: AtomicU64::new(0),
        })
    }

    /// avoid retrying every queued recipient during an alias credential outage
    pub(super) fn permits_sending(&self) -> bool {
        self.auth_pause_until.load(Ordering::Relaxed) <= now_seconds()
    }

    /// preserve pending work and expose only fixed authorization failure evidence
    fn observe_authorization(&self, status: StatusCode) {
        // a verified authentication rejection proves the request was not queued
        if status == StatusCode::UNAUTHORIZED {
            self.auth_pause_until
                .store(now_seconds().saturating_add(300), Ordering::Relaxed);
            eprintln!("ticket email provider authorization unavailable; submissions paused");
        }
    }

    /// submit one authorized receipt without automatic transport replay
    pub(super) async fn send(&self, address: &str, attempt: &str, message: Vec<u8>) -> SendResult {
        // retain queued work while the provider credential is unavailable
        if !self.permits_sending() {
            return SendResult::Retry;
        }
        let Some((request, message_id)) = self.submission(address, attempt, &message) else {
            return SendResult::Rejected;
        };
        drop(message);
        let Ok((status, data)) = self.exchange(request).await else {
            return SendResult::Unknown;
        };
        send_outcome(status, &data, &message_id, address)
    }

    /// reconcile one persisted provider id or a deterministic unknown attempt
    pub(super) async fn status(
        &self,
        provider_id: Option<&str>,
        attempt: &str,
        address: &str,
    ) -> Result<Option<Delivery>, ()> {
        // use the same alias authorization cooldown for read-only polling
        if !self.permits_sending() {
            return Err(());
        }
        let (request, message_id) = self.status_request(provider_id, attempt, address)?;
        let (status, data) = self.exchange(request).await?;
        status_outcome(status, &data, provider_id, &message_id, address)
    }

    /// keep the mime body intact and add a stable lookup id
    fn submission(
        &self,
        address: &str,
        attempt: &str,
        message: &[u8],
    ) -> Option<(Request<Full<Bytes>>, String)> {
        let message_id = attempt_message_id(attempt)?;
        let head = format!("From: {FIXED_FROM}\r\nTo: {address}\r\n");
        // admit only the fixed wrapping sender and validated destination
        if !valid_recipient(address) || !message.starts_with(head.as_bytes()) {
            return None;
        }
        let text = std::str::from_utf8(message).ok()?;
        let text = format!("Message-ID: <{message_id}>\r\n{text}");
        // bound both mime and serialized request bytes
        if text.len() > MAX_MIME {
            return None;
        }
        let body = serde_json::to_vec(&RawSubmission { raw: &text }).ok()?;
        // avoid crossing the provider json allowance
        if body.len() > MAX_API_JSON {
            return None;
        }
        Some((
            self.request(Method::POST, EMAILS_PATH, Bytes::from(body))
                .ok()?,
            message_id,
        ))
    }

    /// choose a closed path without accepting arbitrary provider urls
    fn status_request(
        &self,
        provider_id: Option<&str>,
        attempt: &str,
        address: &str,
    ) -> Result<(Request<Full<Bytes>>, String), ()> {
        let message_id = attempt_message_id(attempt).ok_or(())?;
        // reject mismatched ownership inputs before requesting the provider
        if !valid_recipient(address) || provider_id.is_some_and(|id| !valid_provider_id(id)) {
            return Err(());
        }
        let escaped_id;
        let lookup = match provider_id {
            Some(id) => id,
            None => {
                escaped_id = message_id.replace('@', "%40");
                escaped_id.as_str()
            }
        };
        let path = format!("{EMAILS_PATH}/{lookup}");
        Ok((self.request(Method::GET, &path, Bytes::new())?, message_id))
    }

    /// build fixed-host requests without ambient credentials
    fn request(&self, method: Method, path: &str, body: Bytes) -> Result<Request<Full<Bytes>>, ()> {
        let mut request = Request::builder()
            .method(method.clone())
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::AUTHORIZATION, self.authorization.clone())
            .header(header::ACCEPT, "application/json")
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::CONNECTION, "close");
        // send a representation only for the create endpoint
        if method == Method::POST {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        request.body(Full::new(body)).map_err(|_| ())
    }

    /// send exactly one https request to the fixed provider or the isolated fixture
    async fn exchange(&self, request: Request<Full<Bytes>>) -> Result<(StatusCode, Bytes), ()> {
        timeout(DEADLINE, async {
            let socket = match self.fixture_endpoint {
                Some(endpoint) => tokio::net::TcpStream::connect(endpoint).await,
                None => tokio::net::TcpStream::connect((HOST, 443)).await,
            }
            .map_err(|_| ())?;
            self.exchange_on(socket, ServerName::try_from(HOST).map_err(|_| ())?, request)
                .await
        })
        .await
        .map_err(|_| ())?
    }

    /// hold bounded response bytes only until the typed result is decoded
    async fn exchange_on(
        &self,
        socket: tokio::net::TcpStream,
        server_name: ServerName<'static>,
        request: Request<Full<Bytes>>,
    ) -> Result<(StatusCode, Bytes), ()> {
        let tls = self
            .tls
            .connect(server_name, socket)
            .await
            .map_err(|_| ())?;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tls))
                .await
                .map_err(|_| ())?;
        let _driver = Driver(tokio::spawn(async move {
            let _ = connection.await;
        }));
        let response = sender.send_request(request).await.map_err(|_| ())?;
        let status = response.status();
        self.observe_authorization(status);
        // never collect private or unbounded provider error bodies
        if !status.is_success() {
            return Ok((status, Bytes::new()));
        }
        // reject unexpected encodings and known oversized representations
        if response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|encoding| encoding != "identity")
            || response
                .body()
                .size_hint()
                .upper()
                .is_some_and(|size| size > MAX_API_JSON as u64)
        {
            return Err(());
        }
        let mut incoming = response.into_body();
        let mut bytes = BytesMut::new();
        // cap the stream since the api echoes the full message
        while let Some(frame) = incoming.frame().await {
            let chunk = frame.map_err(|_| ())?.into_data().map_err(|_| ())?;
            // reject over-limit responses without parsing them
            if chunk.len() > MAX_API_JSON.saturating_sub(bytes.len()) {
                return Err(());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, bytes.freeze()))
    }
}

/// keep transport closures independent of caller cancellation
struct Driver(tokio::task::JoinHandle<()>);

impl Drop for Driver {
    /// close the connection on expiry or completion
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// read a monotonic-enough wall interval only for retry admission
fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// recognize only explicit provider outcomes
fn send_outcome(status: StatusCode, data: &[u8], message_id: &str, address: &str) -> SendResult {
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::UNAUTHORIZED => SendResult::Retry,
        StatusCode::PAYLOAD_TOO_LARGE | StatusCode::UNPROCESSABLE_ENTITY => SendResult::Rejected,
        status if status.is_success() => matching_record(data, None, message_id, address)
            .map_or(SendResult::Unknown, |record| {
                SendResult::Accepted(record.id.to_owned())
            }),
        // a bad request can also mean the same message was already queued
        _ => SendResult::Unknown,
    }
}

/// settle smtp acceptance and failure from the matching recipient record
fn status_outcome(
    status: StatusCode,
    data: &[u8],
    provider_id: Option<&str>,
    message_id: &str,
    address: &str,
) -> Result<Option<Delivery>, ()> {
    // a missing or expired record is not proof of failure
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    // retry reconciliation only without resending
    if !status.is_success() {
        return Err(());
    }
    let record = matching_record(data, provider_id, message_id, address).ok_or(())?;
    let state = match record.status {
        "pending" | "queued" | "deferred" => "accepted",
        // the provider lowercases accepted recipients, not the original envelope
        "sent" if matches!(record.accepted.as_slice(), [recipient] if recipient.eq_ignore_ascii_case(address)) => {
            "delivered"
        }
        "bounced" | "rejected" if record.accepted.is_empty() => "failed",
        // a contradictory or mixed single-recipient record is inconclusive
        _ => return Err(()),
    };
    Ok(Some(Delivery {
        provider_id: record.id.to_owned(),
        state,
    }))
}

/// require provider evidence to match the attempt and exact envelope
fn matching_record<'a>(
    data: &'a [u8],
    provider_id: Option<&str>,
    message_id: &str,
    address: &str,
) -> Option<EmailRecord<'a>> {
    let email: EmailRecord<'_> = serde_json::from_slice(data).ok()?;
    (valid_provider_id(email.id)
        && provider_id.is_none_or(|id| id == email.id)
        && email.message_id == message_id
        && email.envelope.from == FIXED_FROM
        && email.envelope.to.as_slice() == [address])
    .then_some(email)
}

/// derive an opaque lookup id without exposing receipt content
fn attempt_message_id(attempt: &str) -> Option<String> {
    (attempt.len() == 64
        && attempt
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    .then(|| format!("ticket-receipt-{attempt}@ferry.fyi"))
}

/// accept only path-safe provider identifiers
fn valid_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// require one canonical recipient different from the ticket alias
fn valid_recipient(address: &str) -> bool {
    super::ticket_email::canonical_address(address).as_deref() == Some(address)
        && !address.eq_ignore_ascii_case(FIXED_FROM)
}

/// avoid exposing credential or trust details on startup
fn invalid() -> io::Error {
    io::Error::other("invalid ticket email Forward Email configuration")
}

/// build the fixed reply for a forwarded receipt needing attention
pub(super) fn import_notice(address: &str, import_state: &str) -> Option<Vec<u8>> {
    // reuse the provider's final recipient validation
    if !valid_recipient(address) {
        return None;
    }
    let retry = "\r\nIf you forward a receipt again, include the original PDF attachments and send\r\nfrom the email address verified on your Ferry FYI account.\r\n";
    // describe the durable disposition without claiming a wallet write
    let (subject, explanation, forwarding_help) = match import_state {
        "unsupported" => (
            "Could not import your Wave2Go tickets",
            "We could not read any ticket codes in the Wave2Go email you forwarded.",
            retry,
        ),
        "partial" => (
            "Some Wave2Go tickets could not be read",
            "We could read some ticket codes in the Wave2Go email you forwarded, but could not read them all.",
            retry,
        ),
        "complete" => (
            "Check your Ferry FYI account to import your tickets",
            "We read the ticket codes from your Wave2Go email, but could not match\r\nthe forwarding address to a verified Ferry FYI account.\r\n\r\nSign in and verify that address. Eligible tickets will import automatically\r\nafter verification. You do not need to forward this email again.\r\nIf you already verified your address, check your Tickets wallet.",
            "",
        ),
        _ => return None,
    };
    Some(
        format!(
            "From: {FIXED_FROM}\r\nTo: {address}\r\nSubject: {subject}\r\nAuto-Submitted: auto-replied\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\n{explanation}\r\n\r\nOpen Tickets in Ferry FYI to check your wallet or upload the original Wave2Go PDF.\r\nhttps://ferry.fyi/tickets\r\n{forwarding_help}"
        )
        .into_bytes(),
    )
}

/// build one bounded wrapping email without changing original receipt bytes
pub(super) fn original_receipt(address: &str, raw: &[u8], erase: Option<&str>) -> Option<Vec<u8>> {
    // prevent recipient and header injection in the final send boundary
    if !valid_recipient(address)
        || raw.is_empty()
        || erase.is_some_and(|token| {
            token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return None;
    }
    // bound the original before allocating its encoded representation
    if raw.len() > 20 * 1024 * 1024 {
        return None;
    }
    let mut text = format!(
        "From: {FIXED_FROM}\r\nTo: {address}\r\nSubject: Your Wave2Go receipt\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"ferry-fyi-original-receipt\"\r\n\r\n--ferry-fyi-original-receipt\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\nYour original Wave2Go email and tickets are attached.\r\nSign up or verify your Ferry FYI email to associate eligible PDF pages:\r\nhttps://ferry.fyi/tickets\r\n"
    );
    // use a fragment so the erasure capability never appears in request paths
    if let Some(token) = erase {
        text.push_str(&format!("\r\nRemove retained email material from Ferry FYI:\r\nhttps://ferry.fyi/ticket-email-erase#erase-email-tickets={token}\r\n"));
    }
    text.push_str("\r\n--ferry-fyi-original-receipt\r\nContent-Type: application/octet-stream; name=\"original-wave2go-receipt.eml\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"original-wave2go-receipt.eml\"\r\n\r\n");
    let mut output = text.into_bytes();
    let encoded = STANDARD.encode(raw);
    // base64 lines stay within mime and provider limits
    for line in encoded.as_bytes().chunks(76) {
        output.extend_from_slice(line);
        output.extend_from_slice(b"\r\n");
    }
    output.extend_from_slice(b"--ferry-fyi-original-receipt--\r\n");
    (output.len() <= MAX_MIME).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD_NO_PAD;

    #[test]
    /// preserve the exact original message through the wrapper encoding
    fn original_receipt_round_trips() {
        let raw = b"From: fixture@example.test\r\n\r\nsynthetic receipt\r\n";
        let output = original_receipt("Customer@example.test", raw, Some(&"b".repeat(64))).unwrap();
        let text = std::str::from_utf8(&output).unwrap();
        assert_eq!(
            text.matches("filename=\"original-wave2go-receipt.eml\"")
                .count(),
            1
        );
        let encoded = text
            .split("filename=\"original-wave2go-receipt.eml\"\r\n\r\n")
            .nth(1)
            .unwrap()
            .split("--ferry-fyi-original-receipt--")
            .next()
            .unwrap();
        assert_eq!(STANDARD.decode(encoded.replace("\r\n", "")).unwrap(), raw);
        assert!(
            original_receipt(
                "victim@example.test\r\nBcc: intruder@example.test",
                raw,
                None
            )
            .is_none()
        );
        assert!(original_receipt(FIXED_FROM, raw, None).is_none());
    }

    const RECIPIENT: &str = "Customer@example.test";
    const PROVIDER_ID: &str = "mail_opaque-123";

    #[test]
    /// keep error replies plain, actionable and scoped to a valid recipient
    fn import_notice_is_a_fixed_reply() {
        // check the distinct notices for missing codes, partial results and verification
        for (state, status_text) in [
            ("unsupported", "any ticket codes"),
            ("partial", "some ticket codes"),
            ("complete", "could not match"),
        ] {
            let raw = import_notice(RECIPIENT, state).unwrap();
            let message = String::from_utf8(raw).unwrap();
            let (head, body) = message.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with(&format!("From: {FIXED_FROM}\r\nTo: {RECIPIENT}\r\n")));
            assert!(head.contains("\r\nAuto-Submitted: auto-replied\r\n"));
            assert!(head.contains("\r\nContent-Type: text/plain; charset=utf-8\r\n"));
            assert!(!head.contains("Content-Disposition:"));
            assert!(body.contains(status_text));
            assert!(body.contains("https://ferry.fyi/tickets\r\n"));
            assert_eq!(
                body.contains("You do not need to forward this email again."),
                state == "complete"
            );
            assert_eq!(
                body.contains("If you forward a receipt again"),
                state != "complete"
            );
        }
        assert!(import_notice("mail@example.test\r\nBcc: other@example.test", "partial").is_none());
        assert!(import_notice(FIXED_FROM, "partial").is_none());
        assert!(import_notice(RECIPIENT, "queued").is_none());
    }

    /// emit an isolated provider record with synthetic values
    fn record(attempt: &str, status: &str, accepted: &[&str], recipient: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "id": PROVIDER_ID,
            "messageId": attempt_message_id(attempt).unwrap(),
            "status": status,
            "envelope": { "from": FIXED_FROM, "to": [recipient] },
            "accepted": accepted,
            "message": "synthetic echoed private content",
        }))
        .unwrap()
    }

    #[test]
    /// never turn uncertain outcomes into a duplicate send
    fn create_status_is_conservative() {
        let attempt = "a".repeat(64);
        let message_id = attempt_message_id(&attempt).unwrap();
        let data = record(&attempt, "queued", &[], RECIPIENT);
        assert!(matches!(
            send_outcome(StatusCode::OK, &data, &message_id, RECIPIENT),
            SendResult::Accepted(id) if id == PROVIDER_ID
        ));
        assert!(matches!(
            send_outcome(StatusCode::OK, b"{}", &message_id, RECIPIENT),
            SendResult::Unknown
        ));
        // treat a possible duplicate response as inconclusive
        for status in [
            StatusCode::BAD_REQUEST,
            StatusCode::FORBIDDEN,
            StatusCode::CONFLICT,
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::BAD_GATEWAY,
            StatusCode::TEMPORARY_REDIRECT,
        ] {
            assert!(matches!(
                send_outcome(status, &[], &message_id, RECIPIENT),
                SendResult::Unknown
            ));
        }
        assert!(matches!(
            send_outcome(StatusCode::TOO_MANY_REQUESTS, &[], &message_id, RECIPIENT),
            SendResult::Retry
        ));
        assert!(matches!(
            send_outcome(StatusCode::UNAUTHORIZED, &[], &message_id, RECIPIENT),
            SendResult::Retry
        ));
        assert!(attempt_message_id("../../malicious").is_none());
        assert!(!valid_provider_id("../unauthorized"));
    }

    #[test]
    /// reconcile only one matching destination and attempt
    fn poll_requires_exact_envelope_and_matching_evidence() {
        let attempt = "b".repeat(64);
        let message_id = attempt_message_id(&attempt).unwrap();
        // map authenticated provider statuses without inventing delivery
        for (status, expected, accepted) in [
            ("pending", "accepted", &[][..]),
            ("queued", "accepted", &[][..]),
            ("deferred", "accepted", &[][..]),
            ("sent", "delivered", &["customer@example.test"][..]),
            ("bounced", "failed", &[][..]),
            ("rejected", "failed", &[][..]),
        ] {
            let data = record(&attempt, status, accepted, RECIPIENT);
            let result = status_outcome(
                StatusCode::OK,
                &data,
                Some(PROVIDER_ID),
                &message_id,
                RECIPIENT,
            )
            .unwrap()
            .unwrap();
            assert_eq!(result.provider_id, PROVIDER_ID);
            assert_eq!(result.state, expected);
        }
        // reject a different mailbox even if only local-part casing differs
        for data in [
            record(&attempt, "sent", &["wrong@example.test"], RECIPIENT),
            record(
                &attempt,
                "sent",
                &["customer@example.test"],
                "customer@example.test",
            ),
            record(&"c".repeat(64), "queued", &[], RECIPIENT),
            record(&attempt, "sent", &[], RECIPIENT),
            record(&attempt, "partially_sent", &[], RECIPIENT),
            record(&attempt, "bounced", &[RECIPIENT], RECIPIENT),
        ] {
            assert!(status_outcome(StatusCode::OK, &data, None, &message_id, RECIPIENT).is_err());
        }
        let data = record(&attempt, "queued", &[], RECIPIENT);
        assert!(
            status_outcome(
                StatusCode::OK,
                &data,
                Some("different"),
                &message_id,
                RECIPIENT
            )
            .is_err()
        );
        assert!(matches!(
            status_outcome(StatusCode::NOT_FOUND, &[], None, &message_id, RECIPIENT),
            Ok(None)
        ));
    }

    /// own ephemeral certificate material only for this test process
    struct FixtureFolder(std::path::PathBuf);

    impl Drop for FixtureFolder {
        /// remove only the fixture-owned directory
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// make a verified tls transport without production trust or credentials
    fn fixture_tls() -> (Provider, tokio_rustls::TlsAcceptor, FixtureFolder) {
        use ring::rand::{SecureRandom, SystemRandom};
        use rustls::pki_types::{CertificateDer, pem::PemObject};
        use std::{os::unix::fs::DirBuilderExt, path::Path, process::Command};

        let mut nonce = [0_u8; 16];
        SystemRandom::new().fill(&mut nonce).unwrap();
        let name = format!(
            "ferry-forward-email-{}",
            STANDARD_NO_PAD.encode(nonce).replace('/', "_")
        );
        let path = std::env::temp_dir().join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        let folder = FixtureFolder(path);
        let fixture_source = Path::new(env!("CARGO_MANIFEST_DIR")).join("pg_tls_smoke.py");
        let output = Command::new("python3")
            .arg("-I")
            .arg("-B")
            .arg("-c")
            .arg("import pathlib,runpy,sys; runpy.run_path(sys.argv[1])['certificates'](pathlib.Path(sys.argv[2]), 'DNS:api.forwardemail.net')")
            .arg(fixture_source)
            .arg(&folder.0)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "disposable tls certificate setup failed"
        );
        let ca = std::fs::read(folder.0.join("ca.crt")).unwrap();
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(&ca).unwrap())
            .unwrap();
        let provider = Provider::with_roots("synthetic alias password", roots).unwrap();
        let acceptor = crate::http_tls::acceptor(
            Some(&folder.0.join("server.crt")),
            Some(&folder.0.join("server.key")),
        )
        .unwrap()
        .unwrap();
        (provider, acceptor, folder)
    }

    #[test]
    /// exercise raw submit and deterministic status lookup over verified https
    fn alias_api_round_trips_over_tls() {
        use hyper::{Response, service::service_fn};
        use hyper_util::rt::TokioIo;
        use std::convert::Infallible;

        let (provider, acceptor, _folder) = fixture_tls();
        // preserve queued receipts and suppress repeated credential failures
        provider.observe_authorization(StatusCode::UNAUTHORIZED);
        assert!(!provider.permits_sending());
        provider.auth_pause_until.store(0, Ordering::Relaxed);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let attempt = "f".repeat(64);
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local_address = listener.local_addr().unwrap();
            let provider_response = record(&attempt, "sent", &["customer@example.test"], RECIPIENT);
            let original = b"From: fixture@example.test\r\n\r\n\x00\xff\r\n";
            let receipt = original_receipt(RECIPIENT, original, None).unwrap();
            let (post, message_id) = provider.submission(RECIPIENT, &attempt, &receipt).unwrap();
            let (get, lookup_id) = provider.status_request(None, &attempt, RECIPIENT).unwrap();
            assert_eq!(message_id, lookup_id);
            let expected_raw = format!(
                "Message-ID: <{message_id}>\r\n{}",
                std::str::from_utf8(&receipt).unwrap()
            );
            let expected_get = format!("{EMAILS_PATH}/{}", message_id.replace('@', "%40"));
            let finished = tokio::spawn(async move {
                // make the provider see precisely two fixed operations
                for expected in [Method::POST, Method::GET] {
                    let socket = listener.accept().await.unwrap().0;
                    let tls = acceptor.accept(socket).await.unwrap();
                    let expected_raw = expected_raw.clone();
                    let expected_get = expected_get.clone();
                    let data = provider_response.clone();
                    let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                        let raw = expected_raw.clone();
                        let path = expected_get.clone();
                        let data = data.clone();
                        let method = expected.clone();
                        async move {
                            assert_eq!(request.method(), method);
                            assert_eq!(request.headers()[header::HOST], HOST);
                            assert_eq!(
                                request.headers()[header::AUTHORIZATION],
                                format!(
                                    "Basic {}",
                                    STANDARD.encode("tickets@ferry.fyi:synthetic alias password")
                                )
                            );
                            let request_path = request.uri().path().to_owned();
                            let body = request.into_body().collect().await.unwrap().to_bytes();
                            // verify outbound mime bytes and closed lookup path
                            if method == Method::POST {
                                assert_eq!(request_path, EMAILS_PATH);
                                let value: serde_json::Value =
                                    serde_json::from_slice(&body).unwrap();
                                assert_eq!(value, serde_json::json!({ "raw": raw }));
                            } else {
                                assert_eq!(request_path, path);
                                assert!(body.is_empty());
                            }
                            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(data))))
                        }
                    });
                    hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(tls), service)
                        .await
                        .unwrap();
                }
            });
            let wire_post = provider
                .exchange_on(
                    tokio::net::TcpStream::connect(local_address).await.unwrap(),
                    ServerName::try_from(HOST).unwrap(),
                    post,
                )
                .await
                .unwrap();
            assert!(matches!(
                send_outcome(wire_post.0, &wire_post.1, &message_id, RECIPIENT),
                SendResult::Accepted(id) if id == PROVIDER_ID
            ));
            let wire_get = provider
                .exchange_on(
                    tokio::net::TcpStream::connect(local_address).await.unwrap(),
                    ServerName::try_from(HOST).unwrap(),
                    get,
                )
                .await
                .unwrap();
            assert_eq!(
                status_outcome(wire_get.0, &wire_get.1, None, &message_id, RECIPIENT)
                    .unwrap()
                    .unwrap()
                    .state,
                "delivered"
            );
            finished.await.unwrap();
        });
    }
}
