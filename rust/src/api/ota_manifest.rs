//! public Capgo-compatible OTA manifest selection boundary

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{cmp::Ordering, future::Future};

use crate::contract::generated_ota as generated;

pub use generated::{
    OTA_CONTRACT_SEMANTIC_SHA256 as OTA_MANIFEST_SCHEMA_SHA256,
    OTA_CONTRACT_SOURCE_SHA256 as OTA_MANIFEST_SOURCE_SHA256, OtaAvailableUpdate, OtaChannel,
    OtaNoUpdate, OtaNoUpdateError, OtaNoUpdateKind, OtaPlatform, OtaRelease, OtaSemverVersion,
    OtaUpdateManifest, OtaUpdateRequest, OtaVersionName,
};

/// ordered JSON projection before OTA request or index validation
#[derive(Clone, Debug, PartialEq)]
pub enum OtaManifestJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<OtaManifestJson>),
    Object(Vec<(String, OtaManifestJson)>),
}

/// validated request plus the service-only channel override
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedOtaManifestRequest {
    pub default_channel: Option<OtaChannel>,
    pub request: OtaUpdateRequest,
}

/// runtime-owned environment, cache/index, and URL parsing effects
pub trait OtaManifestEffects {
    type Error: Send;

    /// return the configured channel only when it is canonical
    fn configured_default_channel(&self) -> Option<OtaChannel>;

    /// read one cached or upstream raw release index
    fn load_release_index(
        &self,
    ) -> impl Future<Output = Result<OtaManifestJson, Self::Error>> + Send;

    /// validate one URL with the runtime's standards-compliant URL parser
    fn is_immutable_bundle_url(&self, value: &str) -> bool;
}

/// top-level manifest metadata outside the ordinary WSF envelope
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OtaManifestResponseMetadata {
    pub cache_control: Option<&'static str>,
    pub cdn_cache_control: Option<&'static str>,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: Option<&'static str>,
    pub x_robots_tag: Option<&'static str>,
}

/// one Capgo-compatible top-level response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtaManifestResponse {
    pub body: OtaManifestRouteBody,
    pub metadata: OtaManifestResponseMetadata,
}

/// Preserve the actual selected release object even though the declared client union is narrower.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OtaManifestRouteBody {
    Available(OtaRelease),
    NoUpdate(OtaNoUpdate),
}

/// validate and select one newer release without an ordinary API envelope
pub async fn handle_post_ota_manifest<E: OtaManifestEffects>(
    input: &OtaManifestJson,
    effects: &E,
) -> OtaManifestResponse {
    let Some(request) = parse_ota_manifest_request(input) else {
        return response(no_update_manifest());
    };
    let Some(channel) = request
        .default_channel
        .or_else(|| effects.configured_default_channel())
    else {
        return response(no_update_manifest());
    };
    let index = match effects.load_release_index().await {
        Ok(index) => index,
        Err(_) => return response(no_update_manifest()),
    };
    let Some(releases) = parse_ota_release_index(&index, effects) else {
        return response(no_update_manifest());
    };
    let release = releases
        .into_iter()
        .find(|candidate| candidate.channel == channel);
    let Some(release) = release else {
        return response(no_update_manifest());
    };
    // retain the current bundle for repeats and downgrades
    if !is_release_newer(
        release.version.as_str(),
        ota_version_name_str(&request.request.version_name),
    ) {
        return response(no_update_manifest());
    }
    response(OtaManifestRouteBody::Available(release))
}

/// validate the updater's complete required request surface
pub fn parse_ota_manifest_request(input: &OtaManifestJson) -> Option<ValidatedOtaManifestRequest> {
    let object = object_fields(input)?;
    let app_id = required_string(object, "app_id")?;
    let device_id = required_string(object, "device_id")?;
    let plugin_version = required_string(object, "plugin_version")?;
    let version_build = required_string(object, "version_build")?;
    let version_code = required_string(object, "version_code")?;
    let version_os = required_string(object, "version_os")?;
    let is_emulator = required_boolean(object, "is_emulator")?;
    let is_prod = required_boolean(object, "is_prod")?;
    let platform = parse_platform(field(object, "platform")?)?;
    let custom_id = optional_string(field(object, "custom_id"))?;
    let default_channel = optional_channel(field(object, "defaultChannel"))?;
    let raw_version_name = required_string(object, "version_name")?;
    // normalize native two-component versions before comparison
    let version_name = if is_ota_app_version(raw_version_name) {
        OtaVersionName::Semver(OtaSemverVersion::from_wire(&format!(
            "{raw_version_name}.0"
        ))?)
    // preserve the source's built-in sentinel branch
    } else if raw_version_name == "builtin" {
        OtaVersionName::Builtin
    // retain validated complete semantic versions
    } else if is_semver(raw_version_name) {
        OtaVersionName::Semver(OtaSemverVersion::from_wire(raw_version_name)?)
    } else {
        return None;
    };
    Some(ValidatedOtaManifestRequest {
        default_channel,
        request: OtaUpdateRequest {
            app_id: app_id.into(),
            custom_id,
            device_id: device_id.into(),
            is_emulator,
            is_prod,
            platform,
            plugin_version: plugin_version.into(),
            version_build: version_build.into(),
            version_code: version_code.into(),
            version_name,
            version_os: version_os.into(),
        },
    })
}

