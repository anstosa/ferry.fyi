//! direct top-level OTA manifest tests with inert indexed releases

#![forbid(unsafe_code)]

#[path = "../contract/generated_ota.rs"]
pub mod generated_ota;

pub mod contract {
    pub use crate::generated_ota;
}

pub mod ota_manifest;

use ota_manifest::{
    OTA_MANIFEST_SCHEMA_SHA256, OTA_MANIFEST_SOURCE_SHA256, OtaChannel, OtaManifestEffects,
    OtaManifestJson, OtaManifestRouteBody, OtaPlatform, OtaSemverVersion, OtaVersionName,
    handle_post_ota_manifest, is_release_newer, parse_ota_manifest_request,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

// poll only intentionally ready fixture effects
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

// build one ordered raw JSON object
fn object(fields: Vec<(&str, OtaManifestJson)>) -> OtaManifestJson {
    OtaManifestJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

// build one raw JSON string
fn string(value: &str) -> OtaManifestJson {
    OtaManifestJson::String(value.into())
}

// build one updater request fixture
fn request_input(mode: &str, channel: &str, current: &str) -> OtaManifestJson {
    let mut fields = vec![
        ("app_id", string("fyi.ferry")),
        ("device_id", string("device-id")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        (
            "platform",
            string(if mode == "ios" { "ios" } else { "android" }),
        ),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("200")),
        ("version_code", string("200")),
        ("version_name", string(current)),
        ("version_os", string("14")),
    ];
    // remove one required string for the invalid fixture
    if mode == "invalid" {
        fields.remove(0);
    }
    // preserve one explicit channel when supplied
    if channel != "-" {
        fields.push(("defaultChannel", string(channel)));
    }
    object(fields)
}

// build one raw release record
fn release(channel: &str, version: &str, checksum: &str) -> OtaManifestJson {
    object(vec![
        ("channel", string(channel)),
        ("checksum", string(checksum)),
        (
            "url",
            string(&format!(
                "https://updates.example.invalid/ferry-{version}.zip"
            )),
        ),
        ("version", string(version)),
    ])
}

// build one raw release index fixture
fn release_index(name: &str) -> Option<Result<OtaManifestJson, &'static str>> {
    let checksum = "a".repeat(64);
    let releases = match name {
        "prod-2" => vec![release("production", "2.0.0", &checksum)],
        "staging-2" => vec![release("staging", "2.0.0", &checksum)],
        "native-3.6" => vec![release("production", "3.6.788", &checksum)],
        "stable-1" => vec![release("production", "1.0.0", &checksum)],
        "prerelease-2" => vec![release("production", "1.0.0-rc.2", &checksum)],
        "build-only" => vec![release("production", "1.0.0+new", &checksum)],
        "invalid-checksum" => vec![release("production", "2.0.0", "bad")],
        "duplicate" => vec![
            release("production", "2.0.0", &checksum),
            release("production", "3.0.0", &checksum),
        ],
        "error" => return Some(Err("load")),
        "unused" => return None,
        _ => panic!("unknown OTA release index fixture"),
    };
    Some(Ok(object(vec![(
        "releases",
        OtaManifestJson::Array(releases),
    )])))
}

// map one optional channel fixture
fn channel(value: &str) -> Option<OtaChannel> {
    match value {
        "development" => Some(OtaChannel::Development),
        "staging" => Some(OtaChannel::Staging),
        "production" => Some(OtaChannel::Production),
        "-" => None,
        _ => panic!("unknown OTA channel fixture"),
    }
}

// normalize the absent trace sentinel
fn normalized_trace(value: &str) -> &str {
    match value {
        "-" => "",
        trace => trace,
    }
}

struct FixtureEffects {
    configured_channel: Option<OtaChannel>,
    index: Mutex<Option<Result<OtaManifestJson, &'static str>>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// return the exact effect trace
    fn trace(&self) -> String {
        self.trace.lock().expect("OTA trace poisoned").join(",")
    }
}

impl OtaManifestEffects for FixtureEffects {
    type Error = &'static str;

    // return one already validated configured fallback
    fn configured_default_channel(&self) -> Option<OtaChannel> {
        self.configured_channel
    }

    // consume one inert raw release index
    fn load_release_index(
        &self,
    ) -> impl Future<Output = Result<OtaManifestJson, Self::Error>> + Send {
        self.trace.lock().expect("OTA trace poisoned").push("load");
        ready(
            self.index
                .lock()
                .expect("OTA index fixture poisoned")
                .take()
                .expect("unexpected OTA index load"),
        )
    }

    // model the exact immutable fixture URL policy without network access
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        value.starts_with("https://updates.example.invalid/") && !value.contains(['?', '#', '@'])
    }
}

