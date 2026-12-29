//! Bounded body handling after route selection, before bytes reach a decoder consumer.

// use the same generated policy type as the rest of the application
pub use crate::contract::generated_native_checkin_policy as native_checkin_policy;

use native_checkin_policy::{AUTOMATIC_CHECKIN_MAX_BODY_BYTES, AutomaticCheckinOutcome};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyProfile {
    AdReportJson,
    AdsJson,
    NotificationsJson,
    CommonJson,
    NativeCandidate,
    RevenueCatRaw,
}

impl BodyProfile {
    /// The limit applies to representation bytes, after decompression if any.
    pub const fn limit(self) -> usize {
        match self {
            Self::AdReportJson => 4 * 1024,
            Self::AdsJson => 2 * 1024,
            Self::NotificationsJson => {
                crate::contract::generated_notifications::NOTIFICATION_MAX_BODY_BYTES as usize
            }
            Self::CommonJson => 100 * 1024,
            Self::NativeCandidate => AUTOMATIC_CHECKIN_MAX_BODY_BYTES,
            Self::RevenueCatRaw => 256 * 1024,
        }
    }
}

/// The transport validates HTTP framing before constructing this metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclaredLength {
    Absent,
    Decimal(u64),
    IntegerTooLarge,
    Malformed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentCoding {
    Identity,
    Gzip,
    Deflate,
    Brotli,
    Zstd,
    Unsupported,
}

#[derive(Clone, Copy, Debug)]
pub struct BodyMeta<'a> {
    /// the selected media check sees length or transfer metadata, even for a zero-byte body
    pub has_body: bool,
    pub application_json: bool,
    pub charset: Option<&'a str>,
    pub declared: DeclaredLength,
    pub coding: ContentCoding,
}

/// Resolve the UTF labels understood by the installed JSON parser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonCharset {
    Utf8,
    Utf16,
    Utf16Le,
    Utf16Be,
    Utf32,
    Utf32Le,
    Utf32Be,
    Utf7,
    Utf7Imap,
}