/// validate a complete release index before selection
pub fn parse_ota_release_index<E: OtaManifestEffects>(
    input: &OtaManifestJson,
    effects: &E,
) -> Option<Vec<OtaRelease>> {
    let object = object_fields(input)?;
    let OtaManifestJson::Array(values) = field(object, "releases")? else {
        return None;
    };
    let releases = values
        .iter()
        .map(|value| parse_ota_release(value, effects))
        .collect::<Option<Vec<_>>>()?;
    let mut channels = Vec::with_capacity(releases.len());
    // reject duplicate release channels before exposing any record
    for release in &releases {
        if channels.contains(&release.channel) {
            return None;
        }
        channels.push(release.channel);
    }
    Some(releases)
}

/// compare complete semantic versions without accepting downgrades
pub fn is_release_newer(release: &str, current: &str) -> bool {
    // every published release supersedes a built-in sentinel
    if current == "builtin" {
        return true;
    }
    let release_without_build = release.split('+').next().unwrap_or(release);
    let current_without_build = current.split('+').next().unwrap_or(current);
    let (release_core, release_pre_release) = split_prerelease(release_without_build);
    let (current_core, current_pre_release) = split_prerelease(current_without_build);
    let release_parts = release_core.split('.').map(javascript_number);
    let current_parts = current_core.split('.').map(javascript_number);
    // compare the three numeric core components in source order
    for (release_part, current_part) in release_parts.zip(current_parts) {
        // return at the first differing numeric component
        if release_part != current_part {
            return release_part > current_part;
        }
    }
    // stable releases supersede prereleases with the same core
    if release_pre_release.is_empty() || current_pre_release.is_empty() {
        return release_pre_release.is_empty() && !current_pre_release.is_empty();
    }
    let release_identifiers = release_pre_release.split('.').collect::<Vec<_>>();
    let current_identifiers = current_pre_release.split('.').collect::<Vec<_>>();
    let length = release_identifiers.len().max(current_identifiers.len());
    // compare every prerelease identifier using current compatibility
    for index in 0..length {
        let Some(release_identifier) = release_identifiers.get(index) else {
            return false;
        };
        let Some(current_identifier) = current_identifiers.get(index) else {
            return true;
        };
        // continue past identical identifiers
        if release_identifier == current_identifier {
            continue;
        }
        let release_number = !release_identifier.is_empty()
            && release_identifier.bytes().all(|byte| byte.is_ascii_digit());
        let current_number = !current_identifier.is_empty()
            && current_identifier.bytes().all(|byte| byte.is_ascii_digit());
        // numeric prereleases sort before nonnumeric identifiers
        if release_number != current_number {
            return release_number;
        }
        // compare numeric identifiers through JavaScript Number semantics
        if release_number && current_number {
            return javascript_number(release_identifier) > javascript_number(current_identifier);
        }
        return compare_javascript_strings(release_identifier, current_identifier)
            == Ordering::Greater;
    }
    false
}

/// validate one release record from the raw index
fn parse_ota_release<E: OtaManifestEffects>(
    input: &OtaManifestJson,
    effects: &E,
) -> Option<OtaRelease> {
    let object = object_fields(input)?;
    let channel = parse_channel(field(object, "channel")?)?;
    let checksum = required_string(object, "checksum")?;
    let url = required_string(object, "url")?;
    let version = required_string(object, "version")?;
    // reject checksum, URL, and full-version drift together
    if !is_sha256(checksum) || !effects.is_immutable_bundle_url(url) || !is_semver(version) {
        return None;
    }
    Some(OtaRelease {
        channel,
        checksum: checksum.into(),
        url: url.into(),
        version: OtaSemverVersion::from_wire(version)?,
    })
}

