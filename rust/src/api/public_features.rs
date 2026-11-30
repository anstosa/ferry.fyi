//! transport-neutral public feature evaluation and ordinary api response bytes

use crate::contract::HttpMethod;
pub use crate::contract::WsfStatus;

const JSON_CAPACITY: usize = 256;

/// one canonical feature flag key
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeatureFlagName {
    AutomaticLeaderboardCheckins,
    Leaderboards,
}

impl FeatureFlagName {
    /// return the exact persisted key
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutomaticLeaderboardCheckins => "automaticLeaderboardCheckins",
            Self::Leaderboards => "leaderboards",
        }
    }
}

/// one exact find-or-create request for the future database adapter
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureFlagReadRequest {
    pub default_enabled: bool,
    pub default_kill_switch: bool,
    pub default_server_policy_generation: u64,
    pub name: FeatureFlagName,
}

/// both independent reads required by the current public endpoint
pub const PUBLIC_FEATURE_READS: [FeatureFlagReadRequest; 2] = [
    FeatureFlagReadRequest {
        default_enabled: false,
        default_kill_switch: false,
        default_server_policy_generation: 0,
        name: FeatureFlagName::Leaderboards,
    },
    FeatureFlagReadRequest {
        default_enabled: false,
        default_kill_switch: false,
        default_server_policy_generation: 0,
        name: FeatureFlagName::AutomaticLeaderboardCheckins,
    },
];

/// persisted fields used by anonymous public evaluation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureFlagRow {
    pub enabled: bool,
    pub kill_switch: bool,
}

impl FeatureFlagRow {
    /// return the public global decision
    pub const fn publicly_enabled(self) -> bool {
        self.enabled && !self.kill_switch
    }
}

/// both typed rows after their independent find-or-create operations
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFeatureFlagRows {
    pub automatic_leaderboard_checkins: FeatureFlagRow,
    pub leaderboards: FeatureFlagRow,
}

/// one private read boundary result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFeatureReadOutcome {
    /// both current promise branches resolved
    Rows(PublicFeatureFlagRows),
    /// either branch rejected; private error detail is intentionally absent
    Failed,
}

/// exact anonymous feature decisions
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFeatureFlags {
    pub automatic_leaderboard_checkins_enabled: bool,
    pub leaderboards_enabled: bool,
}

impl PublicFeatureFlags {
    /// apply kill switches and the automatic parent gate
    pub const fn from_rows(rows: PublicFeatureFlagRows) -> Self {
        let leaderboards_enabled = rows.leaderboards.publicly_enabled();
        let automatic_enabled = rows.automatic_leaderboard_checkins.publicly_enabled();
        Self {
            automatic_leaderboard_checkins_enabled: leaderboards_enabled && automatic_enabled,
            leaderboards_enabled,
        }
    }
}

/// bounded ordinary api json bytes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JsonBody {
    bytes: [u8; JSON_CAPACITY],
    len: usize,
}

impl JsonBody {
    /// return only initialized response bytes
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// return the deterministic utf-8 response body
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).expect("static json fragments are utf-8")
    }

    /// return the semantic body length used for get and head
    pub const fn len(&self) -> usize {
        self.len
    }

    /// report whether the semantic body contains any bytes
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// handler-adjacent metadata and exact response body
///
/// the transport retains etag, cors, security, telemetry, and rate ownership
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFeaturesResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
    pub body: JsonBody,
}

impl PublicFeaturesResponse {
    /// preserve get length while suppressing a head body
    pub fn body_for_method(&self, method: HttpMethod) -> &[u8] {
        match method {
            HttpMethod::Head => b"",
            _ => self.body.as_bytes(),
        }
    }

    /// return the semantic content length for get and head
    pub const fn content_length(&self) -> usize {
        self.body.len()
    }
}

/// evaluate one completed read boundary and render the ordinary api envelope
pub fn handle_get_public_features(
    outcome: PublicFeatureReadOutcome,
    wsf_status: WsfStatus,
) -> PublicFeaturesResponse {
    match outcome {
        PublicFeatureReadOutcome::Rows(rows) => {
            success_response(PublicFeatureFlags::from_rows(rows), wsf_status)
        }
        PublicFeatureReadOutcome::Failed => failure_response(wsf_status),
    }
}

/// build the exact successful response
fn success_response(flags: PublicFeatureFlags, wsf_status: WsfStatus) -> PublicFeaturesResponse {
    let mut body = JsonWriter::new();
    body.push(b"{\"wsfStatus\":");
    body.push_wsf_status(wsf_status);
    body.push(b",\"body\":{\"automaticLeaderboardCheckinsEnabled\":");
    body.push_bool(flags.automatic_leaderboard_checkins_enabled);
    body.push(b",\"leaderboardsEnabled\":");
    body.push_bool(flags.leaderboards_enabled);
    body.push(b"}}");
    response(200, body.finish(), None)
}

/// build the private-detail-free failed response
fn failure_response(wsf_status: WsfStatus) -> PublicFeaturesResponse {
    let mut body = JsonWriter::new();
    body.push(b"{\"body\":{\"error\":\"internal_error\"},\"wsfStatus\":");
    body.push_wsf_status(wsf_status);
    body.push(b"}");
    response(500, body.finish(), Some("noindex, noarchive"))
}

/// bind response metadata owned by the ordinary api boundary
const fn response(
    status: u16,
    body: JsonBody,
    x_robots_tag: Option<&'static str>,
) -> PublicFeaturesResponse {
    PublicFeaturesResponse {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
        body,
    }
}

/// private bounded json writer for a closed boolean schema
struct JsonWriter {
    bytes: [u8; JSON_CAPACITY],
    len: usize,
}