impl JsonCharset {
    /// Apply the UTF prefix gate followed by the installed iconv label normalization.
    pub fn from_label(label: Option<&str>) -> Option<Self> {
        let Some(label) = label.filter(|label| !label.is_empty()) else {
            return Some(Self::Utf8);
        };
        // keep the hot utf-8 path allocation free
        if label.eq_ignore_ascii_case("utf-8") {
            return Some(Self::Utf8);
        }
        if !label
            .as_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"utf-"))
        {
            return None;
        }
        // iconv ignores punctuation and one trailing standards revision
        let label = label.rsplit_once(':').map_or(label, |(name, revision)| {
            if revision.len() == 4 && revision.bytes().all(|byte| byte.is_ascii_digit()) {
                name
            } else {
                label
            }
        });
        let mut normalized = [0; 8];
        let mut count = 0;
        // longer labels cannot name any supported unicode codec
        for byte in label.bytes().filter(u8::is_ascii_alphanumeric) {
            *normalized.get_mut(count)? = byte.to_ascii_lowercase();
            count += 1;
        }
        match &normalized[..count] {
            b"utf8" => Some(Self::Utf8),
            b"utf16" => Some(Self::Utf16),
            b"utf16le" => Some(Self::Utf16Le),
            b"utf16be" => Some(Self::Utf16Be),
            b"utf32" => Some(Self::Utf32),
            b"utf32le" => Some(Self::Utf32Le),
            b"utf32be" => Some(Self::Utf32Be),
            b"utf7" => Some(Self::Utf7),
            b"utf7imap" => Some(Self::Utf7Imap),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyRefusal {
    NativeEncoding,
    NativeMediaType,
    NativeDeclaredMalformed,
    NativeDeclaredTooLarge,
    MalformedLength,
    UnsupportedCharset,
    UnsupportedEncoding,
    PayloadTooLarge,
    LengthMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeWireFailure {
    Candidate {
        status: u16,
        outcome: AutomaticCheckinOutcome,
    },
    Native {
        status: u16,
        error: &'static str,
    },
}

impl BodyRefusal {
    /// Report the rejecting guard or parser status before error normalization.
    pub const fn component_status(self) -> u16 {
        match self {
            Self::NativeEncoding
            | Self::NativeMediaType
            | Self::UnsupportedCharset
            | Self::UnsupportedEncoding => 415,
            Self::NativeDeclaredMalformed | Self::MalformedLength | Self::LengthMismatch => 400,
            Self::NativeDeclaredTooLarge | Self::PayloadTooLarge => 413,
        }
    }

    /// Project the selected candidate route's pre-authentication refusals.
    pub fn native_wire_failure(self, method: &str, path: &str) -> NativeWireFailure {
        use AutomaticCheckinOutcome as Outcome;
        // the explicit guards always send the candidate envelope
        let (status, outcome) = match self {
            Self::NativeMediaType => (415, Outcome::UnsupportedMediaType),
            Self::NativeDeclaredMalformed => (400, Outcome::MalformedPayload),
            Self::NativeDeclaredTooLarge => (413, Outcome::PayloadTooLarge),
            _ => {
                // the parser error shape also covers exact candidate descendants
                let candidate =
                    method == "POST" && (path == "/candidates" || path.starts_with("/candidates/"));
                let (status, detail) = match self {
                    Self::NativeEncoding => (415, Outcome::UnsupportedEncoding),
                    Self::MalformedLength | Self::LengthMismatch => {
                        (400, Outcome::MalformedPayload)
                    }
                    Self::PayloadTooLarge => (413, Outcome::PayloadTooLarge),
                    // unsupported parser inputs are normalized after the explicit guards
                    _ if candidate => (503, Outcome::TemporarilyUnavailable),
                    _ => {
                        return NativeWireFailure::Native {
                            status: 500,
                            error: "internal_error",
                        };
                    }
                };
                return if candidate {
                    NativeWireFailure::Candidate {
                        status,
                        outcome: detail,
                    }
                } else {
                    NativeWireFailure::Native {
                        status,
                        error: detail.as_str(),
                    }
                };
            }
        };
        NativeWireFailure::Candidate { status, outcome }
    }
}

/// Apply the router-wide encoding gate after transport and origin, before route guards.
pub fn require_native_identity(coding: ContentCoding) -> Result<(), BodyRefusal> {
    // native traffic accepts no compression even if no parser will consume the body
    if coding == ContentCoding::Identity {
        Ok(())
    } else {
        Err(BodyRefusal::NativeEncoding)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum BodyAdmission {
    Unselected,
    Read(BodyBudget),
}

#[derive(Debug, Eq, PartialEq)]
pub struct BodyBudget {
    profile: BodyProfile,
    coding: ContentCoding,
    wire_length: DeclaredLength,
    charged: usize,
    failure: Option<BodyRefusal>,
}

/// owns one fully charged and length-validated representation
pub struct CompletedBody {
    profile: BodyProfile,
    coding: ContentCoding,
    wire_length: DeclaredLength,
    bytes: Vec<u8>,
}

/// Select and validate the route-specific parser without buffering a request body.
pub fn admit(profile: BodyProfile, meta: BodyMeta<'_>) -> Result<BodyAdmission, BodyRefusal> {
    let native = profile == BodyProfile::NativeCandidate;
    // the native router's encoding gate precedes all candidate-specific body guards
    if native {
        require_native_identity(meta.coding)?;
    }
    // the native route rejects unselected media before checking content length
    if !meta.has_body || !meta.application_json {
        return if native {
            Err(BodyRefusal::NativeMediaType)
        } else {
            Ok(BodyAdmission::Unselected)
        };
    }
    // the native route's explicit content-length validation precedes its parser
    if native {
        validate_declared(profile, meta.declared).map_err(|reason| match reason {
            BodyRefusal::MalformedLength => BodyRefusal::NativeDeclaredMalformed,
            BodyRefusal::PayloadTooLarge => BodyRefusal::NativeDeclaredTooLarge,
            _ => reason,
        })?;
    }
    // raw bytes do not use the json decoder's utf charset rule
    if profile != BodyProfile::RevenueCatRaw && JsonCharset::from_label(meta.charset).is_none() {
        return Err(BodyRefusal::UnsupportedCharset);
    }
    // ordinarily selected parsers still reject unsupported codings before decoding
    if meta.coding == ContentCoding::Unsupported
        || (profile == BodyProfile::NotificationsJson && meta.coding != ContentCoding::Identity)
    {
        return Err(BodyRefusal::UnsupportedEncoding);
    }
    // compressed content-length is wire length, not the decoded budget
    if !native && meta.coding == ContentCoding::Identity {
        validate_declared(profile, meta.declared)?;
    }
    Ok(BodyAdmission::Read(BodyBudget {
        profile,
        coding: meta.coding,
        wire_length: meta.declared,
        charged: 0,
        failure: None,
    }))
}

// cap declared identity size before allocating a representation buffer
fn validate_declared(profile: BodyProfile, declared: DeclaredLength) -> Result<(), BodyRefusal> {
    match declared {
        DeclaredLength::Absent => Ok(()),
        DeclaredLength::Malformed => Err(BodyRefusal::MalformedLength),
        DeclaredLength::Decimal(bytes) if bytes <= profile.limit() as u64 => Ok(()),
        DeclaredLength::Decimal(_) | DeclaredLength::IntegerTooLarge => {
            Err(BodyRefusal::PayloadTooLarge)
        }
    }
}

impl BodyBudget {
    /// Expose the selected profile without releasing its byte authority.
    pub const fn profile(&self) -> BodyProfile {
        self.profile
    }

    /// Expose the selected codec; the transport owns its bounded decoder.
    pub const fn coding(&self) -> ContentCoding {
        self.coding
    }

    /// Retain the actual declaration for the transport frame reader.
    pub const fn wire_length(&self) -> DeclaredLength {
        self.wire_length
    }

    /// reports pristine admission without duplicating authority
    pub const fn is_unread(&self) -> bool {
        self.charged == 0 && self.failure.is_none()
    }

    /// Charge representation bytes before appending or forwarding this chunk.
    pub fn charge(&mut self, bytes: usize) -> Result<(), BodyRefusal> {
        // a rejected stream can never accept further bytes
        if let Some(reason) = self.failure {
            return Err(reason);
        }
        // subtraction keeps overflow from turning into a permissive length
        if bytes > self.profile.limit() - self.charged {
            self.failure = Some(BodyRefusal::PayloadTooLarge);
            return Err(BodyRefusal::PayloadTooLarge);
        }
        self.charged += bytes;
        Ok(())
    }

    /// releases only a complete accepted representation size
    pub fn finish(self) -> Result<usize, BodyRefusal> {
        self.validate_finish()?;
        Ok(self.charged)
    }

    /// releases the sole completed owned representation
    pub fn finish_owned(self, bytes: Vec<u8>) -> Result<CompletedBody, BodyRefusal> {
        self.validate_finish()?;
        // bytes must come from the same charged representation
        if self.charged != bytes.len() {
            return Err(BodyRefusal::LengthMismatch);
        }
        Ok(CompletedBody {
            profile: self.profile,
            coding: self.coding,
            wire_length: self.wire_length,
            bytes,
        })
    }

    /// validates terminal budget and framing state
    fn validate_finish(&self) -> Result<(), BodyRefusal> {
        // preserve the earliest streaming rejection
        if let Some(reason) = self.failure {
            return Err(reason);
        }
        // identity framing carries an independently declared size when present
        if self.coding == ContentCoding::Identity
            && matches!(self.wire_length, DeclaredLength::Decimal(bytes) if bytes != self.charged as u64)
        {
            return Err(BodyRefusal::LengthMismatch);
        }
        Ok(())
    }
}

impl CompletedBody {
    /// exposes the admitted parser profile
    pub const fn profile(&self) -> BodyProfile {
        self.profile
    }

    /// exposes the selected decoder coding
    pub const fn coding(&self) -> ContentCoding {
        self.coding
    }

    /// exposes the original transport declaration
    pub const fn wire_length(&self) -> DeclaredLength {
        self.wire_length
    }

    /// borrows the exact completed bytes
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// releases the exact completed bytes
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}
