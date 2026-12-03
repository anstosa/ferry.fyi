//! Hold the common WSF JSON request boundary without selecting an HTTP runtime.
//!
//! URL handling deliberately covers the current fixed ASCII origin, ordinary optional
//! userinfo/port authority, and UTF-8 path forms consumed by Ferry FYI. Inputs needing full
//! WHATWG control-character or non-ASCII-host preprocessing fail closed before handoff.

use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Weak},
};

/// Preserve the fixed host accepted by the current Node provider.
pub const WSF_JSON_HOST: &str = "www.wsdot.wa.gov";

/// Preserve the fixed origin used for every physical WSF JSON request.
pub const WSF_JSON_ORIGIN: &str = "https://www.wsdot.wa.gov";

/// Preserve the provider request method without selecting a client.
pub const WSF_JSON_METHOD: &str = "GET";

/// Preserve the provider response media request without selecting a client.
pub const WSF_JSON_ACCEPT: &str = "application/json";

/// Preserve the source timeout defaults while keeping environment reads outside this module.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJsonEnvironment {
    Development,
    Production,
}

/// Carry both the JavaScript timer value and an integer runtime projection.
#[derive(Clone, Copy, PartialEq)]
pub struct WsfJsonTimeout {
    requested_ms: f64,
    node_delay_ms: f64,
    delay_ms: u32,
}

impl WsfJsonTimeout {
    /// Apply the source default or an already-parsed `Number` environment override.
    pub fn for_environment(environment: WsfJsonEnvironment, override_ms: Option<f64>) -> Self {
        let default = match environment {
            WsfJsonEnvironment::Development => 5_000.0,
            WsfJsonEnvironment::Production => 10_000.0,
        };
        Self::from_number(override_ms.unwrap_or(default))
    }

    /// Reproduce Node's timeout-range normalization for an already-parsed number.
    pub fn from_number(requested_ms: f64) -> Self {
        // Node schedules invalid, sub-millisecond and overflowing delays at one millisecond
        let node_delay_ms = if !requested_ms.is_finite()
            || requested_ms < 1.0
            || requested_ms > f64::from(i32::MAX)
        {
            1.0
        } else {
            requested_ms
        };
        // expose the whole-millisecond projection required by integer timer runtimes
        let delay_ms = node_delay_ms.floor() as u32;
        Self {
            requested_ms,
            node_delay_ms,
            delay_ms,
        }
    }

    /// Return the exact number presented to the Node timeout boundary.
    pub const fn requested_ms(self) -> f64 {
        self.requested_ms
    }

    /// Return the range-normalized delay retained by Node's timeout object.
    pub const fn node_delay_ms(self) -> f64 {
        self.node_delay_ms
    }

    /// Return the conservative whole-millisecond runtime projection.
    pub const fn delay_ms(self) -> u32 {
        self.delay_ms
    }
}

impl fmt::Debug for WsfJsonTimeout {
    /// Keep timeout diagnostics explicit without reading ambient configuration.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJsonTimeout")
            .field("requested_ms", &self.requested_ms)
            .field("node_delay_ms", &self.node_delay_ms)
            .field("delay_ms", &self.delay_ms)
            .finish()
    }
}

/// Identify validation failures before any physical request can exist.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJsonRequestErrorKind {
    InvalidAbsoluteUrl,
    InvalidProtocol,
    InvalidHost,
    QueryNotAllowed,
    FragmentNotAllowed,
    InvalidPort,
    MalformedPercentEncoding,
    InvalidUtf8Encoding,
    UnsupportedUrlSyntax,
}

/// Retain only a credential-redacted rejected input for diagnostics.
#[derive(Clone, Eq, PartialEq)]
pub struct WsfJsonRequestError {
    kind: WsfJsonRequestErrorKind,
    redacted_input: String,
}

impl WsfJsonRequestError {
    /// Return the stable local validation category.
    pub const fn kind(&self) -> WsfJsonRequestErrorKind {
        self.kind
    }