#[test]
fn matches_current_ota_manifest_cases() {
    // exercise validation, channel selection, version ordering, and failures
    for row in include_str!("ota_manifest_cases.tsv").lines().skip(1) {
        let [
            label,
            input,
            request_channel,
            env_channel,
            current,
            index,
            status,
            trace,
            expected,
        ]: [&str; 9] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("OTA manifest fixture column count");
        let effects = FixtureEffects {
            configured_channel: channel(env_channel),
            index: Mutex::new(release_index(index)),
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_post_ota_manifest(
            &request_input(input, request_channel, current),
            &effects,
        ));
        assert_eq!(response.metadata.status.to_string(), status, "{label}");
        assert_eq!(response.metadata.cache_control, None, "{label}");
        assert_eq!(response.metadata.cdn_cache_control, None, "{label}");
        assert_eq!(response.metadata.surrogate_control, None, "{label}");
        assert_eq!(
            response.metadata.content_type, "application/json; charset=utf-8",
            "{label}"
        );
        assert_eq!(response.metadata.x_robots_tag, None, "{label}");
        match response.body {
            OtaManifestRouteBody::Available(release) => {
                assert_eq!(release.version.as_str(), expected, "{label}");
                // fall back only when the request omitted its channel
                let selected_channel = if request_channel == "-" {
                    env_channel
                } else {
                    request_channel
                };
                assert_eq!(Some(release.channel), channel(selected_channel), "{label}");
                assert_eq!(release.checksum, "a".repeat(64), "{label}");
            }
            OtaManifestRouteBody::NoUpdate(no_update) => {
                assert_eq!(expected, "no_update", "{label}");
                assert_eq!(
                    no_update.error.as_str(),
                    "no_new_version_available",
                    "{label}"
                );
                assert_eq!(no_update.kind.as_str(), "up_to_date", "{label}");
                assert_eq!(no_update.message, "No new version available", "{label}");
            }
        }
        assert_eq!(effects.trace(), normalized_trace(trace), "{label}");
    }
    assert_eq!(OTA_MANIFEST_SCHEMA_SHA256.len(), 64);
    assert_eq!(OTA_MANIFEST_SOURCE_SHA256.len(), 64);
}

#[test]
fn request_optionality_and_native_version_conversion_remain_exact() {
    let input = object(vec![
        ("app_id", string("fyi.ferry")),
        ("custom_id", string("install-1")),
        ("device_id", string("device-id")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        ("platform", string("ios")),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("3.6")),
        ("version_code", string("200")),
        ("version_name", string("3.6")),
        ("version_os", string("18")),
    ]);
    let parsed = parse_ota_manifest_request(&input).expect("valid OTA request");
    assert_eq!(parsed.request.custom_id.as_deref(), Some("install-1"));
    assert_eq!(parsed.request.platform, OtaPlatform::Ios);
    assert_eq!(
        parsed.request.version_name,
        OtaVersionName::Semver(
            OtaSemverVersion::from_wire("3.6.0").expect("valid normalized version")
        )
    );
    assert_eq!(parsed.default_channel, None);
}

#[test]
fn semantic_version_compatibility_edges_remain_exact() {
    assert!(is_release_newer("1.0.0", "1.0.0-rc.9"));
    assert!(is_release_newer("1.0.0-rc.10", "1.0.0-rc.2"));
    assert!(!is_release_newer("1.0.0+new", "1.0.0+old"));
    assert!(is_release_newer("1.0.0-2", "1.0.0-alpha"));
    assert_eq!(OtaChannel::Development.as_str(), "development");
    assert_eq!(OtaChannel::Staging.as_str(), "staging");
    assert_eq!(OtaPlatform::Android.as_str(), "android");
}
