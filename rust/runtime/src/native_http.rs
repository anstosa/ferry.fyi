//! Bind scoped native requests to physical PostgreSQL.

use super::{
    Output, deployment_profile::BASE_ORIGIN, native_sql, postgres::ReadinessDatabase,
    request_codec::RequestCodec, terminal_actor::TerminalActor,
};
use ferry_application::{
    api::{
        authenticated_enrollment_account_route::AuthenticatedEnrollmentDisableBody,
        authenticated_enrollment_lifecycle_configuration::{
            EnrollmentIssueConfigurationAdapter, EnrollmentIssueConfigurationInput,
            EnrollmentIssueOriginParser, ParsedEnrollmentIssueOrigin,
        },
        authenticated_enrollment_lifecycle_route::EnrollmentLifecycleNonceHasher,
        leaderboard_ordinary_dispatch::{
            LeaderboardOrdinaryDispatchBody, LeaderboardOrdinaryDispatchInput,
        },
        native_enrollment_lifecycle_input::AutomaticEnrollmentInstallationNonce,
    },
    contract::generated_seo::{JsonObject, JsonValue},
    http::{
        body_policy::BodyMeta,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, RequestBodyFrame},
        http_ingress_root_application::BoundHttpIngressHandoff,
        http_ingress_root_execution::{
            HttpIngressPreparation, HttpIngressPrepared, prepare_bound_http_native,
        },
        native_access::{
            AuthorizedNativeAccess, NativeAccessEffects, NativeAuthenticationResult, NativeRateKey,
            NativeRateObservation,
            candidate::{
                NativeCandidateDecodeFailure, NativeCandidateDecoder, NativeCandidateEffects,
                NativeCandidateJsonInput, NativeDecodedCandidate,
            },
            config::{NativeConfigEffectFailure, NativeConfigEffects, NativeConfigHandlerResponse},
            revoke::{NativeRevokeEffectFailure, NativeRevokeEffects},
            status::NativeStatusEffects,
        },
        native_candidate_receipt_identity::CandidateKeyPepper,
        native_candidate_receipt_service::CommittedNativeCandidateReceiptResponse,
        native_candidate_response::NativeCandidateHandlerFailure,
        native_candidate_semantics::{
            NativeCandidateField, NativeCandidateString, NativeCandidateValue,
            NativeCheckinCandidate,
        },
        native_config_service_output::read_native_config_service_output,
        native_configuration::{
            AutomaticNativeEndpointUrls, NativeConfigurationPorts, ParsedNativeConfigurationUrl,
        },
        native_ingress_gate::{NativeIngressHead, NativeIngressPolicy},
        native_policy_service_adapter::CommittedNativeStatusResponse,
        native_policy_status::NativePolicyStatusHandlerFailure,
        native_revoke_service_adapter::CommittedNativeRevokeResponse,
        native_terminal_application::{
            NativeBodyFreeEffects, NativeCandidateReadCompletion, NativeCandidateRejection,
            NativeCandidateTerminalOutput, NativeTerminalIntakeMetadata, NativeTerminalPreparation,
            run_native_body_free_terminal, run_native_candidate_terminal,
        },
        native_terminal_config_loader::{
            DecodedStoredTerminalRegion, StoredTerminalRegionJsonPort,
        },
        rate_limit::{IpPartition, LimitHit, MemoryLimiter, NativeLimit},
    },
    native_checkin_policy::AutomaticCheckinNativeScope,
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
        native_enrollment_token_timing::EnrollmentTokenPolicyOverrides,
    },
};
use sha2::{Digest, Sha256};
use std::{
    env, io,
    sync::{Arc, Mutex},
    time::Instant,
};

const LIMIT_STAGES: [NativeLimit; 4] = [
    NativeLimit::IpBurst,
    NativeLimit::IpDaily,
    NativeLimit::EnrollmentBurst,
    NativeLimit::EnrollmentDaily,
];