    /// Return the rejected input after source-compatible query-key redaction.
    pub fn redacted_input(&self) -> &str {
        &self.redacted_input
    }
}

impl fmt::Debug for WsfJsonRequestError {
    /// Never expose an access-code query value through debug output.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJsonRequestError")
            .field("kind", &self.kind)
            .field("redacted_input", &self.redacted_input)
            .finish()
    }
}

impl fmt::Display for WsfJsonRequestError {
    /// Match the source error shape while retaining only the redacted input.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Refused invalid WSF URL ({:?}): {}",
            self.kind, self.redacted_input
        )
    }
}

/// Carry one fully validated request for a caller-selected HTTP transport.
pub struct WsfJsonRequest {
    url: String,
    logged_url: String,
    timeout: WsfJsonTimeout,
}

impl WsfJsonRequest {
    /// Validate, normalize and credential one exact provider request.
    pub fn build(
        input: &str,
        access_code: &str,
        timeout: WsfJsonTimeout,
    ) -> Result<Self, WsfJsonRequestError> {
        let path = normalize_wsf_path(input)?;
        let mut url = String::with_capacity(
            WSF_JSON_ORIGIN.len() + path.len() + access_code.len().saturating_mul(3) + 16,
        );
        url.push_str(WSF_JSON_ORIGIN);
        url.push_str(&path);
        // the cache-flush endpoint is the only source request without a credential query
        if !path.ends_with("/cacheflushdate") {
            url.push_str("?apiaccesscode=");
            url.push_str(&encode_uri_component(access_code));
        }
        let logged_url = redact_access_code(&url);
        Ok(Self {
            url,
            logged_url,
            timeout,
        })
    }

    /// Return the exact HTTP method handed to the runtime.
    pub const fn method(&self) -> &'static str {
        WSF_JSON_METHOD
    }

    /// Return the exact response media request handed to the runtime.
    pub const fn accept(&self) -> &'static str {
        WSF_JSON_ACCEPT
    }

    /// Return the physical URL only to the selected transport boundary.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Return the credential-redacted URL for logs and telemetry.
    pub fn logged_url(&self) -> &str {
        &self.logged_url
    }

    /// Return the already-normalized timeout contract.
    pub const fn timeout(&self) -> WsfJsonTimeout {
        self.timeout
    }
}

impl fmt::Debug for WsfJsonRequest {
    /// Render only the redacted URL so access codes cannot enter debug logs.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJsonRequest")
            .field("method", &WSF_JSON_METHOD)
            .field("url", &self.logged_url)
            .field("accept", &WSF_JSON_ACCEPT)
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Preserve the three shared status flags exposed by the current provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfJsonStatus {
    core_ready: bool,
    offline: bool,
    warming: bool,
}

impl WsfJsonStatus {
    /// Construct the source module's initial status.
    pub const fn new() -> Self {
        Self {
            core_ready: false,
            offline: false,
            warming: true,
        }
    }

    /// Return whether the core WSF refresh has reached readiness.
    pub const fn core_ready(self) -> bool {
        self.core_ready
    }

    /// Return whether the latest settled provider operation was unavailable.
    pub const fn offline(self) -> bool {
        self.offline
    }

    /// Return whether startup WSF refreshes are still warming.
    pub const fn warming(self) -> bool {
        self.warming
    }

    /// Preserve the source core-readiness setter.
    pub fn set_core_ready(&mut self, ready: bool) {
        self.core_ready = ready;
    }

    /// Preserve the source warming setter.
    pub fn set_warming(&mut self, warming: bool) {
        self.warming = warming;
    }
}

impl Default for WsfJsonStatus {
    /// Use the source module's initial status as the default.
    fn default() -> Self {
        Self::new()
    }
}

/// Carry one actor-owned identity from synchronous submission to deferred delivery.
pub struct WsfJsonReceipt {
    owner: Weak<()>,
    request_id: u64,
}

/// Retain one admitted response after its headers update shared offline status.
pub struct WsfJsonBodyReceipt {
    owner: Weak<()>,
    request_id: u64,
    status: u16,
}

impl fmt::Debug for WsfJsonBodyReceipt {
    /// Hide the request generation while exposing only the public HTTP status.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJsonBodyReceipt")
            .field("status", &self.status)
            .finish()
    }
}