impl JsonWriter {
    /// start one empty response body
    const fn new() -> Self {
        Self {
            bytes: [0; JSON_CAPACITY],
            len: 0,
        }
    }

    /// append one static fragment within the closed maximum
    fn push(&mut self, value: &[u8]) {
        let end = self
            .len
            .checked_add(value.len())
            .expect("json response length should not overflow");
        assert!(
            end <= JSON_CAPACITY,
            "json response exceeded fixed capacity"
        );
        self.bytes[self.len..end].copy_from_slice(value);
        self.len = end;
    }

    /// append one json boolean
    fn push_bool(&mut self, value: bool) {
        self.push(if value { b"true" } else { b"false" });
    }

    /// append the current wsf status with node property order
    fn push_wsf_status(&mut self, status: WsfStatus) {
        self.push(b"{");
        let mut separated = false;
        // include the optional core field first when present
        if let Some(core_ready) = status.core_ready {
            self.push(b"\"coreReady\":");
            self.push_bool(core_ready);
            separated = true;
        }
        // separate the required offline field
        if separated {
            self.push(b",");
        }
        self.push(b"\"offline\":");
        self.push_bool(status.offline);
        // include the optional warming field last when present
        if let Some(warming) = status.warming {
            self.push(b",\"warming\":");
            self.push_bool(warming);
        }
        self.push(b"}");
    }

    /// freeze initialized json bytes
    const fn finish(self) -> JsonBody {
        JsonBody {
            bytes: self.bytes,
            len: self.len,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WSF: WsfStatus = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };

    // build one typed row pair
    const fn rows(
        leaderboards: FeatureFlagRow,
        automatic: FeatureFlagRow,
    ) -> PublicFeatureFlagRows {
        PublicFeatureFlagRows {
            automatic_leaderboard_checkins: automatic,
            leaderboards,
        }
    }

    // prove exact find-or-create keys and defaults
    #[test]
    fn declares_current_read_inputs() {
        assert_eq!(PUBLIC_FEATURE_READS[0].name.as_str(), "leaderboards");
        assert_eq!(
            PUBLIC_FEATURE_READS[1].name.as_str(),
            "automaticLeaderboardCheckins"
        );
        // require false false zero defaults
        for request in PUBLIC_FEATURE_READS {
            assert!(!request.default_enabled);
            assert!(!request.default_kill_switch);
            assert_eq!(request.default_server_policy_generation, 0);
        }
    }

    // prove kill precedence and automatic parent gating
    #[test]
    fn evaluates_all_boolean_rows() {
        // cover the closed two-row state space
        for manual_enabled in [false, true] {
            for manual_kill in [false, true] {
                for automatic_enabled in [false, true] {
                    for automatic_kill in [false, true] {
                        let flags = PublicFeatureFlags::from_rows(rows(
                            FeatureFlagRow {
                                enabled: manual_enabled,
                                kill_switch: manual_kill,
                            },
                            FeatureFlagRow {
                                enabled: automatic_enabled,
                                kill_switch: automatic_kill,
                            },
                        ));
                        let manual = manual_enabled && !manual_kill;
                        assert_eq!(flags.leaderboards_enabled, manual);
                        assert_eq!(
                            flags.automatic_leaderboard_checkins_enabled,
                            manual && automatic_enabled && !automatic_kill
                        );
                    }
                }
            }
        }
    }

    // prove exact successful bytes and cache metadata
    #[test]
    fn renders_the_success_envelope() {
        let response = handle_get_public_features(
            PublicFeatureReadOutcome::Rows(rows(
                FeatureFlagRow {
                    enabled: true,
                    kill_switch: false,
                },
                FeatureFlagRow {
                    enabled: false,
                    kill_switch: false,
                },
            )),
            WSF,
        );
        assert_eq!(response.status, 200);
        assert_eq!(response.cache_control, "no-store");
        assert_eq!(response.cdn_cache_control, "no-store");
        assert_eq!(response.surrogate_control, "no-store");
        assert_eq!(response.x_robots_tag, None);
        assert_eq!(
            response.body.as_str(),
            "{\"wsfStatus\":{\"coreReady\":true,\"offline\":false,\"warming\":false},\"body\":{\"automaticLeaderboardCheckinsEnabled\":false,\"leaderboardsEnabled\":true}}"
        );
        assert_eq!(response.content_length(), response.body.as_bytes().len());
        assert_eq!(response.body_for_method(HttpMethod::Head), b"");
        assert_eq!(
            response.body_for_method(HttpMethod::Get),
            response.body.as_bytes()
        );
    }

    // prove failed reads expose no private error details
    #[test]
    fn renders_the_internal_error_boundary() {
        let response = handle_get_public_features(PublicFeatureReadOutcome::Failed, WSF);
        assert_eq!(response.status, 500);
        assert_eq!(response.x_robots_tag, Some("noindex, noarchive"));
        assert_eq!(
            response.body.as_str(),
            "{\"body\":{\"error\":\"internal_error\"},\"wsfStatus\":{\"coreReady\":true,\"offline\":false,\"warming\":false}}"
        );
    }

    // prove optional wsf fields retain their contract semantics
    #[test]
    fn omits_absent_wsf_fields() {
        let response = handle_get_public_features(
            PublicFeatureReadOutcome::Rows(rows(
                FeatureFlagRow {
                    enabled: false,
                    kill_switch: false,
                },
                FeatureFlagRow {
                    enabled: false,
                    kill_switch: false,
                },
            )),
            WsfStatus {
                core_ready: None,
                offline: true,
                warming: None,
            },
        );
        assert_eq!(
            response.body.as_str(),
            "{\"wsfStatus\":{\"offline\":true},\"body\":{\"automaticLeaderboardCheckinsEnabled\":false,\"leaderboardsEnabled\":false}}"
        );
    }
}