/// project one decoded disable body without accepting inherited or synthetic fields
pub(super) fn automatic_enrollment_disable_input(
    value: &serde_json::Value,
) -> LeaderboardOrdinaryDispatchInput<'_> {
    let fields = value.as_object();
    LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::DisableEnrollments(
            AuthenticatedEnrollmentDisableBody {
                field_count: fields.map_or(0, serde_json::Map::len),
                expected_subject: fields
                    .and_then(|fields| fields.get("expectedSubject"))
                    .and_then(serde_json::Value::as_str),
            },
        ),
    }
}

/// project the already decoded request body into the generated lifecycle JSON contract
pub(super) fn automatic_enrollment_lifecycle_json(value: &serde_json::Value) -> JsonValue {
    match value {
        serde_json::Value::Null => JsonValue::Null,
        serde_json::Value::Bool(value) => JsonValue::Boolean(*value),
        serde_json::Value::Number(value) => JsonValue::Number(value.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(value) => JsonValue::String(value.clone()),
        serde_json::Value::Array(values) => JsonValue::Array(
            values
                .iter()
                .map(automatic_enrollment_lifecycle_json)
                .collect(),
        ),
        serde_json::Value::Object(fields) => JsonValue::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), automatic_enrollment_lifecycle_json(value)))
                .collect::<JsonObject>(),
        ),
    }
}

/// sample the millisecond clock consumed by typed enrollment account owners
pub(super) fn automatic_enrollment_now() -> Option<EnrollmentCleanupDateMilliseconds> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())?;
    EnrollmentCleanupDateMilliseconds::new(millis)
}

pub(super) struct NativeHttp {
    database: native_sql::Database,
    candidate_pepper: Option<Arc<str>>,
    terminals: Option<Arc<TerminalActor>>,
    limits: [Mutex<Limiter>; 4],
    started: Instant,
    production: bool,
}

struct Limiter {
    store: MemoryLimiter<String>,
    period: u64,
}

impl NativeHttp {
    /// enable native requests only with a configured dedicated token key
    pub(super) async fn configure(
        database: Option<&ReadinessDatabase>,
        deployed: bool,
        tls: bool,
        terminals: Option<Arc<TerminalActor>>,
    ) -> io::Result<Option<Self>> {
        let pepper = if deployed {
            match env::var("LEADERBOARD_AUTOMATIC_TOKEN_PEPPER") {
                Ok(value) => value,
                Err(env::VarError::NotPresent) => return Ok(None),
                Err(_) => return Err(io::Error::other("invalid native enrollment key")),
            }
        } else {
            match env::var("FERRY_LOCAL_ENABLE_NATIVE_FIXTURE") {
                Err(env::VarError::NotPresent) => return Ok(None),
                Ok(flag) if flag == "1" && tls => {}
                _ => return Err(io::Error::other("native fixture requires local TLS")),
            }
            database
                .ok_or_else(|| io::Error::other("native fixture database missing"))?
                .verify_fixture()
                .await?;
            "isolated-native-key-only-2026-fixture".to_owned()
        };
        // a configured candidate key takes precedence over the token key
        let candidate_pepper = if deployed {
            match env::var("LEADERBOARD_AUTOMATIC_CANDIDATE_KEY_PEPPER") {
                Ok(value)
                    if value.len() <= 16_384 && CandidateKeyPepper::from_utf8(&value).is_ok() =>
                {
                    Some(Arc::from(value))
                }
                Err(env::VarError::NotPresent) => None,
                _ => return Err(io::Error::other("invalid native candidate key")),
            }
        } else {
            None
        };
        let database = database.ok_or_else(|| io::Error::other("native database missing"))?;
        let limits = LIMIT_STAGES.map(|stage| {
            let policy = stage.policy();
            let override_limit = if deployed {
                env::var(policy.environment_variable).ok()
            } else {
                None
            };
            Mutex::new(Limiter {
                store: MemoryLimiter::new(policy, override_limit.as_deref()),
                period: 0,
            })
        });
        Ok(Some(Self {
            database: native_sql::Database::new(database, pepper)?,
            candidate_pepper,
            terminals,
            limits,
            started: Instant::now(),
            production: deployed,
        }))
    }