impl fmt::Debug for WsfJsonReceipt {
    /// Hide the request generation while keeping fixture output useful.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("WsfJsonReceipt").finish()
    }
}

/// Supply only synchronous custody transfer to the caller-selected HTTP runtime.
pub trait WsfJsonTransport {
    type Error: 'static;

    /// Copy or retain the request and own its receipt before returning success.
    ///
    /// `Ok(())` means the runtime accepted the physical attempt and will deliver the receipt
    /// only after this call returns. It schedules the request timeout and retains that timer
    /// through response-header delivery and the awaited body. The runtime clears the timer once,
    /// immediately before a terminal transport/timeout header event or any terminal body event.
    /// `Err` is a definite local refusal with no physical handoff. An uncertain already-accepted
    /// outcome must remain on the receipt delivery path.
    fn start_wsf_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJsonReceipt,
    ) -> Result<(), Self::Error>;
}

/// Keep local request construction and physical submission failures distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonStartError<E> {
    Request(WsfJsonRequestError),
    RequestIdentityExhausted,
    Transport(E),
}

/// Confirm that one physical attempt is owned by the transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use = "an accepted request remains externally pending until its receipt is delivered"]
pub struct WsfJsonRequestStarted {
    request_id: u64,
}

impl WsfJsonRequestStarted {
    /// Expose a telemetry-only identity without granting delivery authority.
    pub const fn request_id(self) -> u64 {
        self.request_id
    }
}

/// Name the deferred event without reading response bytes before receipt admission.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonDelivery<E> {
    Transport(E),
    Timeout,
    Response { status: u16 },
}

/// Name one final awaited body event without classifying errors by string content.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonBodyDelivery<E> {
    Bytes,
    Timeout,
    Body(E),
}

/// Return either a terminal source failure or separately finishable response body custody.
#[derive(Debug)]
pub enum WsfJsonHeaderOutcome<E> {
    Unavailable(WsfJsonHeaderFailure<E>),
    Body(WsfJsonBodyReceipt),
}

/// Preserve failures that settle before a response body exists.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonHeaderFailure<E> {
    Transport(E),
    Timeout,
}

/// Reject deferred events that cannot name one active request in this actor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJsonDeliveryError {
    ForeignReceipt,
    ReplayedReceipt,
}

/// Preserve the source's unavailable outcomes while retaining typed local evidence.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonFailure<'body, E, D> {
    Transport(E),
    Timeout,
    Body(E),
    Http { status: u16, body: &'body [u8] },
    Decode(D),
}

/// Return either one decoded provider value or the source-compatible undefined path.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJsonOutcome<'body, T, E, D> {
    Value(T),
    Unavailable(WsfJsonFailure<'body, E, D>),
}

/// Coordinate concurrent one-shot WSF requests without selecting a client or executor.
pub struct WsfJsonProvider {
    owner: Arc<()>,
    next_request_id: u64,
    active: HashSet<u64>,
    active_bodies: HashSet<u64>,
    status: WsfJsonStatus,
}

impl WsfJsonProvider {
    /// Construct the shared provider state with no in-flight physical attempts.
    pub fn new() -> Self {
        Self {
            owner: Arc::new(()),
            next_request_id: 0,
            active: HashSet::new(),
            active_bodies: HashSet::new(),
            status: WsfJsonStatus::new(),
        }
    }

    /// Return a snapshot of the shared status flags.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Preserve the source core-readiness mutation independently of provider requests.
    pub fn set_core_ready(&mut self, ready: bool) {
        self.status.set_core_ready(ready);
    }

    /// Preserve the source warming mutation independently of provider requests.
    pub fn set_warming(&mut self, warming: bool) {
        self.status.set_warming(warming);
    }

    /// Return the number of externally accepted attempts still awaiting delivery.
    pub fn pending_requests(&self) -> usize {
        self.active.len() + self.active_bodies.len()
    }

