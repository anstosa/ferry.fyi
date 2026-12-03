//! Restrict official SigV4 to the two fixed projected requests the runtime owns.

use super::ota_release_index::OtaS3Credentials;
use aws_credential_types::Credentials;
use aws_sigv4::{
    http_request::{
        PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SigningSettings,
        UriPathNormalizationMode, sign,
    },
    sign::v4,
};
use std::time::SystemTime;

pub(super) const GOOGLE_STS_QUERY: &str = "Action=GetCallerIdentity&Version=2011-06-15";

pub(super) struct SignedHeaders {
    pub(super) authorization: String,
    pub(super) date: String,
    pub(super) session_token: String,
    pub(super) payload_hash: Option<String>,
}

enum Operation<'a> {
    ReleaseIndex { host: &'a str, path: &'a str },
    GoogleIdentity { host: &'a str, audience: &'a str },
}

/// Sign the release-index GET with S3's documented unsigned-payload and path settings.
pub(super) fn release_index(
    host: &str,
    path: &str,
    region: &str,
    credentials: &OtaS3Credentials,
    at: SystemTime,
) -> Result<SignedHeaders, ()> {
    serialized(
        Operation::ReleaseIndex { host, path },
        region,
        credentials,
        at,
    )
}

/// Sign one inert GetCallerIdentity request without giving the signer a network capability.
pub(super) fn google_identity(
    host: &str,
    audience: &str,
    region: &str,
    credentials: &OtaS3Credentials,
    at: SystemTime,
) -> Result<SignedHeaders, ()> {
    serialized(
        Operation::GoogleIdentity { host, audience },
        region,
        credentials,
        at,
    )
}

/// Pass only static request shapes to the SDK and extract the reviewed response headers.
fn serialized(
    operation: Operation<'_>,
    region: &str,
    credentials: &OtaS3Credentials,
    at: SystemTime,
) -> Result<SignedHeaders, ()> {
    let identity = Credentials::new(
        &credentials.access_key_id,
        &credentials.secret_access_key,
        Some(credentials.session_token.clone()),
        None,
        "ferry-task-role",
    )
    .into();
    let mut settings = SigningSettings::default();
    let (method, uri, headers, body, service) = match operation {
        Operation::ReleaseIndex { host, path } => {
            // encode only once and preserve the object key path
            settings.percent_encoding_mode = PercentEncodingMode::Single;
            settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
            settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
            (
                "GET",
                format!("https://{host}{path}"),
                [("host", host), ("x-amz-checksum-mode", "ENABLED")],
                SignableBody::UnsignedPayload,
                "s3",
            )
        }
        Operation::GoogleIdentity { host, audience } => (
            "POST",
            format!("https://{host}/?{GOOGLE_STS_QUERY}"),
            [("host", host), ("x-goog-cloud-target-resource", audience)],
            SignableBody::Bytes(&[]),
            "sts",
        ),
    };
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name(service)
        .time(at)
        .settings(settings)
        .build()
        .map_err(|_| ())?
        .into();
    let request = SignableRequest::new(method, uri, headers.into_iter(), body).map_err(|_| ())?;
    let (signed, _) = sign(request, &params).map_err(|_| ())?.into_parts();
    let field = |name| {
        signed
            .headers()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then(|| value.to_owned()))
    };
    Ok(SignedHeaders {
        authorization: field("authorization").ok_or(())?,
        date: field("x-amz-date").ok_or(())?,
        session_token: field("x-amz-security-token").ok_or(())?,
        payload_hash: field("x-amz-content-sha256"),
    })
}