    /// retire pooled enrollment sessions after the request drain
    pub(super) async fn close(&self) {
        self.database.close().await;
    }

    /// create one request-local subject feature admission owner
    pub(super) fn automatic_enrollment_admission(
        &self,
    ) -> impl ferry_application::api::authenticated_enrollment_revoke_route::AuthenticatedEnrollmentAdmission<Error = native_sql::PgError>
    {
        self.database.clone()
    }

    /// create one request-local automatic-enrollment account transaction owner
    pub(super) fn automatic_enrollment_account_database(
        &self,
    ) -> impl ferry_application::persistence::authenticated_enrollment_account::AuthenticatedEnrollmentAccountDatabase<Error = native_sql::PgError>
    {
        self.database.enrollment_account_database()
    }

    /// create one request-local subject-owned enrollment revocation owner
    pub(super) fn automatic_enrollment_revoke_database(
        &self,
    ) -> impl ferry_application::persistence::native_enrollment_revocation::NativeEnrollmentRevocationDatabase<Error = native_sql::PgError>
    {
        self.database.enrollment_revoke_database()
    }

    /// create one request-local enrollment creation transaction owner
    pub(super) fn automatic_enrollment_create_database(
        &self,
    ) -> impl ferry_application::persistence::native_enrollment_create_service::NativeEnrollmentCreateServiceDatabase<Error = native_sql::PgError>
    {
        self.database.enrollment_create_database()
    }

    /// create one request-local enrollment health and acknowledgement owner
    pub(super) fn automatic_enrollment_health_database(
        &self,
    ) -> impl ferry_application::persistence::native_enrollment_health_ack_service::NativeEnrollmentHealthAckServiceDatabase<Error = native_sql::PgError>
    {
        self.database.enrollment_health_database()
    }

    /// create one request-local enrollment rotation transaction owner
    pub(super) fn automatic_enrollment_rotation_database(
        &self,
    ) -> impl ferry_application::persistence::native_enrollment_rotate_service::NativeEnrollmentRotationServiceDatabase<Error = native_sql::PgError>
    {
        self.database.enrollment_rotation_database()
    }

    /// create one terminal-configuration readiness owner for issuance
    pub(super) fn automatic_enrollment_readiness(&self) -> native_sql::EnrollmentReadiness {
        self.database.enrollment_readiness()
    }

    /// create one credential issuer that never persists plaintext bearer material
    pub(super) fn automatic_enrollment_issuer(&self) -> native_sql::EnrollmentIssuer {
        self.database.enrollment_issuer()
    }

    /// create one stateless installation nonce hashing owner
    pub(super) fn automatic_enrollment_nonce_hasher(&self) -> EnrollmentNonceHasher {
        EnrollmentNonceHasher
    }