    /// Validate and synchronously hand one physical request to the injected runtime.
    pub fn start<T: WsfJsonTransport>(
        &mut self,
        transport: &mut T,
        input: &str,
        access_code: &str,
        timeout: WsfJsonTimeout,
    ) -> Result<WsfJsonRequestStarted, WsfJsonStartError<T::Error>> {
        let request = WsfJsonRequest::build(input, access_code, timeout)
            .map_err(WsfJsonStartError::Request)?;
        let Some(request_id) = self.next_request_id.checked_add(1) else {
            return Err(WsfJsonStartError::RequestIdentityExhausted);
        };
        self.next_request_id = request_id;
        self.active.insert(request_id);
        let receipt = WsfJsonReceipt {
            owner: Arc::downgrade(&self.owner),
            request_id,
        };
        // a definite local refusal retires the generation before returning to its caller
        if let Err(source) = transport.start_wsf_json(request, receipt) {
            self.active.remove(&request_id);
            self.status.offline = true;
            return Err(WsfJsonStartError::Transport(source));
        }
        Ok(WsfJsonRequestStarted { request_id })
    }

    /// Settle a pre-response terminal event or retain a live timer with response-body custody.
    ///
    /// The runtime clears its timeout immediately before a `Transport` or `Timeout` delivery.
    /// A `Response` keeps the same timeout active until `deliver_body` receives its final event.
    pub fn deliver_headers<E>(
        &mut self,
        receipt: &WsfJsonReceipt,
        delivery: WsfJsonDelivery<E>,
    ) -> Result<WsfJsonHeaderOutcome<E>, WsfJsonDeliveryError> {
        // foreign actor identities never inspect the supplied deferred event
        if !receipt.owner.ptr_eq(&Arc::downgrade(&self.owner)) {
            return Err(WsfJsonDeliveryError::ForeignReceipt);
        }
        // consume header admission before any later body callback can exist
        if !self.active.remove(&receipt.request_id) {
            return Err(WsfJsonDeliveryError::ReplayedReceipt);
        }
        match delivery {
            WsfJsonDelivery::Transport(source) => {
                self.status.offline = true;
                Ok(WsfJsonHeaderOutcome::Unavailable(
                    WsfJsonHeaderFailure::Transport(source),
                ))
            }
            WsfJsonDelivery::Timeout => {
                self.status.offline = true;
                Ok(WsfJsonHeaderOutcome::Unavailable(
                    WsfJsonHeaderFailure::Timeout,
                ))
            }
            WsfJsonDelivery::Response { status } => {
                // Response.ok mutates shared status before either json() or text() is awaited
                self.status.offline = !(200..300).contains(&status);
                self.active_bodies.insert(receipt.request_id);
                Ok(WsfJsonHeaderOutcome::Body(WsfJsonBodyReceipt {
                    owner: Arc::downgrade(&self.owner),
                    request_id: receipt.request_id,
                    status,
                }))
            }
        }
    }

