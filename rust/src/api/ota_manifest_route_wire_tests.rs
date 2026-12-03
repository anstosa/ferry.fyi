use std::{
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::http::buffered_response::ContentLengthPlan;

use super::*;
use crate::api::ota_manifest::OtaChannel;

const CHECKSUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// One inert release-index effect owner with observable load timing.
struct FixtureEffects {
    outcome: &'static str,
    trace: Mutex<Vec<&'static str>>,
}

impl OtaManifestEffects for FixtureEffects {
    type Error = &'static str;

    /// These fixtures use an explicit request channel.
    fn configured_default_channel(&self) -> Option<OtaChannel> {
        None
    }

    /// Return one controlled release index or a private provider failure.
    fn load_release_index(
        &self,
    ) -> impl Future<Output = Result<OtaManifestJson, Self::Error>> + Send {
        self.trace.lock().unwrap().push("load");
        ready(match self.outcome {
            "failure" => Err("private fixture failure"),
            _ => Ok(object(vec![(
                "releases",
                OtaManifestJson::Array(vec![object(vec![
                    ("channel", string("production")),
                    ("checksum", string(CHECKSUM)),
                    (
                        "url",
                        string("https://updates.example.invalid/ferry-2.0.0.zip"),
                    ),
                    ("version", string("2.0.0")),
                ])]),
            )])),
        })
    }

    /// Accept only the exact immutable fixture URL.
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        value == "https://updates.example.invalid/ferry-2.0.0.zip"
    }
}

/// Build one ordered raw object through the actual service input type.
fn object(fields: Vec<(&str, OtaManifestJson)>) -> OtaManifestJson {
    OtaManifestJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Build one raw string value.
fn string(value: &str) -> OtaManifestJson {
    OtaManifestJson::String(value.to_owned())
}

/// Build one valid decoded updater request.
fn request(version: &str) -> OtaManifestJson {
    object(vec![
        ("app_id", string("fyi.ferry")),
        ("device_id", string("device-id")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        ("platform", string("android")),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("200")),
        ("version_code", string("200")),
        ("version_name", string(version)),
        ("version_os", string("14")),
        ("defaultChannel", string("production")),
    ])
}

/// Poll only fixture futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert OTA route future must settle"),
    }
}

/// Preserve absent header spelling in the shared comparison protocol.
fn header(value: Option<&str>) -> &str {
    value.unwrap_or("-")
}

/// Print one finalized source-comparable response row.
fn emit(name: &str, response: &OtaManifestWireResponse, effects: &FixtureEffects) {
    let plan = response.plan_post(Freshness::default());
    let length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Remove => "-".to_owned(),
        ContentLengthPlan::Preserve => panic!("unexpected preserved OTA content length"),
    };
    let mut body = String::new();
    // retain every transmitted response byte
    for byte in plan.body.unwrap_or_default() {
        write!(&mut body, "{byte:02x}").unwrap();
    }
    let trace = effects.trace.lock().unwrap().join(",");
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{body}\t{}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        header(response.cache_control),
        header(response.cdn_cache_control),
        header(response.surrogate_control),
        response.content_type,
        header(response.x_robots_tag),
        if trace.is_empty() { "-" } else { &trace },
    );
}

/// Emit available, current, invalid, and upstream-failure observations.
#[test]
fn emits_ota_manifest_wire_observations() {
    println!("ota manifest wire begin");
    // preserve actual source-case order
    for (name, input) in [
        ("available", request("1.0.0")),
        ("current", request("2.0.0")),
        ("invalid", object(vec![])),
        ("failure", request("1.0.0")),
    ] {
        let effects = FixtureEffects {
            outcome: name,
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(serve_ota_manifest_route(&input, &effects)).unwrap();
        emit(name, &response, &effects);
    }
    println!("ota manifest wire end");
}