    /// bind issuance to the fixed server origin and already validated dedicated pepper
    pub(super) fn automatic_enrollment_issue_configuration(
        &self,
    ) -> EnrollmentIssueConfigurationAdapter<'_, ConfigPorts> {
        EnrollmentIssueConfigurationAdapter {
            input: EnrollmentIssueConfigurationInput {
                base_url: Some(BASE_ORIGIN),
                dedicated_pepper: Some(self.database.enrollment_pepper()),
                production: self.production,
                token_overrides: EnrollmentTokenPolicyOverrides::default(),
            },
            parser: &CONFIG_PORTS,
        }
    }

    /// emit the native guard or run one fully implemented body-free terminal
    pub(super) async fn write<'request>(
        &self,
        selected: BoundHttpIngressHandoff<'request>,
        meta: BodyMeta<'request>,
        headers: &'request hyper::HeaderMap,
        body: &[u8],
        ip: IpPartition,
        output: &mut Output,
    ) -> Result<bool, ()> {
        let preparation = prepare_bound_http_native(
            selected,
            |_| NativeTerminalIntakeMetadata {
                head: NativeIngressHead {
                    browser_origin: super::header_text(headers, "origin"),
                    content_encoding: super::header_text(headers, "content-encoding"),
                    body: meta,
                },
                policy: NativeIngressPolicy {
                    enforce_https: true,
                    enforce_origin: true,
                    normalized_origin: Some(BASE_ORIGIN),
                },
                ip,
                authorization: super::header_text(headers, "authorization"),
                trusted_origin: Some(BASE_ORIGIN),
                freshness: Default::default(),
            },
            RequestCodec::new,
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared { preparation, .. }) = preparation
        else {
            return Ok(false);
        };
        let ready = BodyOutputReadiness::Drained;
        match preparation {
            NativeTerminalPreparation::Refused(refusal) => Ok(matches!(
                refusal.settle(ready, output).map_err(|_| ())?,
                BodyErrorOutput::Written
            )),
            NativeTerminalPreparation::BodyFree(route) => Ok(matches!(
                run_native_body_free_terminal(
                    route,
                    ready,
                    &ConfigPorts,
                    NativeBodyFreeEffects {
                        config: &mut Effects(self),
                        status: &mut Effects(self),
                        revoke: &mut Effects(self),
                    },
                    output,
                )
                .await
                .map_err(|_| ())?,
                BodyErrorOutput::Written
            )),
            NativeTerminalPreparation::Candidate(reader) => {
                // the bounded transport has drained all admitted HTTP data
                let reader = match reader.frame(RequestBodyFrame::Data(body)) {
                    Ok(reader) => reader,
                    Err(NativeCandidateRejection::Refused(refusal)) => {
                        return Ok(matches!(
                            refusal.settle(ready, output).map_err(|_| ())?,
                            BodyErrorOutput::Written
                        ));
                    }
                    Err(NativeCandidateRejection::ReadFailed(_)) => return Err(()),
                };
                match reader.end() {
                    NativeCandidateReadCompletion::Accepted(candidate) => Ok(matches!(
                        run_native_candidate_terminal(
                            candidate,
                            ready.drained().expect("body drained"),
                            &mut CandidateDecoder::default(),
                            &mut Effects(self),
                            output,
                        )
                        .await
                        .map_err(|_| ())?,
                        NativeCandidateTerminalOutput::Written
                    )),
                    NativeCandidateReadCompletion::Refused(refusal) => Ok(matches!(
                        refusal.settle(ready, output).map_err(|_| ())?,
                        BodyErrorOutput::Written
                    )),
                    NativeCandidateReadCompletion::BodyHandoff(_) => Ok(false),
                    NativeCandidateReadCompletion::ReadFailed(_) => Err(()),
                }
            }
            NativeTerminalPreparation::Handoff(_) | NativeTerminalPreparation::Inconsistent(_) => {
                Ok(false)
            }
        }
    }
}

struct Effects<'a>(&'a NativeHttp);

impl NativeCandidateEffects for Effects<'_> {
    type Output = CommittedNativeCandidateReceiptResponse;

    /// run receipt admission only with a verified scoped enrollment
    async fn handle_candidate(
        &mut self,
        authorization: AuthorizedNativeAccess,
        candidate: NativeCheckinCandidate<'_>,
    ) -> Result<Self::Output, NativeCandidateHandlerFailure> {
        self.0
            .database
            .candidate(
                authorization,
                candidate,
                self.0.candidate_pepper.clone(),
                self.0.terminals.clone(),
            )
            .await
    }
}

#[derive(Default)]
struct CandidateDecoder {
    object: serde_json::Map<String, serde_json::Value>,
}

struct CandidateFields<'a>(Vec<NativeCandidateField<'a>>);

impl NativeDecodedCandidate for CandidateFields<'_> {
    /// retain only the strictly decoded top-level shape
    fn as_value(&self) -> NativeCandidateValue<'_> {
        NativeCandidateValue::Object(&self.0)
    }
}

impl NativeCandidateDecoder for CandidateDecoder {
    type Decoded<'a> = CandidateFields<'a>;