    /// Finish one admitted body without overwriting a newer concurrent status failure.
    ///
    /// The runtime clears the attempt's timeout exactly once immediately before this call.
    pub fn deliver_body<'body, T, E, D, Body, Decode>(
        &mut self,
        receipt: &WsfJsonBodyReceipt,
        delivery: WsfJsonBodyDelivery<E>,
        body: Body,
        decode: Decode,
    ) -> Result<WsfJsonOutcome<'body, T, E, D>, WsfJsonDeliveryError>
    where
        Body: FnOnce() -> &'body [u8],
        Decode: FnOnce(&[u8]) -> Result<T, D>,
    {
        // a response body from another provider never reaches an external closure
        if !receipt.owner.ptr_eq(&Arc::downgrade(&self.owner)) {
            return Err(WsfJsonDeliveryError::ForeignReceipt);
        }
        // body custody is one-shot even when a decoder reports an ordinary failure
        if !self.active_bodies.remove(&receipt.request_id) {
            return Err(WsfJsonDeliveryError::ReplayedReceipt);
        }
        let bytes = match delivery {
            WsfJsonBodyDelivery::Timeout => {
                self.status.offline = true;
                return Ok(WsfJsonOutcome::Unavailable(WsfJsonFailure::Timeout));
            }
            WsfJsonBodyDelivery::Body(source) => {
                self.status.offline = true;
                return Ok(WsfJsonOutcome::Unavailable(WsfJsonFailure::Body(source)));
            }
            WsfJsonBodyDelivery::Bytes => body(),
        };
        // unsuccessful responses consume text but never enter the JSON decoder
        if !(200..300).contains(&receipt.status) {
            return Ok(WsfJsonOutcome::Unavailable(WsfJsonFailure::Http {
                status: receipt.status,
                body: bytes,
            }));
        }
        match decode(bytes) {
            Ok(value) => Ok(WsfJsonOutcome::Value(value)),
            Err(source) => {
                self.status.offline = true;
                Ok(WsfJsonOutcome::Unavailable(WsfJsonFailure::Decode(source)))
            }
        }
    }
}

impl Default for WsfJsonProvider {
    /// Construct the source-compatible status and empty request set.
    fn default() -> Self {
        Self::new()
    }
}

/// Normalize the reviewed absolute-URL subset used by current WSF callers.
fn normalize_wsf_path(input: &str) -> Result<String, WsfJsonRequestError> {
    let redacted = redact_access_code(input);
    // tabs, newlines and other controls require the full WHATWG preprocessing algorithm
    if input.chars().any(char::is_control) {
        return Err(request_error(
            WsfJsonRequestErrorKind::UnsupportedUrlSyntax,
            redacted,
        ));
    }
    let Some(scheme_end) = input.find("://") else {
        return Err(request_error(
            WsfJsonRequestErrorKind::InvalidAbsoluteUrl,
            redacted,
        ));
    };
    // URL normalizes ASCII case in the special HTTPS scheme
    if !input[..scheme_end].eq_ignore_ascii_case("https") {
        return Err(request_error(
            WsfJsonRequestErrorKind::InvalidProtocol,
            redacted,
        ));
    }
    let after_scheme = &input[scheme_end + 3..];
    let authority_end = after_scheme
        .find(['/', '\\', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, value)| value);
    let (host, port) =
        split_host_port(host_port).map_err(|kind| request_error(kind, redacted.clone()))?;
    // URL lowercases an ordinary ASCII hostname before the source compares it
    if !host.eq_ignore_ascii_case(WSF_JSON_HOST) {
        return Err(request_error(
            WsfJsonRequestErrorKind::InvalidHost,
            redacted,
        ));
    }
    // accept and discard the same valid explicit port/userinfo authority that Node discards
    if let Some(port) = port
        && !port.is_empty()
        && (port.bytes().any(|byte| !byte.is_ascii_digit())
            || port.parse::<u32>().map_or(true, |value| value > 65_535))
    {
        return Err(request_error(
            WsfJsonRequestErrorKind::InvalidPort,
            redacted,
        ));
    }
    let tail = &after_scheme[authority_end..];
    let delimiter = tail.find(['?', '#']).unwrap_or(tail.len());
    let mut raw_path = &tail[..delimiter];
    let suffix = &tail[delimiter..];
    // URL exposes an empty search/hash as false, so bare delimiters are accepted and stripped
    if let Some(query) = suffix.strip_prefix('?') {
        let query_end = query.find('#').unwrap_or(query.len());
        if query_end != 0 {
            return Err(request_error(
                WsfJsonRequestErrorKind::QueryNotAllowed,
                redacted,
            ));
        }
        let fragment = &query[query_end..];
        if fragment
            .strip_prefix('#')
            .is_some_and(|value| !value.is_empty())
        {
            return Err(request_error(
                WsfJsonRequestErrorKind::FragmentNotAllowed,
                redacted,
            ));
        }
    } else if suffix
        .strip_prefix('#')
        .is_some_and(|value| !value.is_empty())
    {
        return Err(request_error(
            WsfJsonRequestErrorKind::FragmentNotAllowed,
            redacted,
        ));
    }
    if raw_path.is_empty() {
        raw_path = "/";
    }
    normalize_path_segments(raw_path).map_err(|kind| request_error(kind, redacted))
}