/// return named JSON object fields
fn object_fields(input: &OtaManifestJson) -> Option<&[(String, OtaManifestJson)]> {
    match input {
        OtaManifestJson::Object(fields) => Some(fields),
        _ => None,
    }
}

/// return the last parsed value for one JSON field
fn field<'input>(
    object: &'input [(String, OtaManifestJson)],
    name: &str,
) -> Option<&'input OtaManifestJson> {
    object
        .iter()
        .rev()
        .find_map(|(key, value)| (key == name).then_some(value))
}

/// require one named JSON string
fn required_string<'input>(
    object: &'input [(String, OtaManifestJson)],
    name: &str,
) -> Option<&'input str> {
    match field(object, name)? {
        OtaManifestJson::String(value) => Some(value),
        _ => None,
    }
}

/// require one named JSON boolean
fn required_boolean(object: &[(String, OtaManifestJson)], name: &str) -> Option<bool> {
    match field(object, name)? {
        OtaManifestJson::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// preserve an absent optional string and reject other values
fn optional_string(input: Option<&OtaManifestJson>) -> Option<Option<String>> {
    match input {
        None => Some(None),
        Some(OtaManifestJson::String(value)) => Some(Some(value.clone())),
        Some(_) => None,
    }
}

/// preserve an absent optional channel and reject unknown values
fn optional_channel(input: Option<&OtaManifestJson>) -> Option<Option<OtaChannel>> {
    match input {
        None => Some(None),
        Some(value) => parse_channel(value).map(Some),
    }
}

/// parse one canonical rollout channel
fn parse_channel(input: &OtaManifestJson) -> Option<OtaChannel> {
    let OtaManifestJson::String(value) = input else {
        return None;
    };
    match value.as_str() {
        "development" => Some(OtaChannel::Development),
        "staging" => Some(OtaChannel::Staging),
        "production" => Some(OtaChannel::Production),
        _ => None,
    }
}

/// parse one canonical native platform
fn parse_platform(input: &OtaManifestJson) -> Option<OtaPlatform> {
    let OtaManifestJson::String(value) = input else {
        return None;
    };
    match value.as_str() {
        "android" => Some(OtaPlatform::Android),
        "ios" => Some(OtaPlatform::Ios),
        _ => None,
    }
}

/// validate the shared two-component native version grammar
fn is_ota_app_version(value: &str) -> bool {
    let parts = value.split('.').collect::<Vec<_>>();
    parts.len() == 2 && parts.into_iter().all(is_canonical_unsigned_integer)
}

/// validate the service's intentionally permissive complete SemVer pattern
fn is_semver(value: &str) -> bool {
    OtaSemverVersion::from_wire(value).is_some()
}

/// validate one native version integer without leading zeroes
fn is_canonical_unsigned_integer(value: &str) -> bool {
    value == "0"
        || (value.starts_with(|character: char| ('1'..='9').contains(&character))
            && value.bytes().all(|byte| byte.is_ascii_digit()))
}

/// validate one case-insensitive SHA-256 hex string
fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// split the optional prerelease component from one build-free version
fn split_prerelease(value: &str) -> (&str, &str) {
    match value.split_once('-') {
        Some(parts) => parts,
        None => (value, ""),
    }
}

/// parse a version component with JavaScript Number compatibility
fn javascript_number(value: &str) -> f64 {
    value.parse::<f64>().unwrap_or(f64::NAN)
}

/// Borrow the normalized comparison spelling from one canonical request union branch.
fn ota_version_name_str(value: &OtaVersionName) -> &str {
    match value {
        OtaVersionName::Builtin => "builtin",
        OtaVersionName::App(version) => version.as_str(),
        OtaVersionName::Semver(version) => version.as_str(),
    }
}

/// reproduce JavaScript's UTF-16 string comparison
fn compare_javascript_strings(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// build the fixed Capgo up-to-date response
fn no_update_manifest() -> OtaManifestRouteBody {
    OtaManifestRouteBody::NoUpdate(OtaNoUpdate {
        error: OtaNoUpdateError::NoNewVersionAvailable,
        kind: OtaNoUpdateKind::UpToDate,
        message: "No new version available".into(),
    })
}

/// bind one top-level route-owned JSON response
const fn response(body: OtaManifestRouteBody) -> OtaManifestResponse {
    OtaManifestResponse {
        body,
        metadata: OtaManifestResponseMetadata {
            cache_control: None,
            cdn_cache_control: None,
            content_type: "application/json; charset=utf-8",
            status: 200,
            surrogate_control: None,
            x_robots_tag: None,
        },
    }
}