    /// preserve body-parser JSON syntax failures before candidate validation
    fn decode<'a>(
        &'a mut self,
        input: NativeCandidateJsonInput<'a>,
    ) -> Result<Self::Decoded<'a>, NativeCandidateDecodeFailure> {
        use serde_json::Value;
        let text = super::request_codec::json_text(input.bytes, Some(input.charset))
            .ok_or(NativeCandidateDecodeFailure::Unavailable)?;
        // empty transport is an ordinary empty object in body-parser
        if text.is_empty() {
            self.object.clear();
        } else {
            let Value::Object(object) = serde_json::from_str(&text)
                .map_err(|_| NativeCandidateDecodeFailure::MalformedPayload)?
            else {
                return match text.trim_ascii_start().as_bytes().first() {
                    // an array passes strict JSON but is not a semantic candidate
                    Some(b'[') => Ok(CandidateFields(Vec::new())),
                    _ => Err(NativeCandidateDecodeFailure::MalformedPayload),
                };
            };
            self.object = object;
        }
        Ok(CandidateFields(
            self.object
                .iter()
                .map(|(key, value)| NativeCandidateField {
                    key,
                    value: match value {
                        Value::Null => NativeCandidateValue::Null,
                        Value::Bool(value) => NativeCandidateValue::Boolean(*value),
                        Value::Number(value) => {
                            NativeCandidateValue::Number(value.as_f64().unwrap_or(f64::NAN))
                        }
                        Value::String(value) => {
                            NativeCandidateValue::String(NativeCandidateString::Utf8(value))
                        }
                        Value::Array(_) => NativeCandidateValue::Array,
                        Value::Object(_) => NativeCandidateValue::Object(&[]),
                    },
                })
                .collect(),
        ))
    }
}

/// expose only fixed endpoint URL and canonical digest operations to config custody
pub(super) struct ConfigPorts;

static CONFIG_PORTS: ConfigPorts = ConfigPorts;

const CANDIDATES: &str = "/api/leaderboards/native/candidates";
const CONFIG: &str = "/api/leaderboards/native/config";
const ENROLLMENT: &str = "/api/leaderboards/native/enrollment";
const STATUS: &str = "/api/leaderboards/native/status";

impl NativeConfigurationPorts for ConfigPorts {
    type DigestError = std::convert::Infallible;

    /// accept only canonical URLs the deployment constructs itself
    fn parse_url(&self, input: &str) -> Option<ParsedNativeConfigurationUrl> {
        let path = match input.strip_prefix(BASE_ORIGIN)? {
            "" => "/",
            value => value,
        };
        // do not normalize an untrusted authority, query, or path variant
        if !["/", CANDIDATES, CONFIG, ENROLLMENT, STATUS].contains(&path) {
            return None;
        }
        Some(ParsedNativeConfigurationUrl {
            protocol: "https:".to_owned(),
            origin: BASE_ORIGIN.to_owned(),
            pathname: path.to_owned(),
            search: String::new(),
            hash: String::new(),
            username: String::new(),
            password: String::new(),
        })
    }

    /// hash the existing canonical geometry bytes without a JSON transformation
    fn sha256(&self, input: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        Ok(Sha256::digest(input).into())
    }
}

impl EnrollmentIssueOriginParser for ConfigPorts {
    /// parse only the fixed canonical origin already accepted by native configuration
    fn parse_enrollment_issue_origin(
        &self,
        configured: &str,
    ) -> Option<ParsedEnrollmentIssueOrigin> {
        let url = self.parse_url(configured)?;
        Some(ParsedEnrollmentIssueOrigin {
            url,
            hostname: "ferry.fyi".to_owned(),
        })
    }
}

/// hash validated installation identities without retaining their source text
pub(super) struct EnrollmentNonceHasher;

impl EnrollmentLifecycleNonceHasher for EnrollmentNonceHasher {
    type Error = std::convert::Infallible;