/// Split only ordinary hostname authorities supported by the current fixed origin.
fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), WsfJsonRequestErrorKind> {
    // the fixed source host is never an IPv6 literal and cannot contain multiple colons
    if authority.starts_with('[') || authority.matches(':').count() > 1 {
        return Err(WsfJsonRequestErrorKind::InvalidHost);
    }
    Ok(authority
        .rsplit_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port))))
}

/// Resolve URL dot segments and reproduce decodeURIComponent/encodeURIComponent per segment.
fn normalize_path_segments(raw_path: &str) -> Result<String, WsfJsonRequestErrorKind> {
    let canonical_slashes = raw_path.replace('\\', "/");
    let mut segments: Vec<String> = Vec::new();
    let raw_segments: Vec<_> = canonical_slashes
        .strip_prefix('/')
        .ok_or(WsfJsonRequestErrorKind::InvalidAbsoluteUrl)?
        .split('/')
        .collect();
    // URL resolves dot segments before the source performs its per-segment round trip
    for (index, raw_segment) in raw_segments.iter().enumerate() {
        let decoded = percent_decode_utf8(raw_segment)?;
        let last = index + 1 == raw_segments.len();
        if decoded == "." {
            // a terminal dot segment preserves the URL's trailing slash
            if last {
                segments.push(String::new());
            }
            continue;
        }
        if decoded == ".." {
            // URL cannot traverse above the fixed origin root
            segments.pop();
            if last {
                segments.push(String::new());
            }
            continue;
        }
        segments.push(encode_uri_component(&decoded));
    }
    Ok(format!("/{}", segments.join("/")))
}

/// Decode the same strict UTF-8 percent sequences accepted by decodeURIComponent.
fn percent_decode_utf8(segment: &str) -> Result<String, WsfJsonRequestErrorKind> {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    // copy raw UTF-8 and decode complete percent triplets into one byte sequence
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        let Some(pair) = bytes.get(index + 1..index + 3) else {
            return Err(WsfJsonRequestErrorKind::MalformedPercentEncoding);
        };
        let Some(high) = hex_value(pair[0]) else {
            return Err(WsfJsonRequestErrorKind::MalformedPercentEncoding);
        };
        let Some(low) = hex_value(pair[1]) else {
            return Err(WsfJsonRequestErrorKind::MalformedPercentEncoding);
        };
        decoded.push((high << 4) | low);
        index += 3;
    }
    String::from_utf8(decoded).map_err(|_| WsfJsonRequestErrorKind::InvalidUtf8Encoding)
}

/// Convert one ASCII hexadecimal digit without accepting adjacent punctuation.
const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Encode UTF-8 bytes with JavaScript encodeURIComponent's exact safe set.
fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // encode bytes independently so every non-ASCII scalar uses uppercase UTF-8 triplets
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(byte));
            continue;
        }
        encoded.push('%');
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// Apply the source's case-insensitive first access-code value redaction.
fn redact_access_code(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = "apiaccesscode=";
    let Some(start) = lower.find(needle) else {
        return input.to_owned();
    };
    let value_start = start + needle.len();
    let value_end = input[value_start..]
        .find('&')
        .map_or(input.len(), |offset| value_start + offset);
    // the source regular expression leaves an empty access-code value unchanged
    if value_start == value_end {
        return input.to_owned();
    }
    let mut redacted = String::with_capacity(input.len());
    redacted.push_str(&input[..value_start]);
    redacted.push_str("[redacted]");
    redacted.push_str(&input[value_end..]);
    redacted
}

/// Construct one credential-redacted request validation error.
fn request_error(kind: WsfJsonRequestErrorKind, redacted_input: String) -> WsfJsonRequestError {
    WsfJsonRequestError {
        kind,
        redacted_input,
    }
}