    /// produce the canonical lowercase SHA-256 identity used by persistence rows
    fn installation_nonce_hash(
        &mut self,
        nonce: AutomaticEnrollmentInstallationNonce<'_>,
    ) -> Result<String, Self::Error> {
        let digest = Sha256::digest(nonce.as_str().as_bytes());
        Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredRegion {
    latitude_e7: f64,
    longitude_e7: f64,
    radius_millimeters: f64,
    terminal_id: String,
}

impl StoredTerminalRegionJsonPort for ConfigPorts {
    type Error = ();

    /// decode only exact persisted objects before canonical byte verification
    fn parse_stored_terminal_regions(
        &self,
        input: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, ()> {
        // bound hydration even if an invalid row was inserted out of band
        if input.len() > 64 * 1024 {
            return Err(());
        }
        let values = serde_json::from_str::<Vec<StoredRegion>>(input).map_err(|_| ())?;
        Ok(values
            .into_iter()
            .map(|value| DecodedStoredTerminalRegion {
                latitude_e7: value.latitude_e7,
                longitude_e7: value.longitude_e7,
                radius_millimeters: value.radius_millimeters,
                terminal_id: value.terminal_id,
            })
            .collect())
    }
}

impl NativeConfigEffects for Effects<'_> {
    /// issue physical snapshot and policy reads after the scoped config check
    async fn get_config(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> Result<NativeConfigHandlerResponse, NativeConfigEffectFailure> {
        read_native_config_service_output(&self.0.database, authorization, || {
            Some(AutomaticNativeEndpointUrls {
                candidates: format!("{BASE_ORIGIN}{CANDIDATES}").into(),
                config: format!("{BASE_ORIGIN}{CONFIG}").into(),
                enrollment: format!("{BASE_ORIGIN}{ENROLLMENT}").into(),
                status: format!("{BASE_ORIGIN}{STATUS}").into(),
            })
        })
        .await
        .map(NativeConfigHandlerResponse::Durable)
    }
}

impl NativeAccessEffects for Effects<'_> {
    /// apply one stage's exact key and window without sharing keys across budgets
    fn take_slot(&mut self, stage: NativeLimit, key: NativeRateKey<'_>) -> NativeRateObservation {
        let value = match key {
            NativeRateKey::Ip(ip) => ip.to_string(),
            NativeRateKey::Enrollment(digest) => digest.to_owned(),
        };
        let digest = Sha256::digest(value.as_bytes());
        let index = LIMIT_STAGES
            .iter()
            .position(|candidate| *candidate == stage)
            .expect("native stage");
        let now_ms = self.0.started.elapsed().as_millis() as u64;
        let effective_window_ms = stage.policy().window_ms;
        let hit = self.0.limits[index].lock().map_or(
            LimitHit {
                limit: 0,
                used: 1,
                reset_at_ms: now_ms + effective_window_ms,
            },
            |mut limiter| {
                let period = now_ms / effective_window_ms;
                // at most one previous window can still contain active partitions
                for _ in 0..period.saturating_sub(limiter.period).min(2) {
                    limiter.store.rotate();
                }
                limiter.period = period;
                limiter.store.hit(value, now_ms)
            },
        );
        NativeRateObservation {
            hit,
            now_ms,
            effective_window_ms,
            key_digest_prefix: digest[..6].try_into().expect("digest width"),
        }
    }

    /// execute the scoped locked bearer verification
    async fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        token: &str,
    ) -> NativeAuthenticationResult {
        self.0.database.authenticate(scope, token).await
    }
}

impl NativeStatusEffects for Effects<'_> {
    type Output = CommittedNativeStatusResponse;

    /// admit the native policy projection only from the validated status token
    async fn get_status(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> Result<Self::Output, NativePolicyStatusHandlerFailure> {
        self.0.database.status(authorization).await
    }
}

impl NativeRevokeEffects for Effects<'_> {
    type Output = CommittedNativeRevokeResponse;

    /// revoke only the scope-bound existing enrollment
    async fn revoke(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> Result<Self::Output, NativeRevokeEffectFailure> {
        self.0.database.revoke(authorization).await
    }
}
