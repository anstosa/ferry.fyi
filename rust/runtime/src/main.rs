//! HTTP/1 transport for the existing Rust application owners.
#![forbid(unsafe_code)]

extern crate ferry_application;

mod account_email_verification;
mod account_http;
mod account_sql;
mod ad_exposure_cleanup_sql;
mod ad_report_http;
mod admin_ads_sql;
mod admin_content_sql;
mod admin_http;
mod admin_leaderboard_sql;
mod admin_notification_sql;
mod admin_operation_sql;
mod admin_settings_sql;
mod admin_user_sql;
mod auth0_fixture_https;
mod auth_guard_fixture;
mod aws_request_signing;
mod browser_camera_documents;
mod browser_documents;
mod browser_fare_documents;
mod browser_terminal_documents;
mod bulletin_publication;
mod camera_capture_runtime;
mod camera_crop_http;
mod camera_debug_detect;
mod camera_diagnostic_runtime;
mod camera_diagnostic_store;
mod camera_line_read;
mod camera_line_runtime;
mod camera_shadow_trial;
mod capacity_retention_sql;
mod content_sql;
mod demand_event_runtime;
mod deployment_profile;
mod development_alert_http;
mod dpop_fixture;
mod fare_cache_json;
mod fare_http;
mod fare_sql;
mod feature_auth;
mod feature_sql;
mod fixture_https;
mod forecast_benchmark_worker;
mod forecast_compute_fixture;
mod forecast_holiday_https;
mod forecast_runtime;
mod forecast_sql_scalar;
mod foreground_leaderboard_http;
mod google_monitoring;
mod google_places_https;
mod google_routes_https;
mod google_usage_sql;
mod historical_schedule;
mod historical_schedule_sql;
mod http_tls;
mod jwt_claims;
mod jwt_signature;
mod leaderboard_documents;
mod live_scheduler;
mod native_http;
mod native_sql;
mod noaa_tide_https;
mod noaa_tide_job_fixture;
mod notification_delivery;
mod notification_http;
mod notification_sql;
mod nws_alerts;
mod nws_geography;
mod nws_http;
mod open_meteo_https;
mod openai_camera_annotation_json;
mod openai_camera_https;
mod openai_camera_prepare;
mod openai_camera_runtime;
mod openai_camera_state;
mod operation_lease_sql;
mod operation_telemetry;
mod ota_release_index;
mod owner_lock;
mod paid_places_http;
mod postgres;
mod postgres_tls;
mod production_http;
mod public_ads_http;
mod public_ads_sql;
mod public_leaderboard_sql;
mod published_assets;
mod push_runtime;
mod readiness_probe;
mod renderer_actor;
mod renderer_process;
mod renderer_release;
mod renderer_wire;
mod request_codec;
mod request_query;
mod response_codec;
mod revenuecat_auth;
mod revenuecat_envelope;
mod revenuecat_http;
mod revenuecat_inbox_sql;
mod revenuecat_production;
mod revenuecat_wire_fixture;
mod revocation_sql;
mod sailing_recommendations_runtime;
mod scheduler_runtime;
mod scheduler_work_queue;
mod static_delivery;
mod terminal_actor;
mod terminal_dock_sql;
mod ticket_email;
mod ticket_email_forwardemail;
mod ticket_http;
mod ticket_pdf;
mod ticket_pdf_codec;
mod ticket_pdf_store;
mod ticket_wallet;
mod tide_forecast_sql;
mod weather_forecast_job_fixture;
mod weather_forecast_sql;
mod wsf_bulletin_sql;
mod wsf_https;
mod wsf_json;
mod wsf_live;
mod wsf_notification_clock;
mod wsf_notification_port;
mod wsf_notification_runner;
mod wsf_notification_observation;
mod wsf_refresh_http;
mod wsf_schedule_live;
mod wsf_schedule_sql;
mod wsf_seed_catalog;
mod wsf_seed_input;
mod wsf_seed_models;
mod wsf_short_sql;

use bytes::Bytes;
use ferry_application::{
    api::{
        account_ordinary_dispatch::IosMigrationLinkInput,
        authenticated_enrollment_lifecycle_route::{
            EnrollmentLifecycleCommonPorts, EnrollmentLifecycleCreatePorts,
            EnrollmentLifecycleHealthAckPorts, EnrollmentLifecycleRotatePorts,
        },
        authenticated_enrollment_revoke_route::AuthenticatedEnrollmentRevokeStatusPort,
        authenticated_leaderboard_route::AuthenticatedLeaderboardStatusPort,
        ios_migration_route_wire::IosMigrationAdmission,
        leaderboard_ordinary_dispatch::{
            LeaderboardOrdinaryDispatchBody, LeaderboardOrdinaryDispatchInput,
        },
        leaderboards::PublicLeaderboardPeriodQuery,
        ordinary_account_delete_application::{
            OrdinaryLeaderboardDeleteTerminalPorts, OrdinaryUserDeleteTerminalPorts,
            execute_ordinary_leaderboard_account_delete_terminal,
            execute_ordinary_user_account_delete_terminal,
        },
        ordinary_account_extended_mutation_terminal_application::{
            OrdinaryIosLinkTerminalPorts, OrdinaryIosVerificationTerminalPorts,
            execute_ordinary_ios_migration_link_terminal,
            execute_ordinary_ios_migration_verification_terminal,
        },
        ordinary_account_mutation_application::{
            OrdinaryAccountMutation, OrdinaryUserSettingsUpdateTerminalPorts,
            execute_authorized_ordinary_ticket_delete,
            execute_ordinary_user_settings_update_terminal,
        },
        ordinary_account_read_application::OrdinaryAccountRead,
        ordinary_account_read_terminal_application::execute_ordinary_current_user_read_terminal,
        ordinary_account_status_application::{
            OrdinaryAccountStatusRead, execute_ordinary_feature_me_read,
            execute_ordinary_ios_migration_status_read, execute_ordinary_supporter_status_read,
        },
        ordinary_api_dispatch::{OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment},
        ordinary_cached_schedule_post_application::start_cached_schedule_post,
        ordinary_cached_wsf::{
            OrdinaryWsfRead, execute_bulletin_freshness_read, start_terminal_wsf_read,
            start_vessel_wsf_read,
        },
        ordinary_fare_quote_application::OrdinaryFareQuotePorts,
        ordinary_fare_quote_terminal_application::execute_ordinary_fare_quote_terminal,
        ordinary_ingress_policy_wire::{
            OrdinaryRequiredAuthRefusal, finalize_ordinary_required_auth_refusal,
        },
        ordinary_ios_migration_application::OrdinaryIosMigrationExecution,
        ordinary_leaderboard_account_mutation_application::{
            OrdinaryLeaderboardAccountMutation, execute_ordinary_leaderboard_account_mutation,
            reject_ordinary_leaderboard_account_mutation,
        },
        ordinary_leaderboard_account_read_application::{
            OrdinaryLeaderboardAccountRead, execute_ordinary_leaderboard_account_read,
        },
        ordinary_leaderboard_enrollment_account_application::{
            OrdinaryLeaderboardEnrollmentDisableTerminalPorts,
            OrdinaryLeaderboardEnrollmentListTerminalPorts,
            OrdinaryLeaderboardEnrollmentRevokeTerminalPorts,
            execute_ordinary_leaderboard_enrollment_disable_terminal,
            execute_ordinary_leaderboard_enrollment_list_terminal,
            execute_ordinary_leaderboard_enrollment_revoke_terminal,
        },
        ordinary_leaderboard_enrollment_lifecycle_application::{
            OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts,
            OrdinaryLeaderboardEnrollmentCreateTerminalPorts,
            OrdinaryLeaderboardEnrollmentHealthTerminalPorts,
            OrdinaryLeaderboardEnrollmentRotateTerminalPorts,
            execute_ordinary_leaderboard_enrollment_create_terminal,
            execute_ordinary_leaderboard_enrollment_health_update_terminal,
            execute_ordinary_leaderboard_enrollment_rotate_terminal,
            execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal,
        },
        ordinary_nonadmin_root_application::{NonAdminOrdinaryIntake, NonAdminOrdinaryOwner},
        ordinary_ota_manifest_application::{OrdinaryOtaManifest, execute_ordinary_ota_manifest},
        ordinary_public_leaderboard_application::{
            OrdinaryPublicLeaderboardRead, execute_ordinary_public_leaderboard_read,
        },
        ordinary_public_nonwsf_application::{
            OrdinaryPublicFareCatalogPorts, OrdinaryPublicNonWsfRead,
            execute_ordinary_public_fare_catalog_read, execute_ordinary_public_feature_read,
        },
        ordinary_schedule_read_application::{
            start_current_schedule_read, start_dated_schedule_read,
        },
        ordinary_supporter_application::{
            OrdinarySupporterMutation, execute_ordinary_supporter_preferences,
            execute_ordinary_supporter_reconcile,
        },
        public_fare_route::{PublicFareCatalogQuery, PublicFareRouteStatusPort},
        public_nonwsf_dispatch::PublicNonWsfDispatchInput,
        supporter_management_route_wire::SupporterManagementRouteStatusPort,
        supporter_status_route_wire::SupporterStatusRouteStatusPort,
        user_route_wire::UserRouteStatusPort,
        user_update::UserUpdateJson,
        wsf_public_route_wire::WsfPublicRouteStatusPort,
    },
    contract::WsfStatus,
    http::{
        api_policy::RequestOrigin,
        application_auth::{AuthDecision, AuthFailure, AuthInput},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
        },
        coordinated_readiness::{ReadinessCoordinator, ReadinessEffect},
        framed_request_body::{BodyOutputReadiness, RequestBodyFrame},
        freshness::Freshness,
        http_date::{HeaderDate, parse_header_date},
        http_ingress_root_application::{
            HttpIngressHandoffOwner, HttpIngressResponseContext, HttpIngressRootOutcome,
            execute_http_ingress_root,
        },
        http_ingress_root_execution::{
            HttpIngressPreparation, HttpIngressPrepared, OrdinaryCompletionPolicy,
            OrdinaryHttpBodyOutput, OrdinaryHttpBodyPreparation, OrdinaryHttpRequestMetadata,
            complete_bound_http_ordinary, prepare_bound_http_ordinary,
        },
        http_security::HttpSecurityPolicy,
        ingress_dispatch::IngressRequest,
        ingress_probe_handoff::IngressProbeHandoff,
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch,
        },
        probe_web_ingress::{BoundWebBody, WebBodyPreparation},
        rate_limit::IpPartition,
        revenue_cat_webhook::{WebhookEnvironment, webhook_environment},
        web_body_error_application::{
            WebBodyFailureWire, WebBodyOutput, WebBodyPreparationWire, finalize_web_body_failure,
            finalize_web_body_preparation,
        },
    },
};
use futures_util::future::{Either, select};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Incoming},
    header::{HeaderName, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    env, io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    signal::unix::{Signal, SignalKind, signal},
    sync::{Semaphore, watch},
    task::JoinSet,
    time::timeout,
};

const HTTP_DRAIN: Duration = Duration::from_secs(2);

type DeliveryBody = UnsyncBoxBody<Bytes, io::Error>;
type Reply = Response<DeliveryBody>;

/// Keep buffered terminals and streaming files behind one physical writer.
fn buffered_body(bytes: Bytes) -> DeliveryBody {
    Full::new(bytes)
        .map_err(|never| match never {})
        .boxed_unsync()
}

/// Accept an unambiguous instant without guessing the runtime's local timezone.
fn utc_header(value: Option<&str>) -> Option<i64> {
    match parse_header_date(value) {
        HeaderDate::UtcMillis(time) => Some(time),
        _ => None,
    }
}

#[derive(Debug)]
struct InvalidOutput;

#[derive(Default)]
struct Output {
    status: Option<StatusCode>,
    headers: hyper::HeaderMap,
    end: Option<DeliveryBody>,
}

/// Map typed application fields to wire names at the transport boundary.
fn field(name: Name) -> HeaderName {
    let name = match name {
        Name::CacheControl => "cache-control",
        Name::CdnCacheControl => "cdn-cache-control",
        Name::SurrogateControl => "surrogate-control",
        Name::AccessControlAllowOrigin => "access-control-allow-origin",
        Name::AccessControlAllowMethods => "access-control-allow-methods",
        Name::AccessControlAllowHeaders => "access-control-allow-headers",
        Name::StrictTransportSecurity => "strict-transport-security",
        Name::Location => "location",
        Name::Allow => "allow",
        Name::ContentSecurityPolicy => "content-security-policy",
        Name::ContentSecurityPolicyReportOnly => "content-security-policy-report-only",
        Name::PermissionsPolicy => "permissions-policy",
        Name::ReferrerPolicy => "referrer-policy",
        Name::XFrameOptions => "x-frame-options",
        Name::RateLimit => "ratelimit",
        Name::RateLimitPolicy => "ratelimit-policy",
        Name::RetryAfter => "retry-after",
        Name::WwwAuthenticate => "www-authenticate",
        Name::XRobotsTag => "x-robots-tag",
        Name::XContentTypeOptions => "x-content-type-options",
        Name::AcceptRanges => "accept-ranges",
        Name::LastModified => "last-modified",
        Name::ContentRange => "content-range",
        Name::ContentEncoding => "content-encoding",
        Name::ContentLanguage => "content-language",
        Name::ContentDisposition => "content-disposition",
        Name::ContentType => "content-type",
        Name::ContentLength => "content-length",
        Name::TransferEncoding => "transfer-encoding",
        Name::Etag => "etag",
    };
    HeaderName::from_static(name)
}

/// Let Hyper reject values that cannot be represented as one HTTP header.
fn value(raw: Value<'_>) -> Result<HeaderValue, InvalidOutput> {
    match raw {
        Value::Text(value) => HeaderValue::from_str(value).map_err(|_| InvalidOutput),
        Value::Length(value) => Ok(HeaderValue::from(value)),
        Value::FileLength(value) | Value::Seconds(value) => Ok(HeaderValue::from(value)),
    }
}

impl BufferedResponseSink for Output {
    type Error = InvalidOutput;

    /// Stage a transport-valid status.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.status = Some(StatusCode::from_u16(status).map_err(|_| InvalidOutput)?);
        Ok(())
    }

    /// Replace the field without committing the response.
    fn set(&mut self, name: Name, raw: Value<'_>) -> Result<(), Self::Error> {
        self.headers.insert(field(name), value(raw)?);
        Ok(())
    }

    /// Preserve separately observed fields in order.
    fn append(&mut self, name: Name, raw: Value<'_>) -> Result<(), Self::Error> {
        self.headers.append(field(name), value(raw)?);
        Ok(())
    }

    /// Keep earlier Vary tokens in their original order.
    fn vary(&mut self, tokens: &str) -> Result<(), Self::Error> {
        let mut fields: Vec<_> = self
            .headers
            .get_all("vary")
            .iter()
            .map(|field| field.to_str().map_err(|_| InvalidOutput))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flat_map(|field| field.split(',').map(str::trim))
            .filter(|field| !field.is_empty())
            .collect();
        // only append variants the application has not already staged
        for token in tokens
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            if !fields.iter().any(|field| field.eq_ignore_ascii_case(token)) {
                fields.push(token);
            }
        }
        let value = HeaderValue::from_str(&fields.join(", ")).map_err(|_| InvalidOutput)?;
        self.headers.insert("vary", value);
        Ok(())
    }

    /// Remove a field superseded by application response rules.
    fn remove(&mut self, name: Name) -> Result<(), Self::Error> {
        self.headers.remove(field(name));
        Ok(())
    }

    /// Buffer at most one terminal response for the physical writer.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        // a second terminal is an application error, not another response
        if self.end.is_some() {
            return Err(InvalidOutput);
        }
        self.end = Some(buffered_body(
            body.map_or_else(Bytes::new, Bytes::copy_from_slice),
        ));
        Ok(())
    }
}

impl Output {
    /// Commit exactly one application terminal to the socket transport.
    fn finish(self) -> Result<Reply, InvalidOutput> {
        let mut reply = Response::new(self.end.ok_or(InvalidOutput)?);
        *reply.headers_mut() = self.headers;
        *reply.status_mut() = self.status.ok_or(InvalidOutput)?;
        Ok(reply)
    }
}

const CAMERA_DEVELOPMENT_HOST: &str = "dev.ferry.fyi";
const CAMERA_DEVELOPMENT_ORIGIN: &str = "https://dev.ferry.fyi";

struct State {
    started: Instant,
    deployed: bool,
    live_camera_development_auth: bool,
    development_host: bool,
    production_http: bool,
    readiness: ReadinessCoordinator,
    database: Option<postgres::ReadinessDatabase>,
    revenuecat: Option<revenuecat_http::RevenueCatHttp>,
    paid_places: Option<paid_places_http::PaidPlacesHttp>,
    fares: Option<fare_http::Fares>,
    weather: nws_http::Weather,
    feature_auth: Option<feature_auth::FeatureAuth>,
    accounts: Option<Arc<account_http::Database>>,
    account_email_resend: account_email_verification::Cooldown,
    ticket: Option<ticket_http::TicketHttp>,
    ticket_email: Option<Arc<ticket_email::Runtime>>,
    ticket_pdf_upload: Option<ticket_pdf::Upload>,
    foreground: Option<Arc<foreground_leaderboard_http::Database>>,
    development_alert: Option<development_alert_http::DevelopmentAlertHttp>,
    camera_crop: Option<camera_crop_http::Crop>,
    admin: Option<admin_http::AdminHttp>,
    push: Option<Arc<push_runtime::Runtime>>,
    notifications: Option<notification_sql::Database>,
    ads: Option<public_ads_sql::Database>,
    ad_reports: Option<ad_report_http::Reports>,
    native: Option<native_http::NativeHttp>,
    ota_release_index: Option<ota_release_index::OtaReleaseIndexAdapter>,
    features: Option<Arc<feature_sql::Database>>,
    leaderboards: Option<Arc<public_leaderboard_sql::Database>>,
    content: Option<Arc<content_sql::Database>>,
    accepting_effects: AtomicBool,
    probes: std::sync::Mutex<JoinSet<()>>,
    security: HttpSecurityPolicy,
    limits: OrdinaryApiRateLimits,
    static_limits: static_delivery::StaticLimits,
    assets: Option<published_assets::Assets>,
    browser: Option<Arc<browser_documents::Browser>>,
    bulletin_publication: Arc<bulletin_publication::BulletinPublication>,
    wsf_request_refresh: wsf_refresh_http::Refresh,
    camera_line: Option<Arc<camera_line_read::CameraLineRead>>,
    telemetry: Option<operation_telemetry::OperationTelemetry>,
    terminals: Option<Arc<terminal_actor::TerminalActor>>,
}

impl State {
    /// Count only selected API results that reached the HTTP response writer.
    fn finish_operation(
        &self,
        output: Output,
        operation: Option<&'static str>,
    ) -> Result<Option<Reply>, InvalidOutput> {
        let response = output.finish()?;
        // record only canonical ids and status codes
        if let (Some(sink), Some(id)) = (&self.telemetry, operation) {
            sink.record(id, response.status().as_u16());
        }
        Ok(Some(response))
    }

    /// Reflect successful static seed publication without claiming any live provider observation.
    fn wsf_status(&self) -> WsfStatus {
        // a full actor-owned source may supersede the seed only after proven publication
        if let Some(status) = self
            .terminals
            .as_ref()
            .and_then(|actor| actor.live_status())
        {
            return status;
        }
        // distinguish a live published cache from a retired worker
        if self
            .terminals
            .as_ref()
            .is_some_and(|actor| actor.is_ready())
        {
            WsfStatus {
                core_ready: Some(true),
                // a bundled seed does not prove that a live production refresh has succeeded
                offline: self.deployed,
                warming: Some(true),
            }
        } else {
            cold_wsf_status()
        }
    }

    /// Keep the shared database probe alive independently of any HTTP requester.
    fn start_probe(self: &Arc<Self>, effect: ReadinessEffect) {
        let state = Arc::clone(self);
        let mut probes = self.probes.lock().expect("readiness tasks");
        // reap older completed probes before retaining another task
        while probes.try_join_next().is_some() {}
        probes.spawn(async move {
            let deadline = tokio::time::Instant::from_std(effect.deadline());
            let work = async {
                match &state.database {
                    Some(database) => database.probe().await,
                    None => false,
                }
            };
            match tokio::time::timeout_at(deadline, work).await {
                Ok(available) => state
                    .readiness
                    .finish_probe(&effect, available, Instant::now()),
                Err(_) => state.readiness.expire_probe(&effect, Instant::now()),
            };
        });
    }

    /// Reap readiness tasks and release the local session after HTTP admission stops.
    async fn close_database(&self) {
        let mut probes = std::mem::take(&mut *self.probes.lock().expect("readiness tasks"));
        probes.shutdown().await;
        // finish independently admitted application reads within the same drain budget
        futures_util::future::join3(
            async {
                if let Some(features) = &self.features {
                    features.close().await;
                }
            },
            async {
                if let Some(content) = &self.content {
                    content.close().await;
                }
            },
            async {
                if let Some(leaderboards) = &self.leaderboards {
                    leaderboards.close().await;
                }
            },
        )
        .await;
        // close private data access only after the HTTP drain
        futures_util::future::join(
            async {
                if let Some(accounts) = &self.accounts {
                    accounts.close().await;
                }
            },
            async {
                if let Some(admin) = &self.admin {
                    admin.close().await;
                }
            },
        )
        .await;
        // the fixture inbox pool must drain before the common database transport closes
        if let Some(revenuecat) = &self.revenuecat {
            revenuecat.close().await;
        }
        // committed paid usage must settle before the common database transport closes
        if let Some(paid_places) = &self.paid_places {
            paid_places.close().await;
        }
        // stop fare warming and drain its SQL before closing the shared database
        if let Some(fares) = &self.fares {
            fares.close().await;
        }
        // release enrollment sessions only after native guarded requests have drained
        if let Some(native) = &self.native {
            native.close().await;
        }
        // drain durable mail only after scheduler and HTTP effects settle
        if let Some(ticket_email) = &self.ticket_email {
            ticket_email.close().await;
        }
        // release pdf import sessions after the authenticated http drain
        if let Some(upload) = &self.ticket_pdf_upload {
            upload.close().await;
        }
        // drain optional-auth ticket tasks before retiring the shared database
        if let Some(ticket) = &self.ticket {
            ticket.close().await;
        }
        // drain retained ad issue receipts before retiring their independent SQL sessions
        if let Some(ads) = &self.ads {
            ads.close().await;
        }
        // allow issued opaque-share reads to settle without exposing their contents
        if let Some(reports) = &self.ad_reports {
            reports.close().await;
        }
        // retire signed leaderboard sessions before the shared transport
        if let Some(foreground) = &self.foreground {
            foreground.close().await;
        }
        // retire the notification route sql owner after requests settle
        if let Some(notifications) = &self.notifications {
            notifications.close().await;
        }
        // retire the single final push-policy owner after both initiators drain
        if let Some(push) = &self.push {
            push.close().await;
        }
        // the session slot is no longer reachable by a running probe
        if let Some(database) = &self.database {
            database.close().await;
        }
    }
}

struct Json<'a>(Option<&'a str>);

impl OrdinaryCommonJsonDecoder for Json<'_> {
    type Decoded = serde_json::Value;

    /// Match the strict common parser's object/array and empty-body decisions.
    fn decode(&mut self, input: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        request_codec::json_value(input, self.0).ok_or(OrdinaryJsonDecodeFailure::InvalidRequest)
    }
}

/// Leave the data cache offline until its actual providers have initialized.
fn cold_wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(false),
        offline: true,
        warming: Some(true),
    }
}

struct CurrentWsfStatus<'a>(&'a State);

impl WsfPublicRouteStatusPort for CurrentWsfStatus<'_> {
    /// Read status at the selected response owner after all observations settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl AuthenticatedLeaderboardStatusPort for CurrentWsfStatus<'_> {
    /// Take the final status snapshot after the signed route settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl AuthenticatedEnrollmentRevokeStatusPort for CurrentWsfStatus<'_> {
    /// Keep WSF readiness in signed automatic enrollment error envelopes.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl UserRouteStatusPort for CurrentWsfStatus<'_> {
    /// sample the source status for the current-user envelope
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl PublicFareRouteStatusPort for CurrentWsfStatus<'_> {
    /// sample WSF status at the fare route's final response boundary
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl SupporterStatusRouteStatusPort for CurrentWsfStatus<'_> {
    /// sample the source status for the supporter envelope
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

impl SupporterManagementRouteStatusPort for CurrentWsfStatus<'_> {
    /// sample source status after the admitted management response
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.wsf_status()
    }
}

/// Produce an explicit unavailable reply instead of attempting an unwired operation.
fn refusal(status: StatusCode, close: bool) -> Reply {
    let mut result = Response::new(buffered_body(Bytes::new()));
    *result.status_mut() = status;
    result
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    // unread bodies must never leave a reusable connection
    if close {
        result
            .headers_mut()
            .insert("connection", HeaderValue::from_static("close"));
    }
    result
}

/// serve one exact wallet command behind the current account authorization fence
async fn dispatch_ticket_wallet(
    request: &Request<()>,
    incoming: Incoming,
    secure: bool,
    state: &State,
) -> Reply {
    let headers = request.headers();
    let origin = if state.development_host {
        CAMERA_DEVELOPMENT_ORIGIN
    } else {
        deployment_profile::BASE_ORIGIN
    };
    let host = if state.development_host {
        CAMERA_DEVELOPMENT_HOST
    } else {
        deployment_profile::BASE_AUTHORITY
    };
    let origin_header = header_text(headers, "origin");
    let trusted_origin = origin_header.is_none_or(|value| value == origin);
    // the account mutation uses the same fixed browser proof target as other private routes
    if !secure || header_text(headers, "host") != Some(host) || !trusted_origin {
        return wallet_reply(StatusCode::FORBIDDEN, Some("untrusted_origin"), None);
    }
    // acknowledge only the known same-origin post preflight
    if request.method() == Method::OPTIONS && origin_header == Some(origin) {
        let mut response = wallet_reply(StatusCode::NO_CONTENT, None, origin_header);
        response.headers_mut().insert(
            "access-control-allow-methods",
            HeaderValue::from_static("POST"),
        );
        response.headers_mut().insert(
            "access-control-allow-headers",
            HeaderValue::from_static("authorization,content-type,dpop"),
        );
        return response;
    }
    // reject unrelated methods and incompatible body shapes
    if request.method() != Method::POST {
        return wallet_reply(
            StatusCode::METHOD_NOT_ALLOWED,
            Some("method_not_allowed"),
            origin_header,
        );
    }
    let media = header_text(headers, "content-type")
        .and_then(|value| value.split(';').next())
        .map(str::trim);
    // accept only small json commands on the authenticated route
    if media != Some("application/json") || headers.contains_key("content-encoding") {
        return wallet_reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("invalid_ticket_wallet_command"),
            origin_header,
        );
    }
    let (Some(auth), Some(database), Some(accounts)) =
        (&state.feature_auth, &state.database, &state.accounts)
    else {
        return wallet_reply(
            StatusCode::SERVICE_UNAVAILABLE,
            Some("ticket_wallet_unavailable"),
            origin_header,
        );
    };
    let request_url = format!("{origin}{}", request.uri().path());
    let input = AuthInput {
        authorization: header_text(headers, "authorization"),
        dpop_proof: header_text(headers, "dpop"),
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: &request_url,
    };
    let admin_route = request.uri().path() == ticket_email::RECONCILE_PATH;
    let decision = if admin_route {
        auth.authorize_admin_request(database, input).await
    } else {
        auth.authorize_ticket_wallet(database, input).await
    };
    let user = match decision {
        Ok(AuthDecision::User(user)) => user,
        Ok(_) => {
            return wallet_reply(
                StatusCode::UNAUTHORIZED,
                Some("unauthorized"),
                origin_header,
            );
        }
        Err(AuthFailure::Validation(error) | AuthFailure::Revocation(error)) => {
            use ferry_application::http::api_policy::{ApiClass, ResponseStage, api_error};
            let error = api_error(
                ApiClass::Authenticated,
                ResponseStage::AfterApiWrapper,
                error.hints(),
            );
            let mut response = wallet_reply(
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                Some(error.code.wire()),
                origin_header,
            );
            // preserve the same upstream proof challenge used by existing account routes
            if let Some(challenge) = error
                .www_authenticate
                .and_then(|value| HeaderValue::from_str(value).ok())
            {
                response.headers_mut().insert("www-authenticate", challenge);
                response.headers_mut().insert(
                    "access-control-expose-headers",
                    HeaderValue::from_static("WWW-Authenticate"),
                );
            }
            return response;
        }
    };
    // the exact delivery command retains the existing owner access boundary
    if admin_route {
        let Some(admin) = state.admin.as_ref() else {
            return wallet_reply(StatusCode::NOT_FOUND, Some("api_not_found"), origin_header);
        };
        // check owner identity before parsing the operator input
        if !admin.authorize_ticket_email(auth, &user).await {
            return wallet_reply(StatusCode::FORBIDDEN, Some("forbidden"), origin_header);
        }
    }
    let body = match collect_body(incoming, request_codec::MAX_WIRE_BYTES).await {
        Ok(body) => body,
        Err(status) => {
            return wallet_reply(status, Some("invalid_ticket_wallet_command"), origin_header);
        }
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return wallet_reply(
            StatusCode::BAD_REQUEST,
            Some("invalid_ticket_wallet_command"),
            origin_header,
        );
    };
    // owner-only reconciliation changes custody state but never sends on request
    if admin_route {
        let Some(runtime) = state.ticket_email.as_ref() else {
            return wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_email_unavailable"),
                origin_header,
            );
        };
        return match runtime.resolve_unknown(user.subject(), value).await {
            Ok(true) => wallet_reply(StatusCode::NO_CONTENT, None, origin_header),
            Ok(false) => wallet_reply(
                StatusCode::CONFLICT,
                Some("ticket_email_attempt_changed"),
                origin_header,
            ),
            Err(status) => wallet_reply(
                status,
                Some("ticket_email_resolution_failed"),
                origin_header,
            ),
        };
    }
    // reopening and development mailbox erasure require fresh verified ownership
    if matches!(
        request.uri().path(),
        ticket_email::ENABLE_PATH | ticket_email::DEV_ERASE_PATH
    ) {
        let erasing = request.uri().path() == ticket_email::DEV_ERASE_PATH;
        let Some(runtime) = state
            .ticket_email
            .as_ref()
            .filter(|runtime| !erasing || runtime.development_worker())
        else {
            return wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_email_unavailable"),
                origin_header,
            );
        };
        // no user supplied mailbox or identity is accepted
        if !value.as_object().is_some_and(serde_json::Map::is_empty) {
            return wallet_reply(
                StatusCode::BAD_REQUEST,
                Some(if erasing {
                    "invalid_ticket_email_erase"
                } else {
                    "invalid_ticket_email_enable"
                }),
                origin_header,
            );
        }
        // use only the mailbox erasure capability on the development route
        let result = if erasing {
            runtime.erase_development_verified(auth, &user).await
        } else {
            runtime.enable_verified(auth, &user).await
        };
        return match result {
            Ok(true) => wallet_reply(StatusCode::NO_CONTENT, None, origin_header),
            Ok(false) => wallet_reply(
                StatusCode::FORBIDDEN,
                Some("verified_email_required"),
                origin_header,
            ),
            Err(()) => wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_email_unavailable"),
                origin_header,
            ),
        };
    }
    match accounts.mutate_ticket_wallet(&user, &value).await {
        Ok(()) => wallet_reply(StatusCode::NO_CONTENT, None, origin_header),
        Err(error) => wallet_reply(
            StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Some(error.code()),
            origin_header,
        ),
    }
}

/// serialize a private command result without a writable api response surface
fn wallet_reply(status: StatusCode, error: Option<&'static str>, origin: Option<&str>) -> Reply {
    let mut response = ticket_email::reply(status);
    // no response body is emitted for an accepted command
    if let Some(error) = error {
        let body = serde_json::to_vec(&serde_json::json!({"body":{"error":error}}))
            .expect("error serialization");
        *response.body_mut() = buffered_body(Bytes::from(body));
        response
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/json"));
    }
    // never reflect an origin unless the caller already validated it
    if let Some(origin) = origin.and_then(|value| HeaderValue::from_str(value).ok()) {
        response
            .headers_mut()
            .insert("access-control-allow-origin", origin);
        response
            .headers_mut()
            .insert("vary", HeaderValue::from_static("Origin"));
    }
    response
}

/// Bind the existing ingress to a validated Hyper request head and a real socket peer.
async fn dispatch(
    request: &Request<()>,
    incoming: Incoming,
    peer: SocketAddr,
    tls: bool,
    state: &Arc<State>,
) -> Result<Option<Reply>, InvalidOutput> {
    let target = request
        .uri()
        .path_and_query()
        .map_or("", |path| path.as_str());
    // do not interpret proxy-form or authority-form requests as app paths
    if request.uri().scheme().is_some()
        || request.uri().authority().is_some()
        || !target.starts_with('/')
    {
        return Ok(Some(refusal(
            StatusCode::BAD_REQUEST,
            !incoming.is_end_stream(),
        )));
    }
    let header = |name| header_text(request.headers(), name);
    let authority = header("host");
    let parsed_authority =
        authority.and_then(|value| value.parse::<hyper::http::uri::Authority>().ok());
    let transport = deployment_profile::transport(state.deployed, peer, tls, request.headers());
    let secure = transport.effective_protocol() == "https";
    // expose only a loopback-host development custody probe without opening public ingress
    if target == "/__ticket-email-custody" {
        let local = state.development_host
            && peer.ip().is_loopback()
            && parsed_authority
                .as_ref()
                .is_some_and(|value| value.host() == "127.0.0.1")
            && !request.headers().contains_key("forwarded")
            && !request.headers().contains_key("x-forwarded-for");
        // forwarded public traffic cannot obtain native custody evidence
        if !local || request.method() != Method::GET {
            return Ok(Some(refusal(StatusCode::NOT_FOUND, true)));
        }
        let ready = state
            .ticket_email
            .as_ref()
            .is_some_and(|runtime| runtime.custody_ready());
        let mut response = refusal(
            if ready {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            true,
        );
        *response.body_mut() = buffered_body(Bytes::from_static(if ready {
            b"ready"
        } else {
            b"not ready"
        }));
        response
            .headers_mut()
            .insert("cache-control", HeaderValue::from_static("no-store"));
        return Ok(Some(response));
    }
    let head = IngressRequest {
        production: state.production_http,
        transport,
        method: request.method().as_str(),
        target,
        authority,
        hostname: parsed_authority.as_ref().map(|value| value.host()),
    };
    let now = Instant::now();
    let mut output = Output::default();
    let context = HttpIngressResponseContext {
        accept: header("accept"),
        freshness: Freshness {
            if_none_match: header("if-none-match"),
            cache_control: header("cache-control"),
            if_modified_since_ms: utc_header(header("if-modified-since")),
        },
    };
    let raw_query = request.uri().query();
    let selected = execute_http_ingress_root(
        head,
        context,
        &state.security,
        &state.readiness,
        now,
        &mut output,
    )
    .map_err(|_| InvalidOutput)?;
    // select private mail ingress before the ordinary body collector
    if matches!(target, ticket_email::PATH | ticket_email::ERASE_PATH)
        && !matches!(
            selected,
            HttpIngressRootOutcome::Written | HttpIngressRootOutcome::ProbeAwait(_)
        )
    {
        let expected_host = if state.development_host {
            CAMERA_DEVELOPMENT_HOST
        } else {
            deployment_profile::BASE_AUTHORITY
        };
        // secure transport and the fixed host must agree before reading input
        if !secure || authority != Some(expected_host) || request.method() != Method::POST {
            return Ok(Some(ticket_email::reply(StatusCode::NOT_FOUND)));
        }
        let Some(runtime) = state
            .ticket_email
            .as_ref()
            .filter(|_| state.accepting_effects.load(Ordering::Acquire))
        else {
            return Ok(Some(ticket_email::reply(StatusCode::SERVICE_UNAVAILABLE)));
        };
        let mut result = if target == ticket_email::PATH {
            runtime.receive(request, incoming).await
        } else {
            let origin = if state.development_host {
                CAMERA_DEVELOPMENT_ORIGIN
            } else {
                deployment_profile::BASE_ORIGIN
            };
            // only a same-origin browser can submit an erase capability
            if header("origin").is_some_and(|supplied| supplied != origin) {
                return Ok(Some(ticket_email::reply(StatusCode::FORBIDDEN)));
            }
            runtime.erase(request, incoming).await
        };
        result.headers_mut().extend(output.headers);
        return Ok(Some(result));
    }
    // permanently deny cached extraction clients before collecting their bodies
    if request
        .uri()
        .path()
        .eq_ignore_ascii_case(ticket_pdf::LEGACY_PATH)
    {
        return Ok(Some(wallet_reply(
            StatusCode::GONE,
            Some("ticket_pdf_endpoint_retired"),
            None,
        )));
    }
    // admit authenticated pdf imports separately from account mutations and raw mail
    if target == ticket_pdf::UPLOAD_PATH
        && !matches!(
            selected,
            HttpIngressRootOutcome::Written | HttpIngressRootOutcome::ProbeAwait(_)
        )
    {
        let (expected_host, origin) = if state.development_host {
            (CAMERA_DEVELOPMENT_HOST, CAMERA_DEVELOPMENT_ORIGIN)
        } else {
            (
                deployment_profile::BASE_AUTHORITY,
                deployment_profile::BASE_ORIGIN,
            )
        };
        // reject cross-origin browser submissions without consuming a parser slot
        let mut result = if !secure
            || authority != Some(expected_host)
            || request
                .headers()
                .get_all("origin")
                .iter()
                .any(|value| value != origin)
            || request
                .headers()
                .get_all("sec-fetch-site")
                .iter()
                .any(|value| value != "same-origin" && value != "none")
        {
            wallet_reply(StatusCode::FORBIDDEN, Some("untrusted_origin"), None)
        } else if request.method() != Method::POST {
            wallet_reply(
                StatusCode::METHOD_NOT_ALLOWED,
                Some("method_not_allowed"),
                None,
            )
        } else if let Some(upload) = state
            .ticket_pdf_upload
            .as_ref()
            .filter(|_| state.accepting_effects.load(Ordering::Acquire))
        {
            // imports require the same configured signed-account authority as wallet commands
            if let (Some(auth), Some(database)) = (&state.feature_auth, &state.database) {
                upload
                    .parse(
                        request,
                        incoming,
                        auth,
                        database,
                        origin,
                        &state.accepting_effects,
                    )
                    .await
            } else {
                wallet_reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    Some("ticket_pdf_unavailable"),
                    None,
                )
            }
        } else {
            wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("ticket_pdf_unavailable"),
                None,
            )
        };
        result.headers_mut().extend(output.headers);
        return Ok(Some(result));
    }
    // authenticate account verification before collecting its small command body
    if request.uri().path() == account_email_verification::PATH
        && let HttpIngressRootOutcome::Selected(ref selected) = selected
        && selected.owner() == HttpIngressHandoffOwner::Ordinary
    {
        let mut result = account_email_verification::dispatch(
            request,
            incoming,
            secure,
            peer,
            selected.ingress(),
            state,
        )
        .await;
        result.headers_mut().extend(output.headers);
        return Ok(Some(result));
    }
    // route the exact authenticated wallet command without our mail limits
    if matches!(
        target,
        "/api/user/tickets"
            | ticket_email::ENABLE_PATH
            | ticket_email::DEV_ERASE_PATH
            | ticket_email::RECONCILE_PATH
    ) && !matches!(
        selected,
        HttpIngressRootOutcome::Written | HttpIngressRootOutcome::ProbeAwait(_)
    ) {
        let mut result = dispatch_ticket_wallet(request, incoming, secure, state).await;
        result.headers_mut().extend(output.headers);
        return Ok(Some(result));
    }
    // settle health, readiness and complete head-only owners before reading a request body
    let body = if matches!(
        selected,
        HttpIngressRootOutcome::Written | HttpIngressRootOutcome::ProbeAwait(_)
    ) {
        // an early response with unread bytes must not return the socket to the parser
        if !incoming.is_end_stream() {
            output
                .headers
                .insert("connection", HeaderValue::from_static("close"));
        }
        Bytes::new()
    } else {
        let path = target.split('?').next().unwrap_or_default();
        let normalized = path.to_ascii_lowercase();
        let limit = if normalized == "/api/notifications"
            || normalized.starts_with("/api/notifications/")
        {
            ferry_application::http::body_policy::BodyProfile::NotificationsJson.limit()
        } else {
            request_codec::MAX_WIRE_BYTES
        };
        match collect_body(incoming, limit).await {
            Ok(body) => body,
            Err(status) => return Ok(Some(refusal(status, true))),
        }
    };
    let source = deployment_profile::client_ip(state.deployed, peer, request.headers());
    let partition =
        IpPartition::from_trusted_text(&source.to_string()).expect("valid socket address");
    let digest = Sha256::digest(partition.to_string().as_bytes());
    let rate = static_delivery::RequestRate {
        partition,
        digest: digest[..6].try_into().expect("sha256 width"),
        now_ms: now
            .duration_since(state.started)
            .as_millis()
            .min(u64::MAX as u128) as u64,
    };
    let drained = BodyOutputReadiness::Drained;
    let wsf_status = || state.wsf_status();
    // keep each route behind the selected ingress owner
    match selected {
        HttpIngressRootOutcome::Written => {}
        HttpIngressRootOutcome::ProbeAwait(probe) => {
            let IngressProbeHandoff::Await { initiate, pending } = probe.into_handoff() else {
                return Err(InvalidOutput);
            };
            // only the request that owns the shared ticket can open database work
            if let Some(effect) = initiate {
                state.start_probe(effect);
            }
            pending
                .response()
                .await
                .write(&mut output)
                .map_err(|_| InvalidOutput)?;
        }
        HttpIngressRootOutcome::RevenueCatAutomaticOptions { options, .. } => {
            options
                .settle(drained, &mut output)
                .map_err(|_| InvalidOutput)?;
        }
        HttpIngressRootOutcome::AdReportAutomaticOptions { options, .. } => {
            options
                .settle(drained, &mut output)
                .map_err(|_| InvalidOutput)?;
        }
        HttpIngressRootOutcome::AdReportPost { route, .. } => {
            let Some(reports) = &state.ad_reports else {
                return Ok(None);
            };
            if !state.accepting_effects.load(Ordering::Acquire) {
                return Ok(None);
            }
            let meta = common_body_meta(request.headers());
            if !reports.write(route, meta, &body, rate, &mut output).await? {
                return Ok(None);
            }
        }
        HttpIngressRootOutcome::Web(route) => {
            let meta = common_body_meta(request.headers());
            if !write_web(route, meta, &body, request, state, rate, &mut output).await? {
                return Ok(None);
            }
        }
        HttpIngressRootOutcome::Selected(selected)
            if selected.owner() == HttpIngressHandoffOwner::Native =>
        {
            let Some(native) = &state.native else {
                return Ok(None);
            };
            // the exact native boundary retains independent origin, body, and token policy
            if !state.accepting_effects.load(Ordering::Acquire) {
                return Ok(None);
            }
            let meta = common_body_meta(request.headers());
            if !native
                .write(
                    selected,
                    meta,
                    request.headers(),
                    &body,
                    rate.partition,
                    &mut output,
                )
                .await
                .map_err(|_| InvalidOutput)?
            {
                return Ok(None);
            }
        }
        HttpIngressRootOutcome::Selected(selected)
            if selected.owner() == HttpIngressHandoffOwner::Paid =>
        {
            let Some(paid_places) = &state.paid_places else {
                return Ok(None);
            };
            // shutdown prevents a new counted provider attempt from starting
            if !state.accepting_effects.load(Ordering::Acquire) {
                return Ok(None);
            }
            let meta = common_body_meta(request.headers());
            let origin = RequestOrigin {
                origin_header: header("origin"),
                trusted_protocol: transport.effective_protocol(),
                host_header: authority,
                trusted_origins: &[],
            };
            if !paid_places
                .write(
                    selected,
                    meta,
                    &body,
                    origin,
                    header("access-control-request-method"),
                    header("access-control-request-headers"),
                    rate.partition,
                    rate.digest,
                    state.wsf_status(),
                    &mut output,
                )
                .await
                .map_err(|_| InvalidOutput)?
            {
                return Ok(None);
            }
        }
        HttpIngressRootOutcome::Selected(selected)
            if selected.owner() == HttpIngressHandoffOwner::RevenueCatWebhook =>
        {
            let Some(revenuecat) = &state.revenuecat else {
                return Ok(None);
            };
            // shutdown closes new effect admission before any inbox transaction can start
            if !state.accepting_effects.load(Ordering::Acquire) {
                return Ok(None);
            }
            let meta = common_body_meta(request.headers());
            let Ok((ingress, _)) =
                selected.into_selected(HttpIngressHandoffOwner::RevenueCatWebhook)
            else {
                return Ok(None);
            };
            if !revenuecat
                .write(
                    ingress,
                    meta,
                    &body,
                    header("authorization"),
                    header("x-revenuecat-webhook-signature"),
                    rate.partition,
                    rate.digest,
                    rate.now_ms,
                    wsf_status,
                    &mut output,
                )
                .await?
            {
                return Ok(None);
            }
            // retain only the canonical operation id, never the provider event
            let operation = match webhook_environment(request.method().as_str(), target) {
                Some(WebhookEnvironment::Production) => {
                    Some("http.revenuecat-webhook.post.api-supporter-revenuecat-webhook-production")
                }
                Some(WebhookEnvironment::Sandbox) => {
                    Some("http.revenuecat-webhook.post.api-supporter-revenuecat-webhook-sandbox")
                }
                None => None,
            };
            return state.finish_operation(output, operation);
        }
        HttpIngressRootOutcome::Selected(selected)
            if selected.owner() == HttpIngressHandoffOwner::Ordinary =>
        {
            let meta = common_body_meta(request.headers());
            let trusted = if target
                .split('?')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .starts_with("/api/notifications/")
            {
                env::var("TRUSTED_API_ORIGINS").unwrap_or_default()
            } else {
                String::new()
            };
            let trusted_origins: Vec<_> = trusted
                .split(',')
                .take(64)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .collect();
            let preparation = prepare_bound_http_ordinary(
                selected,
                |_| OrdinaryHttpRequestMetadata {
                    body: meta,
                    policy: OrdinaryCompletionPolicy {
                        origin: OrdinaryApiOriginInput {
                            origin_header: header("origin"),
                            requested_method: header("access-control-request-method"),
                            requested_headers: header("access-control-request-headers"),
                            trusted_origins: &trusted_origins,
                        },
                        rate: OrdinaryApiRateInput {
                            partition: rate.partition,
                            now_ms: rate.now_ms,
                            partition_digest: rate.digest,
                        },
                        limits: &state.limits,
                        environment: if state.production_http {
                            OrdinaryRuntimeEnvironment::Production
                        } else {
                            OrdinaryRuntimeEnvironment::Development
                        },
                    },
                },
                request_codec::RequestCodec::new,
            );
            let HttpIngressPreparation::Selected(HttpIngressPrepared { preparation, .. }) =
                preparation
            else {
                return Ok(None);
            };
            // Hyper validated complete framing before this adapter claims writable drain
            let representation = match preparation {
                OrdinaryHttpBodyPreparation::Complete(representation) => representation,
                OrdinaryHttpBodyPreparation::Held(held) => {
                    let settled = held
                        .settle(drained, wsf_status, &mut output)
                        .map_err(|_| InvalidOutput)?;
                    return match settled {
                        OrdinaryHttpBodyOutput::Written => output.finish().map(Some),
                        _ => Ok(None),
                    };
                }
                OrdinaryHttpBodyPreparation::Read(reader) => {
                    // keep the admitted framing error on the same terminal path
                    let framed = match reader.frame(RequestBodyFrame::Data(&body)) {
                        Ok(reader) => reader.end(),
                        Err(failure) => Err(failure),
                    };
                    match framed {
                        Ok(representation) => representation,
                        Err(failure) => {
                            let settled = failure
                                .settle(drained, wsf_status, &mut output)
                                .map_err(|_| InvalidOutput)?;
                            return match settled {
                                OrdinaryHttpBodyOutput::Written => output.finish().map(Some),
                                _ => Ok(None),
                            };
                        }
                    }
                }
            };
            let result = complete_bound_http_ordinary(
                representation,
                drained.drained().expect("drained"),
                &mut Json(meta.charset),
                wsf_status,
                &mut output,
            )
            .map_err(|_| InvalidOutput)?;
            let private_context = PrivateRouteContext {
                headers: request.headers(),
                secure,
                state,
                source,
                freshness: context.freshness,
            };
            match result {
                NonAdminOrdinaryIntake::Written => {}
                NonAdminOrdinaryIntake::Admin(admin) => {
                    // no other owner-admin route can start identity lookup or sql here
                    if !state.accepting_effects.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let (dispatch, environment) = admin.into_parts();
                    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
                        return Ok(None);
                    };
                    let selected = request.resolution(environment).kind();
                    // local camera owner admission never reaches a production admin effect
                    if !state.deployed
                        && matches!(selected, OrdinaryApiResolutionKind::Endpoint(endpoint)
                            if state.camera_crop.as_ref().is_some_and(|owner| owner.accepts(endpoint.id())))
                    {
                        return PrivateRoute::CameraCrop
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // classify the sealed operation without opening the Auth0 owner
                    if state.admin.is_none()
                        || !matches!(selected, OrdinaryApiResolutionKind::Endpoint(endpoint)
                        if admin_http::AdminHttp::accepts(endpoint.id()))
                    {
                        return Ok(None);
                    }
                    return PrivateRoute::Admin
                        .write(request, environment, private_context, output)
                        .await;
                }
                NonAdminOrdinaryIntake::Selected(selected) => {
                    if !state.accepting_effects.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let environment = selected.environment();
                    let owner = selected.owner();
                    // keep the two admitted groups separate from every unfinished endpoint owner
                    if !matches!(
                        owner,
                        NonAdminOrdinaryOwner::PublicRead
                            | NonAdminOrdinaryOwner::AuthenticatedRead
                            | NonAdminOrdinaryOwner::TicketRead
                            | NonAdminOrdinaryOwner::DevelopmentCamera
                            | NonAdminOrdinaryOwner::DevelopmentAlert
                            | NonAdminOrdinaryOwner::WsfCamera
                            | NonAdminOrdinaryOwner::WsfRefresh
                            | NonAdminOrdinaryOwner::OtaSchedule
                            | NonAdminOrdinaryOwner::AccountMutation
                            | NonAdminOrdinaryOwner::LeaderboardMutation
                            | NonAdminOrdinaryOwner::EnrollmentList
                            | NonAdminOrdinaryOwner::PublicAds
                            | NonAdminOrdinaryOwner::Notifications
                    ) {
                        return Ok(None);
                    }
                    let Ok(OrdinaryParsedDispatch::Admitted(request)) =
                        selected.into_selected(owner)
                    else {
                        return Ok(None);
                    };
                    let operation_id = match request.resolution(environment).kind() {
                        OrdinaryApiResolutionKind::Endpoint(endpoint) => Some(endpoint.id()),
                        _ => None,
                    };
                    let operation = state.telemetry.as_ref().and(operation_id);
                    // run weather only through its admitted public route
                    if operation_id == Some("getRouteWeatherAdvisories") {
                        return if state
                            .weather
                            .write(&request, environment, wsf_status, &mut output)
                            .await?
                        {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // refresh POSTs never borrow custody from another schedule or provider lane
                    if owner == NonAdminOrdinaryOwner::WsfRefresh {
                        let written = state
                            .wsf_request_refresh
                            .write(request, environment, state, context.freshness, &mut output)
                            .await?;
                        return if written {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // synthetic debug bulletins never lend their cache or effects to deployment
                    if owner == NonAdminOrdinaryOwner::DevelopmentAlert {
                        let Some(alert) =
                            state.development_alert.as_ref().filter(|_| !state.deployed)
                        else {
                            return Ok(None);
                        };
                        let written = alert
                            .write(
                                request,
                                environment,
                                context.freshness,
                                wsf_status,
                                &mut output,
                            )
                            .await
                            .map_err(|_| InvalidOutput)?;
                        return if written {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // anonymous debugger reads exist only in the installed local development owner
                    if owner == NonAdminOrdinaryOwner::DevelopmentCamera {
                        let Some(camera) = state.camera_crop.as_ref().filter(|camera| {
                            !state.deployed
                                && operation_id.is_some_and(|id| camera.accepts_public(id))
                        }) else {
                            return Ok(None);
                        };
                        let handled = camera
                            .write_public(request, source, context.freshness, &mut output)
                            .await?;
                        return if handled {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // only the installed account-level enrollment methods get their own signed owner
                    if let Some(route) = operation_id.and_then(AutomaticRoute::selected)
                        && state.native.is_some()
                    {
                        return PrivateRoute::Automatic(route)
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // select authenticated leaderboard effects without admitting credential lifecycle routes
                    if let Some(route) = operation_id.and_then(ForegroundRoute::selected) {
                        return PrivateRoute::Foreground(route)
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // installation effects use only their admitted mixed-auth owner
                    if owner == NonAdminOrdinaryOwner::Notifications {
                        let written = notification_http::write(
                            request,
                            environment,
                            private_context,
                            &mut output,
                        )
                        .await?;
                        return if written {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // the optional-auth ads owner alone can issue or claim measurement receipts
                    if owner == NonAdminOrdinaryOwner::PublicAds {
                        let written = public_ads_http::write_selected(
                            request,
                            environment,
                            private_context,
                            &mut output,
                        )
                        .await?;
                        return if written {
                            state.finish_operation(output, operation)
                        } else {
                            Ok(None)
                        };
                    }
                    // only the two canonical fare endpoints may start WSF fare effects
                    if matches!(operation_id, Some("getFareCatalog" | "quoteFare")) {
                        let Some(fares) = &state.fares else {
                            return Ok(None);
                        };
                        return write_fares(
                            fares,
                            request,
                            environment,
                            operation,
                            raw_query,
                            rate,
                            context.freshness,
                            state,
                            output,
                        )
                        .await;
                    }
                    // a selected optional-auth ticket route must not open another account owner
                    if owner == NonAdminOrdinaryOwner::TicketRead && state.ticket.is_some() {
                        return PrivateRoute::TicketRead
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // use the canonical admitted operation before opening the signed token authority
                    if owner == NonAdminOrdinaryOwner::AuthenticatedRead {
                        let private = match operation_id {
                            Some("http.api-features.get.api-features-me")
                                if state.features.is_some() =>
                            {
                                PrivateRoute::FeatureMe
                            }
                            Some("getCurrentUser") if state.accounts.is_some() => {
                                PrivateRoute::User
                            }
                            Some("http.api-ios-migration.get.api-ios-migration-status")
                                if state.accounts.is_some() =>
                            {
                                PrivateRoute::IosMigrationStatus
                            }
                            Some("http.api-supporter.get.api-supporter")
                                if state.accounts.is_some() =>
                            {
                                PrivateRoute::Supporter
                            }
                            _ => return Ok(None),
                        };
                        return private
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // only the exact current-user settings update can reach these write ports
                    if owner == NonAdminOrdinaryOwner::AccountMutation {
                        if state.accounts.is_none() {
                            return Ok(None);
                        }
                        let private = match operation_id {
                            Some("updateCurrentUser") => PrivateRoute::UpdateUser,
                            Some("deleteCurrentUser") => PrivateRoute::DeleteUser,
                            Some("http.api-tickets.delete.api-tickets-ticketid") => {
                                PrivateRoute::TicketDelete
                            }
                            Some(
                                "http.api-ios-migration.post.api-ios-migration-verification-email",
                            ) => PrivateRoute::IosMigrationVerification,
                            Some("http.api-ios-migration.post.api-ios-migration-link") => {
                                PrivateRoute::IosMigrationLink
                            }
                            Some("http.api-supporter.put.api-supporter-preferences") => {
                                PrivateRoute::SupporterPreferences
                            }
                            Some("http.api-supporter.post.api-supporter-reconcile") => {
                                PrivateRoute::SupporterReconcile
                            }
                            Some("http.api-supporter.post.api-supporter-management") => {
                                PrivateRoute::SupporterManagement
                            }
                            _ => return Ok(None),
                        };
                        return private
                            .write(request, environment, private_context, output)
                            .await;
                    }
                    // keep the OTA source separate from cache-only schedule reads
                    if owner == NonAdminOrdinaryOwner::OtaSchedule {
                        // only the exact manifest endpoint may consume the projected OTA body
                        if operation_id == Some("http.api-ota.post.api-ota-manifest") {
                            let effects =
                                ota_release_index::ManifestIndex(state.ota_release_index.as_ref());
                            let request =
                                request.map_body(ota_release_index::project_manifest_json);
                            let manifest =
                                execute_ordinary_ota_manifest(request, environment, &effects)
                                    .await
                                    .map_err(|_| InvalidOutput)?;
                            let OrdinaryOtaManifest::Response(response) = manifest else {
                                return Ok(None);
                            };
                            response.write(context.freshness, &mut output)?;
                            return state.finish_operation(output, operation);
                        }
                        let Some(terminals) = &state.terminals else {
                            return Ok(None);
                        };
                        let Ok((command, pending)) =
                            start_cached_schedule_post(request, environment)
                        else {
                            return Ok(None);
                        };
                        let Some(response) = terminals.cached_schedule(command).await else {
                            return Ok(None);
                        };
                        pending
                            .finish(response)
                            .write(context.freshness, &mut output)?;
                        return state.finish_operation(output, operation);
                    }
                    // the camera owner exposes its configured cache and verified frame transport
                    if owner == NonAdminOrdinaryOwner::WsfCamera {
                        let Some(camera_line) = &state.camera_line else {
                            return Ok(None);
                        };
                        return match camera_line
                            .write(
                                request,
                                environment,
                                &camera_line_read::requested_camera_ids(raw_query),
                                &mut CurrentWsfStatus(state),
                                context.freshness,
                                &mut output,
                            )
                            .await?
                        {
                            camera_line_read::CameraLineOutput::Completed => {
                                state.finish_operation(output, operation)
                            }
                            camera_line_read::CameraLineOutput::Other
                            | camera_line_read::CameraLineOutput::Unavailable => Ok(None),
                        };
                    }
                    let request = match execute_bulletin_freshness_read(
                        request,
                        environment,
                        state.bulletin_publication.as_ref(),
                        &mut CurrentWsfStatus(state),
                    ) {
                        OrdinaryWsfRead::Response(response) => {
                            response.write(context.freshness, &mut output)?;
                            return state.finish_operation(output, operation);
                        }
                        OrdinaryWsfRead::Other(request) => request,
                    };
                    let request = if let Some(terminals) = &state.terminals {
                        match start_terminal_wsf_read(request, environment) {
                            Ok((command, pending)) => {
                                let Some(response) = terminals.read(command).await else {
                                    return Ok(None);
                                };
                                pending
                                    .finish(response)
                                    .write(context.freshness, &mut output)?;
                                return state.finish_operation(output, operation);
                            }
                            Err(other) => other,
                        }
                    } else {
                        request
                    };
                    let request = if let Some(terminals) = &state.terminals {
                        match start_vessel_wsf_read(request, environment) {
                            Ok((command, pending)) => {
                                let Some(response) = terminals.read_vessel(command).await else {
                                    return Ok(None);
                                };
                                pending
                                    .finish(response)
                                    .write(context.freshness, &mut output)?;
                                return state.finish_operation(output, operation);
                            }
                            Err(other) => other,
                        }
                    } else {
                        request
                    };
                    // the current route reads the actor's exact service-date cache
                    let request = if let Some(terminals) = &state.terminals {
                        match start_current_schedule_read(request, environment) {
                            Ok((command, pending)) => {
                                let Some(response) = terminals.current(command).await else {
                                    return Ok(None);
                                };
                                pending
                                    .finish(response)
                                    .write(context.freshness, &mut output)?;
                                return state.finish_operation(output, operation);
                            }
                            Err(other) => other,
                        }
                    } else {
                        request
                    };
                    // the dated route selects live cache, future refresh, or completed history
                    let request = if let Some(terminals) = &state.terminals
                        && terminals.history_enabled()
                    {
                        match start_dated_schedule_read(request, environment) {
                            Ok((command, pending)) => {
                                let Some(response) = terminals.history(command).await else {
                                    return Ok(None);
                                };
                                pending
                                    .finish(response)
                                    .write(context.freshness, &mut output)?;
                                return state.finish_operation(output, operation);
                            }
                            Err(other) => other,
                        }
                    } else {
                        request
                    };
                    // database-backed flag reads remain opt-in
                    let Some(database) = &state.features else {
                        return Ok(None);
                    };
                    // evaluate the same subject-free feature flag before reading any ranking
                    let request = if let Some(leaderboards) = &state.leaderboards {
                        use request_query::Parameter;

                        let period = request_query::parameter(raw_query, "period");
                        let input = PublicNonWsfDispatchInput {
                            leaderboard_period_query: match &period {
                                Parameter::Missing => PublicLeaderboardPeriodQuery::Missing,
                                Parameter::Multiple => PublicLeaderboardPeriodQuery::NonScalar,
                                Parameter::Scalar(value) => {
                                    PublicLeaderboardPeriodQuery::Scalar(value)
                                }
                            },
                            ..PublicNonWsfDispatchInput::without_query()
                        };
                        match execute_ordinary_public_leaderboard_read(
                            request,
                            environment,
                            input,
                            &mut leaderboards.effects(database),
                            wsf_status,
                        )
                        .await
                        .map_err(|_| InvalidOutput)?
                        {
                            OrdinaryPublicLeaderboardRead::Response(response) => {
                                response.write(context.freshness, &mut output)?;
                                return state.finish_operation(output, operation);
                            }
                            OrdinaryPublicLeaderboardRead::Other(request) => request,
                        }
                    } else {
                        request
                    };
                    let result = execute_ordinary_public_feature_read(
                        request,
                        environment,
                        PublicNonWsfDispatchInput::without_query(),
                        &mut database.effects(),
                        wsf_status,
                    )
                    .await;
                    let OrdinaryPublicNonWsfRead::Response(response) = result else {
                        return Ok(None);
                    };
                    response.write(context.freshness, &mut output)?;
                    return state.finish_operation(output, operation);
                }
                // do not bypass auth, owner, or other unfinished middleware
                _ => return Ok(None),
            }
        }
        _ => return Ok(None),
    }
    output.finish().map(Some)
}

/// terminate both fare operations through the installed response writers
#[expect(
    clippy::too_many_arguments,
    reason = "the existing intake keeps quota, freshness, and output separate"
)]
async fn write_fares(
    fares: &fare_http::Fares,
    request: BoundOrdinaryApplicationRequest<'_, serde_json::Value>,
    environment: OrdinaryRuntimeEnvironment,
    operation: Option<&'static str>,
    query: Option<&str>,
    rate: static_delivery::RequestRate,
    freshness: Freshness<'_>,
    state: &State,
    mut output: Output,
) -> Result<Option<Reply>, InvalidOutput> {
    fares.rotate(rate.now_ms);
    let mut status = CurrentWsfStatus(state);
    let written = if request.ingress().request().method == "POST" {
        let value = request.body().cloned();
        let request = request.map_body(|_| value.as_ref().expect("admitted fare JSON"));
        execute_ordinary_fare_quote_terminal(
            OrdinaryParsedDispatch::Admitted(request),
            environment,
            PublicNonWsfDispatchInput::without_query(),
            &fare_http::QuoteJson(value.as_ref()),
            OrdinaryFareQuotePorts {
                owner: &fares.owner,
                effects: Arc::clone(&fares.effects),
                trusted_partition: rate.partition,
                partition_digest: rate.digest,
                now_ms: rate.now_ms,
                status: &mut status,
            },
            freshness,
            &mut output,
        )
        .await
        .map_err(|_| InvalidOutput)?
        .is_none()
    } else {
        // reject repeated keys at the same scalar query boundary as Express
        let scalar = |name| match request_query::parameter(query, name) {
            request_query::Parameter::Scalar(value) => Some(value),
            _ => None,
        };
        let arriving = scalar("arrivingTerminalId");
        let departing = scalar("departingTerminalId");
        let date = scalar("tripDate");
        let input = PublicNonWsfDispatchInput {
            fare_catalog_query: PublicFareCatalogQuery {
                arriving_terminal_id: arriving.as_deref(),
                departing_terminal_id: departing.as_deref(),
                trip_date: date.as_deref(),
            },
            ..PublicNonWsfDispatchInput::without_query()
        };
        let result = execute_ordinary_public_fare_catalog_read(
            request,
            environment,
            input,
            OrdinaryPublicFareCatalogPorts {
                owner: &fares.owner,
                effects: Arc::clone(&fares.effects),
                trusted_partition: rate.partition,
                partition_digest: rate.digest,
                now_ms: rate.now_ms,
                status: &mut status,
            },
        )
        .await
        .map_err(|_| InvalidOutput)?;
        // retain the route-owned status, headers, and implicit HEAD behavior
        if let OrdinaryPublicNonWsfRead::Response(response) = result {
            response.write(freshness, &mut output)?;
            true
        } else {
            false
        }
    };
    if written {
        state.finish_operation(output, operation)
    } else {
        Ok(None)
    }
}

/// Closed set of private routes with physical application owners.
enum PrivateRoute {
    FeatureMe,
    User,
    UpdateUser,
    DeleteUser,
    TicketDelete,
    TicketRead,
    IosMigrationStatus,
    IosMigrationVerification,
    IosMigrationLink,
    Supporter,
    SupporterPreferences,
    SupporterReconcile,
    SupporterManagement,
    Foreground(ForegroundRoute),
    Automatic(AutomaticRoute),
    CameraCrop,
    Admin,
}

#[cfg(test)]
#[test]
/// Development mail account lookup cannot enable shared tenant mutation routes.
fn development_mail_keeps_identity_writes_disabled() {
    assert!(PrivateRoute::DeleteUser.blocked_development_mail_effect(true));
    assert!(PrivateRoute::IosMigrationLink.blocked_development_mail_effect(true));
    assert!(PrivateRoute::IosMigrationVerification.blocked_development_mail_effect(true));
    assert!(!PrivateRoute::User.blocked_development_mail_effect(true));
    assert!(!PrivateRoute::UpdateUser.blocked_development_mail_effect(true));
    assert!(!PrivateRoute::DeleteUser.blocked_development_mail_effect(false));
    assert!(!PrivateRoute::IosMigrationLink.blocked_development_mail_effect(false));
}

/// Keep signed enrollment ledger operations separate from native bearer candidate routes.
enum AutomaticRoute {
    List,
    Disable,
    Revoke,
    Create,
    Health,
    Rotate,
    Acknowledge,
}

impl AutomaticRoute {
    /// Accept only operations backed by the installed owner-specific effects.
    fn selected(id: &str) -> Option<Self> {
        match id {
            "http.api-leaderboards.get.api-leaderboards-automatic-enrollments" => Some(Self::List),
            "http.api-leaderboards.post.api-leaderboards-automatic-disable" => Some(Self::Disable),
            "http.api-leaderboards.delete.api-leaderboards-automatic-enrollments-enrollmentid" => {
                Some(Self::Revoke)
            }
            "http.api-leaderboards.post.api-leaderboards-automatic-enrollments" => {
                Some(Self::Create)
            }
            "http.api-leaderboards.put.api-leaderboards-automatic-enrollments-enrollmentid-health" => {
                Some(Self::Health)
            }
            "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotate" => {
                Some(Self::Rotate)
            }
            "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotation-acknowledge" => {
                Some(Self::Acknowledge)
            }
            _ => None,
        }
    }

    /// Run each gated account route with an independently scoped database port.
    async fn write(
        self,
        request: BoundOrdinaryApplicationRequest<'_, serde_json::Value>,
        environment: OrdinaryRuntimeEnvironment,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        state: &State,
        freshness: Freshness<'_>,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let owner = state.native.as_ref().ok_or(InvalidOutput)?;
        let now = native_http::automatic_enrollment_now().ok_or(InvalidOutput)?;
        let status = &mut CurrentWsfStatus(state);
        // only the exact credential lifecycle receives its independent parser and issuer
        if matches!(
            self,
            Self::Create | Self::Health | Self::Rotate | Self::Acknowledge
        ) {
            let body = native_http::automatic_enrollment_lifecycle_json(
                request.body().unwrap_or(&serde_json::Value::Null),
            );
            let input = LeaderboardOrdinaryDispatchInput {
                body: LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(&body),
            };
            let dispatch = OrdinaryParsedDispatch::Admitted(request);
            let mut admission = owner.automatic_enrollment_admission();
            let mut nonce_hasher = owner.automatic_enrollment_nonce_hasher();
            let common = EnrollmentLifecycleCommonPorts {
                admission: &mut admission,
                nonce_hasher: &mut nonce_hasher,
                status,
            };
            let result = match self {
                Self::Create => {
                    execute_ordinary_leaderboard_enrollment_create_terminal(
                        dispatch,
                        environment,
                        input,
                        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
                            user,
                            now,
                            route: EnrollmentLifecycleCreatePorts {
                                common,
                                configuration: &mut owner
                                    .automatic_enrollment_issue_configuration(),
                                readiness: &mut owner.automatic_enrollment_readiness(),
                                database: &mut owner.automatic_enrollment_create_database(),
                                issuer: &mut owner.automatic_enrollment_issuer(),
                            },
                        },
                        freshness,
                        output,
                    )
                    .await
                }
                Self::Health => {
                    execute_ordinary_leaderboard_enrollment_health_update_terminal(
                        dispatch,
                        environment,
                        input,
                        OrdinaryLeaderboardEnrollmentHealthTerminalPorts {
                            user,
                            now,
                            route: EnrollmentLifecycleHealthAckPorts {
                                common,
                                database: &mut owner.automatic_enrollment_health_database(),
                            },
                        },
                        freshness,
                        output,
                    )
                    .await
                }
                Self::Rotate => {
                    execute_ordinary_leaderboard_enrollment_rotate_terminal(
                        dispatch,
                        environment,
                        input,
                        OrdinaryLeaderboardEnrollmentRotateTerminalPorts {
                            user,
                            now,
                            route: EnrollmentLifecycleRotatePorts {
                                common,
                                configuration: &mut owner
                                    .automatic_enrollment_issue_configuration(),
                                readiness: &mut owner.automatic_enrollment_readiness(),
                                database: &mut owner.automatic_enrollment_rotation_database(),
                                issuer: &mut owner.automatic_enrollment_issuer(),
                            },
                        },
                        freshness,
                        output,
                    )
                    .await
                }
                Self::Acknowledge => {
                    execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal(
                        dispatch,
                        environment,
                        input,
                        OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts {
                            user,
                            now,
                            route: EnrollmentLifecycleHealthAckPorts {
                                common,
                                database: &mut owner.automatic_enrollment_health_database(),
                            },
                        },
                        freshness,
                        output,
                    )
                    .await
                }
                _ => unreachable!("only automatic credential lifecycle selected"),
            };
            return result.map(|next| next.is_none()).map_err(|_| InvalidOutput);
        }
        match self {
            Self::List => execute_ordinary_leaderboard_enrollment_list_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                OrdinaryLeaderboardEnrollmentListTerminalPorts {
                    user,
                    now,
                    status,
                    admission: &mut owner.automatic_enrollment_admission(),
                    database: &mut owner.automatic_enrollment_account_database(),
                },
                freshness,
                output,
            )
            .await
            .map(|next| next.is_none())
            .map_err(|_| InvalidOutput),
            Self::Disable => {
                let value = request.body().cloned().unwrap_or(serde_json::Value::Null);
                execute_ordinary_leaderboard_enrollment_disable_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    native_http::automatic_enrollment_disable_input(&value),
                    OrdinaryLeaderboardEnrollmentDisableTerminalPorts {
                        user,
                        now,
                        status,
                        database: &mut owner.automatic_enrollment_account_database(),
                    },
                    freshness,
                    output,
                )
                .map(|next| next.is_none())
                .map_err(|_| InvalidOutput)
            }
            Self::Revoke => execute_ordinary_leaderboard_enrollment_revoke_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                OrdinaryLeaderboardEnrollmentRevokeTerminalPorts {
                    user,
                    now,
                    status,
                    admission: &mut owner.automatic_enrollment_admission(),
                    database: &mut owner.automatic_enrollment_revoke_database(),
                },
                freshness,
                output,
            )
            .await
            .map(|next| next.is_none())
            .map_err(|_| InvalidOutput),
            _ => unreachable!("automatic credential lifecycle handled above"),
        }
    }
}

/// Bound each signed leaderboard route to its single trusted parser.
#[derive(Clone, Copy)]
enum ForegroundRoute {
    Read,
    Delete,
    Preferences,
    TerminalLocation,
    Vessel,
}

impl ForegroundRoute {
    /// Accept only canonical routes wired to physical transactions.
    fn selected(id: &str) -> Option<Self> {
        match id {
            "http.api-leaderboards.get.api-leaderboards-preferences"
            | "http.api-leaderboards.get.api-leaderboards-checkins-terminals-terminalid-status"
            | "http.api-leaderboards.get.api-leaderboards-checkins-vessels-vesselid-status" => {
                Some(Self::Read)
            }
            "http.api-leaderboards.delete.api-leaderboards-account" => Some(Self::Delete),
            "http.api-leaderboards.put.api-leaderboards-preferences" => Some(Self::Preferences),
            "http.api-leaderboards.post.api-leaderboards-checkins-terminals"
            | "http.api-leaderboards.post.api-leaderboards-presence-terminals" => {
                Some(Self::TerminalLocation)
            }
            "http.api-leaderboards.post.api-leaderboards-checkins-vessels" => Some(Self::Vessel),
            _ => None,
        }
    }

    /// Run the held route with one scoped PostgreSQL owner.
    async fn write(
        self,
        request: BoundOrdinaryApplicationRequest<'_, serde_json::Value>,
        environment: OrdinaryRuntimeEnvironment,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        state: &State,
        freshness: Freshness<'_>,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let store = state.foreground.as_ref().ok_or(InvalidOutput)?;
        let mut effects = store.effects();
        let status = &mut CurrentWsfStatus(state);
        let input = match self {
            Self::Read => {
                let result = execute_ordinary_leaderboard_account_read(
                    request,
                    environment,
                    user,
                    &mut effects,
                    status,
                )
                .await
                .map_err(|_| InvalidOutput)?;
                // leave non-selected responses uncommitted
                let OrdinaryLeaderboardAccountRead::Response(response) = result else {
                    return Ok(false);
                };
                response.write(freshness, output)?;
                return Ok(true);
            }
            Self::Delete => {
                return execute_ordinary_leaderboard_account_delete_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    LeaderboardOrdinaryDispatchInput::without_body(),
                    OrdinaryLeaderboardDeleteTerminalPorts {
                        user,
                        effects: &mut effects,
                        status,
                    },
                    freshness,
                    output,
                )
                .await
                .map(|next| next.is_none())
                .map_err(|_| InvalidOutput);
            }
            Self::Preferences => foreground_leaderboard_http::preferences_input(
                request.body().unwrap_or(&serde_json::Value::Null),
            ),
            Self::TerminalLocation => foreground_leaderboard_http::terminal_location_input(
                request.body().unwrap_or(&serde_json::Value::Null),
            ),
            Self::Vessel => foreground_leaderboard_http::vessel_checkin_input(
                request.body().unwrap_or(&serde_json::Value::Null),
            ),
        };
        let input = match input {
            Ok(input) => input,
            Err(error) => {
                let response = reject_ordinary_leaderboard_account_mutation(
                    request,
                    user,
                    &mut effects,
                    status,
                    error.message(),
                )
                .await
                .map_err(|_| InvalidOutput)?;
                response.write(freshness, output)?;
                return Ok(true);
            }
        };
        let result = execute_ordinary_leaderboard_account_mutation(
            request,
            environment,
            input,
            user,
            &mut effects,
            status,
        )
        .await
        .map_err(|_| InvalidOutput)?;
        let OrdinaryLeaderboardAccountMutation::Response(response) = result else {
            return Ok(false);
        };
        response.write(freshness, output)?;
        Ok(true)
    }
}

struct PrivateRouteContext<'a> {
    headers: &'a hyper::HeaderMap,
    secure: bool,
    state: &'a State,
    source: std::net::IpAddr,
    freshness: Freshness<'a>,
}

impl PrivateRoute {
    /// Development mail may look up verified accounts but may not mutate Auth0 identities.
    fn blocked_development_mail_effect(&self, development_worker: bool) -> bool {
        development_worker
            && matches!(
                self,
                Self::DeleteUser | Self::IosMigrationLink | Self::IosMigrationVerification
            )
    }

    /// Execute signed authorization before opening the exact selected private data owner.
    async fn write(
        self,
        mut request: BoundOrdinaryApplicationRequest<'_, serde_json::Value>,
        environment: OrdinaryRuntimeEnvironment,
        context: PrivateRouteContext<'_>,
        mut output: Output,
    ) -> Result<Option<Reply>, InvalidOutput> {
        let PrivateRouteContext {
            headers,
            secure,
            state,
            source,
            freshness,
        } = context;
        // refuse provider-changing operations before constructing any identity effect
        if self.blocked_development_mail_effect(
            state
                .ticket_email
                .as_ref()
                .is_some_and(|runtime| runtime.development_worker()),
        ) {
            let mut response = wallet_reply(
                StatusCode::SERVICE_UNAVAILABLE,
                Some("development_identity_mutation_unavailable"),
                None,
            );
            response.headers_mut().extend(output.headers);
            return Ok(Some(response));
        }
        let (Some(auth), Some(database)) = (&state.feature_auth, &state.database) else {
            return Ok(None);
        };
        // don't start signed identity work for a locally unconfigured leaderboard owner
        if matches!(self, Self::Foreground(_)) && state.foreground.is_none() {
            return Ok(None);
        }
        let head = request.ingress().request();
        // untrusted scheme or host cannot establish a proof target
        let origin = if state.development_host
            || (state.live_camera_development_auth && matches!(self, Self::CameraCrop))
        {
            (head.authority == Some(CAMERA_DEVELOPMENT_HOST)).then_some(CAMERA_DEVELOPMENT_ORIGIN)
        } else {
            (head.authority == Some(deployment_profile::BASE_AUTHORITY))
                .then_some(deployment_profile::BASE_ORIGIN)
        };
        let request_url = origin
            .filter(|_| secure)
            .map_or_else(String::new, |origin| format!("{origin}{}", head.target));
        let raw_query = head.target.split_once('?').map(|(_, query)| query);
        let token = request_query::parameter(raw_query, "access_token");
        let input = AuthInput {
            authorization: header_text(headers, "authorization"),
            dpop_proof: header_text(headers, "dpop"),
            query_access_token: match &token {
                request_query::Parameter::Scalar(value) => Some(value.as_str()),
                _ => None,
            },
            body_access_token: None,
            form_encoded: false,
            method: head.method,
            request_url: &request_url,
        };
        let decision = match self {
            Self::FeatureMe => auth.authorize(database, input).await,
            Self::User | Self::UpdateUser | Self::DeleteUser => {
                auth.authorize_current_user(database, input).await
            }
            Self::IosMigrationStatus | Self::IosMigrationVerification | Self::IosMigrationLink => {
                auth.authorize_ios_migration(database, input).await
            }
            Self::Supporter => auth.authorize_supporter_status(database, input).await,
            Self::SupporterPreferences | Self::SupporterReconcile | Self::SupporterManagement => {
                auth.authorize_supporter_mutation(database, input).await
            }
            Self::Admin => auth.authorize_admin_request(database, input).await,
            Self::Foreground(_) => auth.authorize_foreground_leaderboard(database, input).await,
            Self::TicketDelete => auth.authorize_ticket_delete(database, input).await,
            Self::TicketRead => auth.authorize_ticket_read(database, input).await,
            Self::Automatic(_) => auth.authorize_automatic_leaderboard(database, input).await,
            Self::CameraCrop => auth.authorize_camera_ai(database, input).await,
        };
        let operation = match request.resolution(environment).kind() {
            OrdinaryApiResolutionKind::Endpoint(endpoint) => {
                state.telemetry.as_ref().map(|_| endpoint.id())
            }
            _ => return Ok(None),
        };
        let wsf_status = || state.wsf_status();
        // anonymous and revoked ticket reads use the original optional-auth response owner
        if matches!(self, Self::TicketRead)
            && let Ok(decision) = decision
        {
            let ticket = state.ticket.as_ref().ok_or(InvalidOutput)?;
            let result = ticket
                .read(request, environment, decision, wsf_status)
                .await
                .map_err(|_| InvalidOutput)?;
            let OrdinaryAccountRead::Response(response) = result else {
                return Ok(None);
            };
            response.write(freshness, &mut output)?;
            return state.finish_operation(output, operation);
        }
        // direct optional-auth rejections keep the ticket controller's exact private output
        if matches!(self, Self::TicketDelete)
            && let Ok(decision) = decision
        {
            let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
            let result = execute_authorized_ordinary_ticket_delete(
                request,
                environment,
                ferry_application::api::ticket_delete::TicketDeleteAuth::Decision(decision),
                wsf_status,
                &accounts.ticket_delete_effects(),
            )
            .await
            .map_err(|_| InvalidOutput)?;
            let OrdinaryAccountMutation::Response(response) = result else {
                return Ok(None);
            };
            response.write(freshness, &mut output)?;
            return state.finish_operation(output, operation);
        }
        let refusal = match decision {
            Ok(AuthDecision::Anonymous | AuthDecision::Unauthorized) => {
                OrdinaryRequiredAuthRefusal::DirectUnauthorized
            }
            Err(ref error) => {
                let (AuthFailure::Validation(error) | AuthFailure::Revocation(error)) = error;
                OrdinaryRequiredAuthRefusal::MiddlewareError(error.hints())
            }
            Ok(AuthDecision::User(user)) => {
                let written = match self {
                    Self::FeatureMe => {
                        let features = state.features.as_ref().ok_or(InvalidOutput)?;
                        let result = execute_ordinary_feature_me_read(
                            request,
                            environment,
                            &user,
                            wsf_status,
                            &features.feature_me_effects(),
                        )
                        .await;
                        // only a completed selected feature response can enter the writer
                        if let OrdinaryAccountStatusRead::Response(response) = result {
                            response.write(freshness, &mut output)?;
                            true
                        } else {
                            false
                        }
                    }
                    Self::User => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        // make verified first use opportunistic without replacing the durable sweep
                        if let Some(ticket_email) = state.ticket_email.as_ref() {
                            ticket_email.bootstrap(auth, user.subject()).await;
                        }
                        execute_ordinary_current_user_read_terminal(
                            OrdinaryParsedDispatch::Admitted(request),
                            environment,
                            &user,
                            &accounts.user_effects(),
                            &mut CurrentWsfStatus(state),
                            freshness,
                            &mut output,
                        )
                        .await
                        .map_err(|_| InvalidOutput)?
                        .is_none()
                    }
                    Self::UpdateUser => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let input = request
                            .body()
                            .map_or(UserUpdateJson::Null, account_http::user_update_json);
                        execute_ordinary_user_settings_update_terminal(
                            OrdinaryParsedDispatch::Admitted(request),
                            environment,
                            OrdinaryUserSettingsUpdateTerminalPorts {
                                user: &user,
                                input: &input,
                                effects: &accounts.user_effects(),
                                status: &mut CurrentWsfStatus(state),
                            },
                            freshness,
                            &mut output,
                        )
                        .await
                        .map_err(|_| InvalidOutput)?
                        .is_none()
                    }
                    Self::Supporter => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let result = execute_ordinary_supporter_status_read(
                            request,
                            environment,
                            &user,
                            &accounts.supporter_effects(),
                            &mut CurrentWsfStatus(state),
                        )
                        .await
                        .map_err(|_| InvalidOutput)?;
                        // keep HEAD and cache semantics with the typed route response
                        if let OrdinaryAccountStatusRead::Response(response) = result {
                            response.write(freshness, &mut output)?;
                            true
                        } else {
                            false
                        }
                    }
                    Self::DeleteUser => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let value = request.body().cloned().unwrap_or(serde_json::Value::Null);
                        let effects = accounts.deletion_effects(auth.account_deletion_identity());
                        execute_ordinary_user_account_delete_terminal(
                            OrdinaryParsedDispatch::Admitted(request),
                            environment,
                            account_http::user_delete_input(&value),
                            OrdinaryUserDeleteTerminalPorts {
                                user: &user,
                                effects: &effects,
                                status: &mut CurrentWsfStatus(state),
                            },
                            freshness,
                            &mut output,
                        )
                        .await
                        .map_err(|_| InvalidOutput)?
                        .is_none()
                    }
                    Self::IosMigrationStatus => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let result = execute_ordinary_ios_migration_status_read(
                            request,
                            environment,
                            accounts.ios_migration_route(),
                            &user,
                            wsf_status,
                            &auth.ios_migration_effects(),
                        )
                        .await
                        .map_err(|_| InvalidOutput)?;
                        // no migration token or identity details enter other routes
                        if let OrdinaryAccountStatusRead::Response(response) = result {
                            response.write(freshness, &mut output)?;
                            true
                        } else {
                            false
                        }
                    }
                    Self::IosMigrationVerification | Self::IosMigrationLink => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let trusted_partition = IpPartition::from_trusted_text(&source.to_string())
                            .ok_or(InvalidOutput)?;
                        let digest = Sha256::digest(trusted_partition.to_string().as_bytes());
                        let nested_partition_digest = digest[..6].try_into().expect("digest width");
                        let admission = IosMigrationAdmission {
                            trusted_partition,
                            now_ms: auth.owner_now_ms(),
                        };
                        let execution = OrdinaryIosMigrationExecution {
                            route: accounts.ios_migration_route(),
                            user: &user,
                            admission,
                        };
                        let effects = auth.ios_migration_effects();
                        if matches!(self, Self::IosMigrationVerification) {
                            execute_ordinary_ios_migration_verification_terminal(
                                OrdinaryParsedDispatch::Admitted(request),
                                environment,
                                OrdinaryIosVerificationTerminalPorts {
                                    execution,
                                    effects: &effects,
                                    status: wsf_status,
                                    nested_partition_digest,
                                },
                                freshness,
                                &mut output,
                            )
                            .await
                            .map_err(|_| InvalidOutput)?
                            .is_none()
                        } else {
                            let value = request.body().cloned().unwrap_or(serde_json::Value::Null);
                            let view = account_http::IosMigrationJson::new(&value);
                            execute_ordinary_ios_migration_link_terminal(
                                OrdinaryParsedDispatch::Admitted(request),
                                environment,
                                OrdinaryIosLinkTerminalPorts {
                                    execution,
                                    effects: &effects,
                                    status: wsf_status,
                                    input: IosMigrationLinkInput {
                                        json: &view,
                                        root: Some(view.root()),
                                    },
                                    nested_partition_digest,
                                },
                                freshness,
                                &mut output,
                            )
                            .await
                            .map_err(|_| InvalidOutput)?
                            .is_none()
                        }
                    }
                    Self::SupporterPreferences | Self::SupporterReconcile => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let effects = accounts.supporter_effects();
                        let response = if matches!(self, Self::SupporterPreferences) {
                            let value = request.body().cloned();
                            execute_ordinary_supporter_preferences(
                                request,
                                environment,
                                &user,
                                &fare_http::QuoteJson(value.as_ref()),
                                value.as_ref(),
                                wsf_status,
                                &effects,
                            )
                            .await
                        } else {
                            execute_ordinary_supporter_reconcile(
                                request,
                                environment,
                                &user,
                                &effects,
                                &mut CurrentWsfStatus(state),
                            )
                            .await
                        }
                        .map_err(|_| InvalidOutput)?;
                        // only the completed sealed route can write the private envelope
                        if let OrdinarySupporterMutation::Response(response) = response {
                            response.write(freshness, &mut output)?;
                            true
                        } else {
                            false
                        }
                    }
                    Self::SupporterManagement => {
                        let accounts = state.accounts.as_ref().ok_or(InvalidOutput)?;
                        let source = source.to_string();
                        let result = accounts
                            .management(
                                request,
                                environment,
                                &user,
                                Some(&source),
                                &mut CurrentWsfStatus(state),
                            )
                            .await
                            .map_err(|_| InvalidOutput)?;
                        // preserve the held management wire and redirect authorization state
                        match result {
                            account_http::ManagementOutcome::Response(response) => {
                                response.write(freshness, &mut output)?;
                                true
                            }
                            account_http::ManagementOutcome::Other(other) => {
                                drop(other);
                                false
                            }
                        }
                    }
                    Self::Admin => {
                        let admin = state.admin.as_ref().ok_or(InvalidOutput)?;
                        admin
                            .write(
                                request,
                                environment,
                                &user,
                                auth,
                                freshness,
                                wsf_status,
                                &mut output,
                            )
                            .await
                            .map_err(|_| InvalidOutput)?
                    }
                    Self::Foreground(route) => {
                        Box::pin(route.write(
                            request,
                            environment,
                            &user,
                            state,
                            freshness,
                            &mut output,
                        ))
                        .await?
                    }
                    Self::Automatic(route) => {
                        Box::pin(route.write(
                            request,
                            environment,
                            &user,
                            state,
                            freshness,
                            &mut output,
                        ))
                        .await?
                    }
                    Self::CameraCrop => {
                        let owner = state.camera_crop.as_ref().ok_or(InvalidOutput)?;
                        Box::pin(owner.write(
                            request,
                            auth,
                            &user,
                            source,
                            freshness,
                            wsf_status,
                            &mut output,
                        ))
                        .await?
                    }
                    Self::TicketDelete | Self::TicketRead => {
                        unreachable!("optional ticket decision settled above")
                    }
                };
                return if written {
                    state.finish_operation(output, operation)
                } else {
                    Ok(None)
                };
            }
        };
        let strict_transport_security = request.ingress().selection().strict_transport_security;
        let response = finalize_ordinary_required_auth_refusal(&mut request, refusal, wsf_status)
            .map_err(|_| InvalidOutput)?;
        response.write(strict_transport_security, &mut output)?;
        state.finish_operation(output, operation)
    }
}

/// Admit the same common parser metadata for ordinary and browser handoffs.
fn common_body_meta(headers: &hyper::HeaderMap) -> BodyMeta<'_> {
    let header = |name| header_text(headers, name);
    let content_type = header("content-type").unwrap_or("");
    let mut media = content_type.split(';').map(str::trim);
    let application_json = media
        .next()
        .is_some_and(|value| value.eq_ignore_ascii_case("application/json"));
    let charset = media.find_map(|value| {
        let (key, value) = value.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches('"'))
    });
    let declared = match header("content-length") {
        Some(value) => value
            .parse::<u64>()
            .map_or(DeclaredLength::Malformed, DeclaredLength::Decimal),
        None => DeclaredLength::Absent,
    };
    let has_body = declared != DeclaredLength::Absent || header("transfer-encoding").is_some();
    let coding = match header("content-encoding") {
        None => ContentCoding::Identity,
        Some(value) if value.eq_ignore_ascii_case("identity") => ContentCoding::Identity,
        Some(value) if value.eq_ignore_ascii_case("gzip") => ContentCoding::Gzip,
        Some(value) if value.eq_ignore_ascii_case("deflate") => ContentCoding::Deflate,
        Some(value) if value.eq_ignore_ascii_case("br") => ContentCoding::Brotli,
        Some(value) if value.eq_ignore_ascii_case("zstd") => ContentCoding::Zstd,
        _ => ContentCoding::Unsupported,
    };
    BodyMeta {
        has_body,
        application_json,
        charset,
        declared,
        coding,
    }
}

/// Settle the global parser before evaluating any static file or document.
async fn write_web(
    route: BoundWebBody<'_>,
    meta: BodyMeta<'_>,
    body: &Bytes,
    request: &Request<()>,
    state: &State,
    rate: static_delivery::RequestRate,
    output: &mut Output,
) -> Result<bool, InvalidOutput> {
    let head = route.ingress().request();
    let preparation = route.prepare(meta, request_codec::RequestCodec::new);
    let drained = BodyOutputReadiness::Drained;
    let selected = match finalize_web_body_preparation(preparation) {
        WebBodyPreparationWire::Terminal(error) => {
            return error
                .write(drained, output)
                .map(|outcome| matches!(outcome, WebBodyOutput::Written));
        }
        WebBodyPreparationWire::Handoff(WebBodyPreparation::Static(selected)) => selected,
        WebBodyPreparationWire::Handoff(WebBodyPreparation::Read(mut reader)) => {
            // the reader retains the first framing or decode failure through end
            let _ = reader.frame(RequestBodyFrame::Data(body));
            match reader.end(&mut Json(meta.charset)) {
                Ok(selected) => selected,
                Err(failure) => match finalize_web_body_failure(failure) {
                    WebBodyFailureWire::Terminal(error) => {
                        return error
                            .write(drained, output)
                            .map(|outcome| matches!(outcome, WebBodyOutput::Written));
                    }
                    WebBodyFailureWire::Handoff(_) => return Ok(false),
                },
            }
        }
        // unclassified and development-mode diagnostics are not reflected
        _ => return Ok(false),
    };
    // the development page cannot make a production asset lookup read repository files
    if let Some(camera) = state.camera_crop.as_ref().filter(|_| !state.deployed)
        && camera.write_page(head.method, head.target, output).await?
    {
        return Ok(true);
    }
    static_delivery::write(
        selected,
        head.method,
        head.target,
        request.headers(),
        state,
        rate,
        output,
    )
    .await
}

/// Lend a transport-validated text header to the selected owner.
fn header_text<'a>(headers: &'a hyper::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Match the private document aliases without allocating an unbounded decoded path.
fn private_ticket_document(path: &str) -> bool {
    ["/tickets", "/ticket-email-erase"]
        .iter()
        .any(|expected| ticket_document_matches(path, expected))
}

/// Match one document route, its percent-encoded and case aliases, and trailing slashes.
fn ticket_document_matches(path: &str, expected: &str) -> bool {
    let mut input = path.as_bytes().iter().copied();
    // decode only the short ascii route and compare case-insensitively
    for wanted in expected.bytes() {
        let decoded = match input.next() {
            Some(b'%') => {
                let high = input.next().and_then(|byte| (byte as char).to_digit(16));
                let low = input.next().and_then(|byte| (byte as char).to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => (high * 16 + low) as u8,
                    _ => return false,
                }
            }
            Some(byte) => byte,
            None => return false,
        };
        // unrelated or malformed routes retain their existing document policy
        if decoded.to_ascii_lowercase() != wanted {
            return false;
        }
    }
    input.all(|byte| byte == b'/')
}

#[cfg(test)]
#[test]
/// Encoded private routes cannot shed framing or indexing protection.
fn private_ticket_document_aliases() {
    // cover browser-router aliases and unrelated paths without network effects
    for path in [
        "/tickets",
        "/TICKETS/",
        "/tick%65ts",
        "/ticket-email-erase///",
    ] {
        assert!(private_ticket_document(path), "{path}");
    }
    // only erasure aliases leave search results
    assert!(ticket_document_matches(
        "/Ticket-Email-Erase/",
        "/ticket-email-erase"
    ));
    assert!(!ticket_document_matches("/tickets", "/ticket-email-erase"));
    // malformed and longer routes must not change global page policy
    for path in [
        "/",
        "/login",
        "/tickets-extra",
        "/tickets/a",
        "/tick%6ts",
        "/%ffickets",
    ] {
        assert!(!private_ticket_document(path), "{path}");
    }
}

/// Serve a bounded socket; forwarding is evaluated only by the selected deployment profile.
async fn handle(
    request: Request<Incoming>,
    peer: SocketAddr,
    tls: bool,
    state: &Arc<State>,
) -> Result<Reply, Infallible> {
    let (head, incoming) = request.into_parts();
    let request = Request::from_parts(head, ());
    let mut reply = dispatch(&request, incoming, peer, tls, state)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| refusal(StatusCode::SERVICE_UNAVAILABLE, false));
    // deny embedding before scripts can observe a private page or erasure fragment
    if private_ticket_document(request.uri().path()) {
        reply
            .headers_mut()
            .insert("x-frame-options", HeaderValue::from_static("DENY"));
        reply.headers_mut().append(
            "content-security-policy",
            HeaderValue::from_static("frame-ancestors 'none'"),
        );
        // the public tickets page stays indexable while erasure links stay out of search
        if ticket_document_matches(request.uri().path(), "/ticket-email-erase") {
            reply.headers_mut().insert(
                "x-robots-tag",
                HeaderValue::from_static("noindex, nofollow"),
            );
        }
    }
    Ok(reply)
}

/// Bound physical body collection only for a selected owner that needs it.
async fn collect_body(incoming: Incoming, limit: usize) -> Result<Bytes, StatusCode> {
    // retain a bounded wire representation before claiming the connection is reusable
    let incoming = Limited::new(incoming, limit);
    match timeout(Duration::from_secs(5), incoming.collect()).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(error)) if error.is::<LengthLimitError>() => Err(StatusCode::PAYLOAD_TOO_LARGE),
        Ok(Err(_)) => Err(StatusCode::BAD_REQUEST),
        Err(_) => Err(StatusCode::REQUEST_TIMEOUT),
    }
}

/// Serve authenticated TLS or direct plaintext through the same bounded HTTP parser.
async fn serve_connection<T>(
    socket: T,
    peer: SocketAddr,
    tls: bool,
    state: Arc<State>,
    mut draining: watch::Receiver<bool>,
) where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(5))
        .max_headers(64)
        .max_buf_size(32_768);
    // private development detection may use both the source and detector request budgets
    let limit = if state.camera_crop.is_some() && !state.deployed {
        85
    } else {
        20
    };
    let connection = std::pin::pin!(http.serve_connection(
        TokioIo::new(socket),
        service_fn(move |request| {
            let state = Arc::clone(&state);
            // carry physical TLS independently of any later trusted proxy assertion
            async move { handle(request, peer, tls, &state).await }
        }),
    ));
    // stop keep-alive admission while preserving the current response on this socket
    let _ = timeout(Duration::from_secs(limit), async {
        match select(std::pin::pin!(draining.changed()), connection).await {
            Either::Left((_, mut connection)) => {
                connection.as_mut().graceful_shutdown();
                let _ = connection.await;
            }
            Either::Right(_) => {}
        }
    })
    .await;
}

/// Keep the task's runtime local and leave readiness false until initialized.
fn main() -> io::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(run())
}

/// Run the accept loop until the operating system requests shutdown.
async fn run() -> io::Result<()> {
    let argument = env::args().nth(1).unwrap_or_else(|| "127.0.0.1:0".into());
    // the ECS readiness command is a one-shot client and never opens a listener
    if argument == "--probe-ready" {
        let mut arguments = env::args().skip(2);
        let target = arguments
            .next()
            .ok_or_else(|| io::Error::other("missing local readiness target"))?;
        // refuse extra operands rather than accidentally probing a different command
        if arguments.next().is_some() {
            return Err(io::Error::other("unexpected readiness probe operand"));
        }
        return readiness_probe::check(&target).await;
    }
    // the physical lock probe never starts a listener or scheduler operations
    if argument == "--verify-disposable-owner-lock" {
        return verify_disposable_owner_lock().await;
    }
    // exercise row/token fencing separately without starting a real operation
    if argument == "--verify-disposable-operation-leases" {
        return verify_disposable_operation_leases().await;
    }
    // compose one owned, leased NOAA refresh without registering a scheduler
    if argument == "--verify-disposable-scheduler-runtime" {
        return verify_disposable_scheduler_runtime().await;
    }
    // run the scoped scheduler only against marked PostgreSQL and local TLS providers
    if argument == "--verify-disposable-live-scheduler" {
        return verify_disposable_live_scheduler().await;
    }
    // probe both crossing statement shapes against their exact disposable rows
    if argument == "--verify-disposable-wsf-schedule-sql" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let result = wsf_schedule_sql::verify_disposable(&database).await;
        database.close().await;
        return result;
    }
    // require the same explicit fixture authority for the short WSF transaction
    if argument == "--verify-disposable-wsf-short-sql" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        database.verify_fixture().await?;
        let result = wsf_short_sql::verify_disposable(&database).await;
        database.close().await;
        return result;
    }
    // exercise the fixed WSDOT TLS and private detector routes without production access
    if argument == "--verify-disposable-camera-line-transport" {
        let (address, roots) = configure_provider_fixture(
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA",
        )?;
        let endpoint = env::var("FERRY_LOCAL_CLASSICAL_DETECTOR_FIXTURE_ENDPOINT")
            .map_err(|_| io::Error::other("missing detector fixture transport"))?;
        let camera = env::var("FERRY_LOCAL_CLASSICAL_DETECTOR_FIXTURE_CAMERA")
            .map_err(|_| io::Error::other("missing detector fixture camera"))?;
        let cache = Arc::new(camera_line_runtime::ReadCache::new());
        let runtime = camera_line_runtime::Runtime::fixture(cache, endpoint, address, roots)?;
        return runtime.verify_one(&camera).await;
    }
    // exercise retention only on an explicitly marked local database
    if argument == "--verify-disposable-native-retention" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        database.verify_fixture().await?;
        let cleanup = native_sql::CleanupDatabase::new(&database);
        let result = cleanup.run(Arc::new(AtomicBool::new(true))).await;
        cleanup.close().await;
        database.close().await;
        let completed = result?;
        eprintln!("native retention {:?}", completed.telemetry());
        if [completed.receipts, completed.enrollments, completed.configs]
            .iter()
            .all(|step| step.count == 1)
        {
            return Ok(());
        }
        return Err(io::Error::other(
            "disposable native retention census mismatch",
        ));
    }
    // exercise capacity retention only on its explicitly marked rollover fixture
    if argument == "--verify-disposable-capacity-retention" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        database.verify_fixture().await?;
        let cleanup = capacity_retention_sql::Database::new(&database);
        let rejected = cleanup
            .run(1_800_000_000, Arc::new(AtomicBool::new(false)))
            .await;
        let result = cleanup
            .run(1_800_000_000, Arc::new(AtomicBool::new(true)))
            .await;
        cleanup.close().await;
        database.close().await;
        let completed = result?;
        if rejected.is_err() && completed.deleted == 1 && !completed.exhausted_batch_budget {
            return Ok(());
        }
        return Err(io::Error::other(
            "disposable capacity retention census mismatch",
        ));
    }
    // open only marked SQL and a pinned loopback provider for a scheduled fare proof
    if argument == "--verify-disposable-fare-refresh" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let fares = configure_fares(Some(&database), false, false)
            .await?
            .ok_or_else(|| io::Error::other("fare fixture must be enabled"))?;
        let result = fares
            .effects
            .refresh_catalogs(Arc::new(AtomicBool::new(true)))
            .await;
        fares.close().await;
        database.close().await;
        return match result {
            Ok(count) if count > 0 => Ok(()),
            evidence => Err(io::Error::other(format!(
                "disposable fare refresh did not commit: {evidence:?}"
            ))),
        };
    }
    // the public holiday probe can reach only an explicit disposable peer
    if argument == "--verify-disposable-forecast-holidays" {
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_NAGER_FIXTURE_CA",
        )?;
        return forecast_holiday_https::verify(forecast_holiday_https::Transport::fixture(
            roots, endpoint,
        )?)
        .await;
    }
    // use the production forecast worker with marked PostgreSQL and synthetic Nager
    if argument == "--verify-disposable-active-forecast" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_NAGER_FIXTURE_CA",
        )?;
        let holidays = forecast_holiday_https::Transport::fixture(roots, endpoint)?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_WSF_FIXTURE_CA",
        )?;
        let wsf = wsf_https::Transport::local(endpoint, roots)
            .map_err(|_| io::Error::other("invalid disposable WSF fixture"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let result = forecast_runtime::verify_disposable(&database, holidays, wsf).await;
        database.close().await;
        return result;
    }
    // admit the comparative forecast worker only against marked disposable storage
    if argument == "--benchmark-disposable-forecast-worker" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_NAGER_FIXTURE_CA",
        )?;
        let holidays = forecast_holiday_https::Transport::fixture(roots, endpoint)?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let result = forecast_benchmark_worker::run(&database, holidays).await;
        database.close().await;
        return result;
    }
    // run the retained forecast compute path without registering a job or opening a database
    if argument == "--verify-disposable-forecast-compute" {
        return forecast_compute_fixture::verify();
    }
    // prove the real auth watermark without admitting a token or starting HTTP
    if argument == "--verify-disposable-revocation" {
        return verify_disposable_revocation().await;
    }
    // verify the subject-free ranking and badge projection in a marked database
    if argument == "--verify-disposable-public-leaderboard" {
        return verify_disposable_public_leaderboard().await;
    }
    // verify cancellation on its own disposable session and restart no query
    if argument == "--verify-disposable-pg-cancel" {
        return verify_disposable_pg_cancel().await;
    }
    // audit only the existing read statement against the isolated crossings fixture
    if argument == "--verify-disposable-historical-schedule" {
        return verify_disposable_historical_schedule().await;
    }
    // the WSF fixture uses only a separately supplied local TLS server
    if argument == "--verify-disposable-wsf-transport" {
        return verify_disposable_wsf_transport().await;
    }
    // weather verification uses a local TLS emulator and no persistence or scheduler
    if argument == "--verify-disposable-open-meteo-transport" {
        return verify_disposable_weather_transport().await;
    }
    // the migrated forecast store can also be checked without a provider connection
    if argument == "--verify-disposable-weather-forecast-store" {
        return verify_disposable_weather_store().await;
    }
    // run the typed refresh once without registering a scheduler source
    if argument == "--verify-disposable-open-meteo-job" {
        return verify_disposable_weather_job().await;
    }
    // NOAA fixture requests are also isolated from normal startup and persistence
    if argument == "--verify-disposable-noaa-tide-transport" {
        return verify_disposable_tide_transport().await;
    }
    // probe the exact tide persistence conflict behavior on a marked local schema
    if argument == "--verify-disposable-tide-forecast-store" {
        return verify_disposable_tide_store().await;
    }
    // run exactly one tide job against the verified TLS and migrated Postgres fixtures
    if argument == "--verify-disposable-noaa-tide-job" {
        return verify_disposable_tide_job().await;
    }
    // the Places fixture accepts only synthetic input and a pinned local TLS destination
    if argument == "--verify-disposable-google-places-transport" {
        return verify_disposable_google_places_transport().await;
    }
    // exercise one canonical charged Routes request only against loopback and marked SQL
    if argument == "--verify-disposable-google-routes-transport" {
        return verify_disposable_google_routes_transport().await;
    }
    // contain WIF, Metrics and the AWS credentials fixture to marked local authorities
    if argument == "--verify-disposable-google-monitoring" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let (google, roots) = configure_provider_fixture(
            "FERRY_LOCAL_GOOGLE_MONITORING_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_GOOGLE_MONITORING_FIXTURE_CA",
        )?;
        let ecs = env::var("FERRY_LOCAL_GOOGLE_MONITORING_ECS_FIXTURE")
            .ok()
            .and_then(|address| address.parse().ok())
            .ok_or_else(|| io::Error::other("missing disposable task credentials transport"))?;
        let exporter = google_monitoring::Runtime::fixture(&database, roots, google, ecs).await?;
        let fence = Arc::new(AtomicBool::new(true));
        let result = async {
            exporter.run(Arc::clone(&fence)).await?;
            exporter.run(Arc::clone(&fence)).await?;
            // a revoked owner must not acquire credentials or write a metric
            fence.store(false, Ordering::Release);
            if exporter.run(fence).await.is_ok() {
                return Err(io::Error::other("revoked metric owner accepted"));
            }
            Ok(())
        }
        .await;
        exporter.close().await;
        database.close().await;
        return result;
    }
    // run sports and school writes only against the marked provider and database fixtures
    if argument == "--verify-disposable-demand-events" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let (address, roots) = configure_provider_fixture(
            "FERRY_LOCAL_DEMAND_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_DEMAND_FIXTURE_CA",
        )?;
        let result = demand_event_runtime::verify_disposable(&database, address, roots).await;
        database.close().await;
        return result;
    }
    // use the same physical accounting owner without the provider transport
    if argument == "--verify-disposable-google-usage" {
        return verify_disposable_google_usage().await;
    }
    // combine the typed provider with migrated accounting on a marked fixture only
    if argument == "--verify-disposable-accounted-places" {
        return verify_disposable_accounted_places().await;
    }
    // the notification fixture cannot admit external effects or open a listener
    if argument == "--verify-disposable-wsf-notifications" {
        return verify_disposable_wsf_notifications().await;
    }
    // this issuer and signed token belong only to the private TLS fixture
    if argument == "--verify-disposable-auth0-fixture" {
        return verify_disposable_auth0_fixture().await;
    }
    // the composed guard uses a marked database and independently signed fixture tokens
    if argument == "--verify-disposable-auth0-guard" {
        return verify_disposable_auth_guard().await;
    }
    // exercise the camera prompt and response wire with only a synthetic local credential
    if argument == "--verify-disposable-openai-camera-transport" {
        return verify_disposable_openai_camera_transport().await;
    }
    // execute the complete camera loop only against a marked database and loopback peers
    if argument == "--verify-disposable-openai-camera-pipeline" {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
            .map_err(|_| io::Error::other("missing disposable camera database configuration"))?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let (source, roots) = configure_provider_fixture(
            "FERRY_LOCAL_CAMERA_PIPELINE_SOURCE",
            "FERRY_LOCAL_CAMERA_PIPELINE_CA",
        )?;
        let provider = env::var("FERRY_LOCAL_CAMERA_PIPELINE_PROVIDER")
            .ok()
            .and_then(|value| value.parse::<SocketAddr>().ok())
            .filter(|address| address.ip().is_loopback() && address.port() > 0)
            .ok_or_else(|| io::Error::other("missing disposable camera provider peer"))?;
        let detector = env::var("FERRY_LOCAL_CAMERA_PIPELINE_DETECTOR")
            .map_err(|_| io::Error::other("missing disposable camera detector peer"))?;
        let runtime = Arc::new(
            openai_camera_runtime::Runtime::fixture(&database, roots, source, provider, &detector)
                .await?,
        );
        let result = runtime.verify().await;
        runtime.close().await;
        database.close().await;
        return result;
    }
    // verify the signed fixture-confined S3 release index independently of HTTP admission
    if argument == "--verify-disposable-ota-release-index" {
        return verify_disposable_ota_release_index().await;
    }
    // verify only the signed synthetic proof corpus without opening a listener
    if argument == "--verify-disposable-dpop-proof" {
        return dpop_fixture::verify_fixture();
    }
    // verify exact synthetic webhook bytes without accepting traffic or opening storage
    if argument == "--verify-disposable-revenuecat-signature" {
        return revenuecat_auth::verify_fixture();
    }
    // compare decoded fixture envelopes without opening storage or HTTP
    if argument == "--verify-disposable-revenuecat-envelope" {
        return revenuecat_envelope::verify_fixture();
    }
    // test durable inbox writes only after verifying the disposable schema marker
    if argument == "--verify-disposable-revenuecat-inbox" {
        return verify_disposable_revenuecat_inbox().await;
    }
    // run only against the separately marked disposable ticket email schema
    if matches!(
        argument.as_str(),
        "--verify-disposable-ticket-email"
            | "--verify-disposable-ticket-email-process"
            | "--verify-disposable-ticket-email-claim"
            | "--verify-disposable-ticket-email-erase"
            | "--verify-disposable-ticket-email-delivery"
            | "--verify-disposable-ticket-email-scheduler"
    ) {
        let dsn = env::var("FERRY_LOCAL_DATABASE_URL").map_err(|_| {
            io::Error::other("missing disposable ticket email database configuration")
        })?;
        let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
        let result = match argument.as_str() {
            // fixture-only mail custody exercises the real scheduler without a web listener
            "--verify-disposable-ticket-email-scheduler" => {
                verify_disposable_ticket_email_scheduler(&database).await
            }
            "--verify-disposable-ticket-email-process" => {
                ticket_email::process_disposable(&database).await
            }
            // mail provider effects in this command are confined to the verified fixture
            "--verify-disposable-ticket-email-delivery" => {
                ticket_email::deliver_disposable(&database).await
            }
            "--verify-disposable-ticket-email-claim" | "--verify-disposable-ticket-email-erase" => {
                let (address, roots) = configure_provider_fixture(
                    "FERRY_LOCAL_TICKET_EMAIL_AUTH0_ENDPOINT",
                    "FERRY_LOCAL_TICKET_EMAIL_AUTH0_CA",
                )?;
                let auth = feature_auth::FeatureAuth::new(address, roots)
                    .map_err(|_| io::Error::other("invalid disposable mail identity provider"))?;
                ticket_email::claim_disposable(&database, &auth, argument.ends_with("-erase")).await
            }
            _ => ticket_email::verify_disposable(&database).await,
        };
        database.close().await;
        return result;
    }
    // the flow fixture serves only a freshly assigned loopback socket
    let notification_flow_fixture = argument == "--serve-disposable-notification-flow";
    if notification_flow_fixture && env::args_os().nth(2).is_some() {
        return Err(io::Error::other("unexpected notification flow fixture operand"));
    }
    let scheduler_lane_requested = argument == "--serve-production-environment-scheduler";
    // only explicit deployment commands can read production credential boundaries
    let deployment = if argument == "--serve-production" || scheduler_lane_requested {
        if env::args_os().nth(2).is_some() {
            return Err(io::Error::other("unexpected production command operand"));
        }
        Some(deployment_profile::DeploymentProfile::load()?)
    } else {
        None
    };
    let scheduler_config = if scheduler_lane_requested {
        // this lane never widens RUN_SCHEDULER to the unfinished full roster
        Some(
            live_scheduler::LiveSchedulerConfig::production(
                env::var("FERRY_RUST_SCHEDULER_LANE").ok().as_deref(),
                env::var("FERRY_RUST_SCHEDULER_QUARANTINE").ok().as_deref(),
                env::var("RUN_SCHEDULER").ok().as_deref(),
                env::var("NOAA_TIDE_APPLICATION").ok().as_deref(),
            )
            .map_err(|_| io::Error::other("invalid covered scheduler activation"))?,
        )
    } else {
        // refuse mismatched operator settings rather than quietly ignoring requested activation
        if deployment.is_some()
            && (env::var_os("FERRY_RUST_SCHEDULER_LANE").is_some()
                || env::var_os("FERRY_RUST_SCHEDULER_QUARANTINE").is_some())
        {
            return Err(io::Error::other(
                "passive production cannot activate a scheduler lane",
            ));
        }
        None
    };
    let address = match &deployment {
        Some(profile) => profile.address,
        None if notification_flow_fixture => SocketAddr::from(([127, 0, 0, 1], 0)),
        None => argument
            .parse::<SocketAddr>()
            .ok()
            .filter(|address| address.ip().is_loopback())
            .ok_or_else(|| io::Error::other("expected a loopback ip and port"))?,
    };
    // install both signal listeners before announcing any readiness
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let certificate = env::var_os("FERRY_LOCAL_HTTPS_CERT").map(std::path::PathBuf::from);
    let key = env::var_os("FERRY_LOCAL_HTTPS_KEY").map(std::path::PathBuf::from);
    let tls = http_tls::acceptor(certificate.as_deref(), key.as_deref())?;
    let production_http = match env::var("FERRY_LOCAL_PRODUCTION_HTTP") {
        Ok(value) if value == "1" => true,
        Err(env::VarError::NotPresent) => deployment.is_some(),
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_PRODUCTION_HTTP must be 1 or unset",
            ));
        }
    };
    // the hosted development origin needs real TLS and never affects deployment mode
    let development_host = match env::var("FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST") {
        Ok(value) if value == "1" && tls.is_some() && !production_http => true,
        Err(env::VarError::NotPresent) => false,
        _ => return Err(io::Error::other("development host requires local HTTPS")),
    };
    // development scheduling is opt-in and never falls through to deployment credentials
    let development_scheduler = match env::var("FERRY_LOCAL_ENABLE_SCHEDULER") {
        Ok(value) if value == "1" && development_host && deployment.is_none() => true,
        Err(env::VarError::NotPresent) => false,
        _ => {
            return Err(io::Error::other(
                "development scheduling requires the local HTTPS origin",
            ));
        }
    };
    let camera_shadow_trial_requested = env::var_os("FERRY_LOCAL_CAMERA_AI_TRIAL_DIR").is_some();
    let development_admin = development_opt_in("FERRY_LOCAL_ENABLE_ADMIN", development_host)?;
    let development_integrations =
        development_opt_in("FERRY_LOCAL_ENABLE_INTEGRATIONS", development_host)?;
    let development_ticket_email = development_opt_in(
        "FERRY_LOCAL_ENABLE_TICKET_EMAIL",
        development_host && development_scheduler && deployment.is_none(),
    )?;
    // admit the fixture only through the existing loopback tls and provider owners
    if notification_flow_fixture
        && (!production_http || tls.is_none() || development_host || development_scheduler
            || development_integrations || camera_shadow_trial_requested
            || env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() != Ok("1")
            || env::var("FERRY_LOCAL_ENABLE_ADMIN_FIXTURE").as_deref() != Ok("1")
            || env::var("FERRY_LOCAL_ENABLE_WSF_SEED").as_deref() != Ok("1")
            || env::var_os("FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT").is_none())
    {
        return Err(io::Error::other("notification flow requires marked local tls and fixed providers"));
    }
    // do not construct a development mail owner without a management client identity
    if development_ticket_email
        && !env::var("AUTH0_SERVER_ID").is_ok_and(|value| !value.trim().is_empty())
    {
        return Err(io::Error::other(
            "development ticket email requires Auth0 management identity",
        ));
    }
    let ca = env::var_os("FERRY_LOCAL_PG_CA").map(std::path::PathBuf::from);
    let node_compatible = match env::var("FERRY_LOCAL_PG_NODE_TLS") {
        Ok(value) if value == "1" => true,
        Err(env::VarError::NotPresent) => false,
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_PG_NODE_TLS must be 1 or unset",
            ));
        }
    };
    let database = if let Some(profile) = &deployment {
        let dsn = env::var("DATABASE_URL")
            .map_err(|_| io::Error::other("production requires DATABASE_URL"))?;
        Some(postgres::ReadinessDatabase::production(
            &dsn,
            &profile.database_ca,
        )?)
    } else {
        match env::var("FERRY_LOCAL_DATABASE_URL") {
            Ok(dsn) => Some(postgres::ReadinessDatabase::local(
                &dsn,
                ca.as_deref(),
                node_compatible,
            )?),
            Err(env::VarError::NotPresent) if ca.is_some() || node_compatible => {
                return Err(io::Error::other(
                    "PostgreSQL TLS requires FERRY_LOCAL_DATABASE_URL",
                ));
            }
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => {
                return Err(io::Error::other("invalid FERRY_LOCAL_DATABASE_URL"));
            }
        }
    };
    // bind dev service owners to the same marked database as dev scheduling
    if development_admin || development_integrations || development_ticket_email {
        database
            .as_ref()
            .ok_or_else(|| io::Error::other("development services require PostgreSQL"))?
            .verify_development_database()
            .await?;
        // never turn a synthetic provider configuration into a live integration
        if env::var_os("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").is_some()
            || (development_admin && env::var_os("FERRY_LOCAL_ENABLE_ADMIN_FIXTURE").is_some())
            || (development_integrations
                && [
                    "FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE",
                    "FERRY_LOCAL_ENABLE_PAID_ROUTES_FIXTURE",
                    "FERRY_LOCAL_ENABLE_WAVE2GO_FIXTURE",
                    "FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE",
                    "FERRY_LOCAL_ENABLE_REVENUECAT_PRODUCTION_FIXTURE",
                    "FERRY_LOCAL_ENABLE_FOREGROUND_LEADERBOARD_FIXTURE",
                    "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT",
                    "FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT",
                ]
                .into_iter()
                .any(|name| env::var_os(name).is_some()))
        {
            return Err(io::Error::other(
                "development services cannot be mixed with fixture settings",
            ));
        }
    }
    let revenuecat_fixture =
        configure_revenuecat_fixture(database.as_ref(), production_http && tls.is_some()).await?;
    let revenuecat = if deployment.is_some() {
        let database = database.as_ref().expect("production PostgreSQL");
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        revenuecat_http::RevenueCatHttp::production(database, roots)?
    } else if let Some(fixture) = &revenuecat_fixture {
        let database = database
            .as_ref()
            .expect("marked RevenueCat fixture database");
        revenuecat_http::RevenueCatHttp::production_fixture(
            database,
            fixture.endpoint,
            fixture.roots.clone(),
            fixture.project.clone(),
            fixture.key.clone(),
        )?
    } else if development_integrations {
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid development RevenueCat certificate roots"))?;
        revenuecat_http::RevenueCatHttp::development(
            database.as_ref().expect("marked development PostgreSQL"),
            roots,
        )
        .await?
    } else {
        // fixture-only sandbox webhooks require explicit local admission and database provenance
        match env::var("FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE") {
            Err(env::VarError::NotPresent) => None,
            Ok(flag) if flag == "1" && !production_http && database.is_some() => {
                let database = database
                    .as_ref()
                    .expect("RevenueCat fixture database checked");
                database.verify_fixture().await?;
                Some(revenuecat_http::RevenueCatHttp::new(database)?)
            }
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE requires local development HTTP and a marked database",
                ));
            }
        }
    };
    // reuse the same paid provider limits and accounting on the marked dev lane
    let mut paid_places = if deployment.is_some() || development_integrations {
        let database = database.as_ref().expect("configured PostgreSQL");
        // use the installed Places feature switch and never open a provider without a key
        let key = (env::var("GOOGLE_PLACES_ENABLED").as_deref() == Ok("true"))
            .then(|| env::var("GOOGLE_PLACES_API_KEY").ok())
            .flatten()
            .filter(|key| {
                !key.is_empty() && key.len() <= 4_096 && HeaderValue::from_str(key).is_ok()
            });
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        let places =
            google_places_https::AccountedPlaces::production(roots, database, key.is_some())
                .map_err(|_| io::Error::other("invalid production Places transport"))?;
        let minute_override = env::var("API_PAID_PROVIDER_LIMIT").ok();
        Some(paid_places_http::PaidPlacesHttp::configured(
            places,
            key.map(Arc::from),
            minute_override.as_deref(),
        ))
    } else {
        // the paid fixture accepts only a marked database and loopback TLS provider
        match env::var("FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE") {
            Err(env::VarError::NotPresent) => None,
            Ok(flag) if flag == "1" && database.is_some() => {
                let database = database.as_ref().expect("paid Places database checked");
                database.verify_fixture().await?;
                let (endpoint, roots) = configure_provider_fixture(
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT",
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA",
                )?;
                let places = google_places_https::AccountedPlaces::new(endpoint, roots, database)
                    .map_err(|_| io::Error::other("invalid local paid Places fixture"))?;
                Some(paid_places_http::PaidPlacesHttp::new(places))
            }
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE requires a marked database and loopback Places fixture",
                ));
            }
        }
    };
    // explicit opt-in keeps a probe-only connection from acquiring write side effects
    let features = if let Some(database) = database.as_ref().filter(|_| deployment.is_some()) {
        Some(feature_sql::Database::new(database))
    } else {
        match env::var("FERRY_LOCAL_ENABLE_FEATURES") {
            Ok(value) if value == "1" => {
                Some(feature_sql::Database::new(database.as_ref().ok_or_else(
                    || io::Error::other("local features require FERRY_LOCAL_DATABASE_URL"),
                )?))
            }
            Err(env::VarError::NotPresent) => None,
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_FEATURES must be 1 or unset",
                ));
            }
        }
    };
    let camera_crop_requested = deployment.is_none()
        && !production_http
        && (env::var("FERRY_LOCAL_ENABLE_CAMERA_CROP").as_deref() == Ok("1")
            || env::var_os("FERRY_LOCAL_CAMERA_AI_STORE").is_some()
            || camera_shadow_trial_requested);
    let live_camera_development_auth =
        env::var("FERRY_LOCAL_ENABLE_CAMERA_OWNER").as_deref() == Ok("1");
    // require actual TLS and never combine a real owner with simulated issuer or provider authority
    if live_camera_development_auth
        && (!camera_crop_requested
            || tls.is_none()
            || database.is_none()
            || env::var_os("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT").is_some())
    {
        return Err(io::Error::other(
            "live camera editing needs explicit local HTTPS and signed identity",
        ));
    }
    // the paid shadow trial is valid only inside the complete live development boundary
    if camera_shadow_trial_requested
        && (!development_host
            || !development_scheduler
            || !live_camera_development_auth
            || deployment.is_some()
            || production_http
            || database.is_none()
            || env::var_os("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT").is_some())
    {
        return Err(io::Error::other(
            "camera AI trial requires the live marked development scheduler and HTTPS owner",
        ));
    }
    // authenticate development account owners through the real configured issuer
    let feature_auth = if deployment.is_some()
        || live_camera_development_auth
        || development_admin
        || development_integrations
        || development_ticket_email
    {
        Some(
            feature_auth::FeatureAuth::production_from_environment()
                .map_err(|_| io::Error::other("invalid production authentication configuration"))?
                .with_development_host(development_host),
        )
    } else {
        match env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE") {
            Err(env::VarError::NotPresent) => None,
            Ok(flag)
                if flag == "1"
                    && (production_http
                        || camera_crop_requested
                        || env::var("FERRY_LOCAL_ENABLE_WAVE2GO_FIXTURE").as_deref()
                            == Ok("1"))
                    && tls.is_some()
                    && features.is_some()
                    && database.is_some() =>
            {
                let database = database.as_ref().expect("feature auth database checked");
                database.verify_fixture().await?;
                let (endpoint, roots) = configure_provider_fixture(
                    "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT",
                    "FERRY_LOCAL_AUTH0_FIXTURE_CA",
                )?;
                Some(
                    feature_auth::FeatureAuth::new(endpoint, roots)
                        .map_err(|_| io::Error::other("invalid local feature auth fixture"))?,
                )
            }
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE requires production TLS, local features, and a marked database",
                ));
            }
        }
    };
    // configure Wave2Go without egress until a validated ticket request admits it
    let ticket = if deployment.is_some() || development_integrations {
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid Wave2Go certificates"))?;
        Some(ticket_http::TicketHttp::production(
            database.as_ref().expect("configured PostgreSQL"),
            roots,
            &tokio::runtime::Handle::current(),
        )?)
    } else {
        match env::var("FERRY_LOCAL_ENABLE_WAVE2GO_FIXTURE") {
            Err(env::VarError::NotPresent) => None,
            Ok(flag) if flag == "1" && deployment.is_none() && feature_auth.is_some() => {
                let database = database.as_ref().ok_or_else(|| {
                    io::Error::other("Wave2Go fixture requires the marked database")
                })?;
                database.verify_fixture().await?;
                let (endpoint, roots) = configure_provider_fixture(
                    "FERRY_LOCAL_WAVE2GO_FIXTURE_ENDPOINT",
                    "FERRY_LOCAL_WAVE2GO_FIXTURE_CA",
                )?;
                Some(ticket_http::TicketHttp::fixture(
                    database,
                    endpoint,
                    roots,
                    &tokio::runtime::Handle::current(),
                )?)
            }
            _ => {
                return Err(io::Error::other(
                    "invalid local Wave2Go fixture configuration",
                ));
            }
        }
    };
    let accounts = match env::var("FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE") {
        Err(env::VarError::NotPresent)
            if deployment.is_none()
                && revenuecat_fixture.is_none()
                && !development_admin
                && !development_integrations
                && !development_ticket_email =>
        {
            None
        }
        value
            if deployment.is_some()
                || revenuecat_fixture.is_some()
                || development_admin
                || development_integrations
                || development_ticket_email
                || matches!(value, Ok(ref flag) if flag == "1") =>
        {
            let (Some(database), Some(auth)) = (database.as_ref(), feature_auth.as_ref()) else {
                return Err(io::Error::other(
                    "account fixture requires signed local auth and a marked database",
                ));
            };
            // live supporter actions remain disabled without complete RevenueCat config
            let accounts = if deployment.is_some() {
                let roots = production_http::load_system_roots().map_err(|_| {
                    io::Error::other("invalid production provider certificate roots")
                })?;
                account_http::Database::production(database, Some(auth.revocation_secret()), roots)?
            } else if let Some(fixture) = &revenuecat_fixture {
                account_http::Database::revenuecat_fixture(
                    database,
                    Some(auth.revocation_secret()),
                    fixture.endpoint,
                    fixture.roots.clone(),
                    fixture.project.clone(),
                    fixture.key.clone(),
                )?
            } else {
                account_http::Database::new(database, Some(auth.revocation_secret()))
            };
            Some(accounts)
        }
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE must be 1 or unset",
            ));
        }
    };
    // the operation status owner cannot run without the shared verified auth boundary
    let admin = match env::var("FERRY_LOCAL_ENABLE_ADMIN_FIXTURE") {
        Err(env::VarError::NotPresent) if deployment.is_none() && !development_admin => None,
        value
            if deployment.is_some()
                || development_admin
                || matches!(value, Ok(ref flag) if flag == "1") =>
        {
            let Some(database) = database.as_ref().filter(|_| feature_auth.is_some()) else {
                return Err(io::Error::other(
                    "admin requires signed auth and a configured database",
                ));
            };
            Some(admin_http::AdminHttp::new(database))
        }
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_ENABLE_ADMIN_FIXTURE must be 1 or unset",
            ));
        }
    };
    // attach account mutations only to the already configured signed owner
    if let (Some(admin), Some(accounts)) = (&admin, &accounts)
        && !admin.install_accounts(Arc::clone(accounts))
    {
        return Err(io::Error::other("duplicate admin account owner"));
    }
    let push = if deployment.is_some() {
        let database = database.as_ref().expect("production PostgreSQL");
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        Some(push_runtime::Runtime::production(database, roots)?)
    } else if development_integrations && env::var_os("FIREBASE_SERVICE_ACCOUNT").is_some() {
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid development Firebase certificate roots"))?;
        Some(
            push_runtime::Runtime::development(
                database.as_ref().expect("marked development PostgreSQL"),
                roots,
            )
            .await?,
        )
    } else if env::var_os("FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT").is_some() {
        let database = database
            .as_ref()
            .filter(|_| admin.is_some())
            .ok_or_else(|| {
                io::Error::other("Firebase fixture requires a signed admin and marked database")
            })?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_FIREBASE_FIXTURE_CA",
        )?;
        Some(push_runtime::Runtime::fixture(database, roots, endpoint).await?)
    } else {
        None
    };
    // there is exactly one final queue regardless of the origin of each notification
    if let (Some(admin), Some(push)) = (&admin, &push)
        && !admin.install_push(Arc::clone(push))
    {
        return Err(io::Error::other("duplicate final push owner"));
    }
    // keep the leaderboard owner behind the same explicit feature admission
    let leaderboards = if let Some(database) = database.as_ref().filter(|_| deployment.is_some()) {
        Some(public_leaderboard_sql::Database::new(database))
    } else {
        match env::var("FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD") {
            Err(env::VarError::NotPresent) => None,
            Ok(flag) if flag == "1" && features.is_some() => Some(
                public_leaderboard_sql::Database::new(database.as_ref().ok_or_else(|| {
                    io::Error::other("local leaderboard reads require FERRY_LOCAL_DATABASE_URL")
                })?),
            ),
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD must be unset or 1 with local features",
                ));
            }
        }
    };
    // keep the content projection separate from readiness-only database connections
    let content = if let Some(database) = database.as_ref().filter(|_| deployment.is_some()) {
        Some(content_sql::Database::new(database))
    } else {
        match env::var("FERRY_LOCAL_ENABLE_CONTENT") {
            Ok(value) if value == "1" => {
                Some(content_sql::Database::new(database.as_ref().ok_or_else(
                    || io::Error::other("local content requires FERRY_LOCAL_DATABASE_URL"),
                )?))
            }
            Err(env::VarError::NotPresent) => None,
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_CONTENT must be 1 or unset",
                ));
            }
        }
    };
    let camera_line =
        camera_line_read::CameraLineRead::configure(deployment.is_some(), development_host)?
            .map(Arc::new);
    let fares = configure_fares(database.as_ref(), deployment.is_some(), development_host).await?;
    // development can read its own public index without inheriting private ECS credentials
    let ota_release_index = if deployment.is_some() {
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        ota_release_index::OtaReleaseIndexAdapter::production_from_environment(roots)
            .map_err(|_| io::Error::other("invalid production OTA release-index configuration"))?
    } else {
        match env::var("FERRY_LOCAL_OTA_RELEASES_URL") {
            Ok(url)
                if development_host
                    && env::var_os("FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT").is_none()
                    && env::var_os("FERRY_LOCAL_OTA_S3_FIXTURE_CA").is_none() =>
            {
                let roots = production_http::load_system_roots()
                    .map_err(|_| io::Error::other("invalid development OTA certificate roots"))?;
                Some(
                    ota_release_index::OtaReleaseIndexAdapter::development_public_https(
                        roots, &url,
                    )
                    .map_err(|_| io::Error::other("invalid development OTA release index"))?,
                )
            }
            Err(env::VarError::NotPresent) => configure_ota_release_index_fixture()?,
            _ => {
                return Err(io::Error::other(
                    "development OTA requires the dev HTTPS origin and no S3 fixture",
                ));
            }
        }
    };
    // do not open a diagnostics sink without explicit local configuration
    let telemetry = match env::var("FERRY_LOCAL_OPERATION_TELEMETRY") {
        Err(env::VarError::NotPresent) if deployment.is_some() => {
            Some(operation_telemetry::OperationTelemetry::default())
        }
        Err(env::VarError::NotPresent) => None,
        Ok(flag) if flag == "1" => Some(operation_telemetry::OperationTelemetry::default()),
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_OPERATION_TELEMETRY must be 1 or unset",
            ));
        }
    };
    let deployed = deployment.is_some();
    let development_alert = match env::var("FERRY_LOCAL_ENABLE_DEVELOPMENT_ALERT_FIXTURE") {
        Err(env::VarError::NotPresent) => None,
        Ok(value) if value == "1" && !deployed && !production_http => {
            Some(development_alert_http::DevelopmentAlertHttp::fixture()?)
        }
        _ => {
            return Err(io::Error::other(
                "invalid local bulletin debug configuration",
            ));
        }
    };
    let camera_crop = if camera_crop_requested {
        // do not admit the development owner without validated TLS and signed identity
        if feature_auth.is_none() {
            return Err(io::Error::other(
                "camera preview requires the signed HTTPS owner",
            ));
        }
        Some(camera_crop_http::Crop::local().await?)
    } else {
        None
    };
    let terminals = configure_terminal_seed(database.as_ref(), deployed).await?;
    if let (Some(camera), Some(terminal)) = (&camera_crop, &terminals)
        && !camera.install_terminals(Arc::clone(terminal))
    {
        return Err(io::Error::other("duplicate diagnostic departure source"));
    }
    let ads = public_ads_http::configure(
        database.as_ref(),
        deployed,
        accounts.is_some() && feature_auth.is_some() && tls.is_some(),
        development_integrations,
    )
    .await?;
    let ad_reports = ads
        .as_ref()
        .and(database.as_ref())
        .map(ad_report_http::Reports::new);
    // keep foreground requests within the signed dev account and database boundaries
    let foreground = if deployed
        || development_integrations
        || env::var("FERRY_LOCAL_ENABLE_FOREGROUND_LEADERBOARD_FIXTURE").as_deref() == Ok("1")
    {
        let database = database
            .as_ref()
            .filter(|_| feature_auth.is_some() && accounts.is_some())
            .ok_or_else(|| {
                io::Error::other("foreground leaderboards require signed account effects")
            })?;
        // local effects must never attach to an unmarked database
        if !deployed && !development_integrations {
            database.verify_fixture().await?;
        }
        Some(foreground_leaderboard_http::Database::new(database))
    } else {
        None
    };
    if let Some(paid) = paid_places.as_mut()
        && let Some(routes) = configure_sailing_recommendations(
            database.as_ref(),
            terminals.as_ref(),
            deployed || development_integrations,
        )
        .await?
    {
        paid.install_routes(routes);
    }
    let native = native_http::NativeHttp::configure(
        database.as_ref(),
        deployed,
        tls.is_some(),
        terminals.clone(),
    )
    .await?;
    let home = configure_home(
        &terminals,
        &content,
        &features,
        ads.as_ref(),
        camera_line.clone(),
        fares.as_ref().map(fare_http::Fares::snapshot),
        deployed,
        development_integrations,
    )?;
    let ranking_documents =
        configure_leaderboard_documents(&terminals, &content, &features, &leaderboards, deployed)?;
    // select the origin once rather than trusting forwarded host headers
    let browser_origin = match (development_host, tls.is_some() || deployed) {
        (true, _) => browser_documents::BrowserOrigin::DevelopmentHttps,
        (false, true) => browser_documents::BrowserOrigin::PublicHttps,
        (false, false) => browser_documents::BrowserOrigin::PublicHttp,
    };
    let (assets, browser) =
        configure_browser(browser_origin, home, ranking_documents, deployment.as_ref()).await?;
    // select exactly one mail authority before reading capability credentials
    let profile = if deployed {
        ticket_email::Profile::Production {
            scheduler: scheduler_lane_requested,
        }
    } else if development_ticket_email {
        ticket_email::Profile::Development
    } else if tls.is_some()
        && production_http
        && env::var("FERRY_LOCAL_ENABLE_TICKET_EMAIL_FIXTURE").as_deref() == Ok("1")
    {
        ticket_email::Profile::Fixture
    } else {
        ticket_email::Profile::Disabled
    };
    let mail_parser = ticket_pdf::Parser::configure("TICKET_EMAIL_PDF_URL", deployed)?;
    let ticket_pdf_upload = ticket_pdf::Upload::configure(
        deployed,
        profile == ticket_email::Profile::Fixture,
        mail_parser.as_ref(),
        database.as_ref(),
    )?;
    let ticket_email =
        ticket_email::Runtime::configure(database.as_ref(), profile, mail_parser).await?;
    // an enabled dev service must have durable ownership and an authenticated account route
    if development_ticket_email
        && (accounts.is_none()
            || feature_auth.is_none()
            || !ticket_email
                .as_ref()
                .is_some_and(|runtime| runtime.development_worker()))
    {
        return Err(io::Error::other(
            "development ticket email requires durable scheduler custody",
        ));
    }
    // mailbox deletion uses the same admitted identity and physical transaction as wallet deletion
    if let Some(runtime) = ticket_email.as_ref()
        && let (Some(accounts), Some(auth)) = (&accounts, &feature_auth)
        && !accounts.install_ticket_email_deletion(Arc::clone(runtime), auth.clone())
    {
        return Err(io::Error::other("duplicate mail deletion owner"));
    }
    let notification_project =
        push_runtime::Runtime::configured_registration_project(push.as_deref(), development_host);
    let notifications = database
        .as_ref()
        .filter(|_| {
            deployed
                || (development_host && feature_auth.is_some())
                || (production_http && admin.is_some() && push.is_some())
        })
        .map(|database| {
            notification_sql::Database::new(
                database,
                feature_auth
                    .as_ref()
                    .map(feature_auth::FeatureAuth::revocation_secret),
                notification_project.as_deref(),
            )
        });
    let state = Arc::new(State {
        started: Instant::now(),
        deployed,
        live_camera_development_auth,
        development_host,
        production_http,
        readiness: ReadinessCoordinator::new(),
        database,
        revenuecat,
        paid_places,
        fares,
        weather: nws_http::Weather::configure(deployed, development_host)?,
        feature_auth,
        accounts,
        account_email_resend: account_email_verification::Cooldown::default(),
        ticket,
        ticket_email,
        ticket_pdf_upload,
        foreground,
        development_alert,
        camera_crop,
        admin,
        push,
        notifications,
        ads,
        ad_reports,
        native,
        ota_release_index,
        features,
        leaderboards,
        content,
        accepting_effects: AtomicBool::new(true),
        probes: std::sync::Mutex::new(JoinSet::new()),
        security: HttpSecurityPolicy::default(),
        limits: configure_api_limits(deployed),
        static_limits: static_delivery::StaticLimits::new(),
        assets,
        browser,
        bulletin_publication: Arc::new(bulletin_publication::BulletinPublication::new()),
        wsf_request_refresh: wsf_refresh_http::Refresh::default(),
        camera_line,
        telemetry,
        terminals,
    });
    // production reaches this point only after the seed and renderer owners start
    if state.database.is_some() {
        state.readiness.mark_initialized();
    }
    let listener = TcpListener::bind(address).await?;
    let scheduler = if let Some(config) = scheduler_config {
        let database = state.database.as_ref().expect("production PostgreSQL");
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        let covered = config.covered_jobs();
        let actor = state
            .terminals
            .as_ref()
            .ok_or_else(|| io::Error::other("scheduler terminal actor unavailable"))?;
        let wsdot_key = env::var("WSDOT_API_KEY")
            .map_err(|_| io::Error::other("scheduler requires WSDOT_API_KEY"))?;
        let line_cache = state
            .camera_line
            .as_deref()
            .and_then(camera_line_read::CameraLineRead::detector_cache)
            .ok_or_else(|| io::Error::other("scheduler camera cache unavailable"))?;
        let classical_camera = camera_line_runtime::Runtime::production(line_cache, roots.clone())?;
        let ticket_email_worker = state
            .ticket_email
            .as_ref()
            .filter(|runtime| runtime.worker_enabled())
            .map(|runtime| {
                let auth = state.feature_auth.as_ref().ok_or_else(|| {
                    io::Error::other("ticket email identity capability unavailable")
                })?;
                Ok::<_, io::Error>((Arc::clone(runtime), auth.clone()))
            })
            .transpose()?;
        let handle = live_scheduler::launch(
            database,
            roots,
            config,
            Arc::clone(actor),
            wsdot_key,
            state.fares.as_ref().map(|fares| Arc::clone(&fares.effects)),
            state.accounts.clone(),
            classical_camera,
            Arc::clone(state.push.as_ref().expect("production push policy")),
            Arc::clone(&state.bulletin_publication),
            ticket_email_worker,
        )
        .map_err(|_| io::Error::other("covered production scheduler startup failed"))?;
        if !state
            .wsf_request_refresh
            .install(handle.operation_requests())
        {
            handle.stop_admission();
            let _ = handle.shutdown().await;
            return Err(io::Error::other("duplicate public WSF refresh owner"));
        }
        // the owner admin router never initiates a job outside scheduler custody
        if let Some(admin) = &state.admin
            && !admin.install_operation_requests(handle.operation_requests())
        {
            handle.stop_admission();
            let _ = handle.shutdown().await;
            return Err(io::Error::other("duplicate scheduler operation owner"));
        }
        eprintln!(
            "covered scheduler requested: {} ({:?})",
            covered.join(","),
            handle.snapshot().phase
        );
        Some(handle)
    } else if notification_flow_fixture {
        let database = state.database.as_ref()
            .ok_or_else(|| io::Error::other("notification flow requires a marked database"))?;
        let push = state.push.as_ref()
            .filter(|push| push.registration_project() == Some("ferry-fixture"))
            .ok_or_else(|| io::Error::other("notification flow requires the fixture firebase project"))?;
        let actor = state.terminals.as_ref()
            .ok_or_else(|| io::Error::other("notification flow requires the local terminal actor"))?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_FIREBASE_FIXTURE_CA",
        )?;
        Some(live_scheduler::launch_notification_flow_fixture(
            database, endpoint, roots, Arc::clone(push), Arc::clone(actor),
            Arc::clone(&state.bulletin_publication),
        ).await.map_err(|_| io::Error::other("notification flow scheduler startup failed"))?)
    } else if development_scheduler {
        let database = state
            .database
            .as_ref()
            .ok_or_else(|| io::Error::other("development scheduler requires PostgreSQL"))?;
        let actor = state
            .terminals
            .as_ref()
            .ok_or_else(|| io::Error::other("development scheduler requires the WSF seed"))?;
        let wsdot_key = env::var("WSDOT_API_KEY")
            .map_err(|_| io::Error::other("development scheduler requires WSDOT_API_KEY"))?;
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid development provider certificate roots"))?;
        // attach the loopback detector only when the development line cache is enabled
        let classical_camera = state
            .camera_line
            .as_deref()
            .and_then(camera_line_read::CameraLineRead::detector_cache)
            .map(|cache| camera_line_runtime::Runtime::development(cache, roots.clone()))
            .transpose()?;
        // attach mail only to the signed development owner constructed above
        let mail = state
            .ticket_email
            .as_ref()
            .zip(state.feature_auth.as_ref())
            .filter(|(runtime, _)| runtime.development_worker())
            .map(|(runtime, auth)| (Arc::clone(runtime), auth.clone()));
        let handle = live_scheduler::launch_development(
            database,
            roots,
            Arc::clone(actor),
            wsdot_key,
            classical_camera,
            Arc::clone(&state.bulletin_publication),
            mail,
        )
        .await
        .map_err(|_| io::Error::other("development scheduler startup failed"))?;
        // mail will reply with a temporary failure until this scheduler becomes active
        if let Some(mail) = state
            .ticket_email
            .as_ref()
            .filter(|runtime| runtime.development_worker())
            && !mail.install_development_owner(handle.mail_admission())
        {
            return Err(io::Error::other(
                "duplicate development mail admission owner",
            ));
        }
        // dev admin may request only operations allowed by the development scheduler
        if development_admin
            && let Some(admin) = &state.admin
            && !admin.install_operation_requests(handle.operation_requests())
        {
            handle.stop_admission();
            let _ = handle.shutdown().await;
            return Err(io::Error::other("duplicate scheduler operation owner"));
        }
        eprintln!(
            "development scheduler requested: {}",
            live_scheduler::DEVELOPMENT_JOBS.join(",")
        );
        Some(handle)
    } else {
        None
    };
    // start paid-capable shadow work only after the marked development scheduler owns its actor
    if camera_shadow_trial_requested {
        let camera = state
            .camera_crop
            .as_ref()
            .ok_or_else(|| io::Error::other("camera AI trial owner is unavailable"))?;
        if let Err(error) = camera.start_trial().await {
            camera.close().await;
            if let Some(scheduler) = scheduler {
                scheduler.stop_admission();
                let _ = scheduler.shutdown().await;
            }
            return Err(error);
        }
    }
    println!("listening {}", listener.local_addr()?);
    let slots = Arc::new(Semaphore::new(64));
    let shutdown = shutdown_signal(&mut interrupt, &mut terminate);
    tokio::pin!(shutdown);
    let (draining, notification) = watch::channel(false);
    let mut connections = JoinSet::new();
    // stop admission before draining the bounded connection set
    let stopped = loop {
        // reap connections before admitting another socket
        while connections.try_join_next().is_some() {}
        let accepted = std::pin::pin!(listener.accept());
        let (socket, peer) = match select(shutdown.as_mut(), accepted).await {
            Either::Left((result, _)) => break result,
            Either::Right((Ok(socket), _)) => socket,
            Either::Right((Err(error), _)) => break Err(error),
        };
        // reject overflow before allocating a protocol task
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            continue;
        };
        let state = Arc::clone(&state);
        let tls = tls.clone();
        let mut drain = notification.clone();
        connections.spawn(async move {
            let _slot = slot;
            // a socket without a completed handshake owns no admitted HTTP work
            if let Some(acceptor) = tls {
                let socket = {
                    let handshake =
                        std::pin::pin!(timeout(Duration::from_secs(5), acceptor.accept(socket)));
                    // discard unfinished handshakes immediately on drain
                    match select(std::pin::pin!(drain.changed()), handshake).await {
                        Either::Right((Ok(Ok(socket)), _)) => Some(socket),
                        _ => None,
                    }
                };
                // only a completed TLS handshake enters the HTTP parser
                if let Some(socket) = socket {
                    serve_connection(socket, peer, true, state, drain).await;
                }
            } else {
                serve_connection(socket, peer, false, state, drain).await;
            }
        });
    };
    drop(listener);
    state.accepting_effects.store(false, Ordering::Release);
    state.readiness.mark_draining();
    // close scheduler admission before waiting for HTTP transfers
    if let Some(scheduler) = &scheduler {
        scheduler.stop_admission();
    }
    draining.send_replace(true);
    // cancel manual provider work before waiting for connections or tearing down departure sources
    if let Some(camera) = &state.camera_crop {
        camera.close().await;
    }
    // let admitted HTTP work settle before retiring its database owner
    if timeout(HTTP_DRAIN, async {
        // reap every connection until the shared deadline
        while connections.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        connections.shutdown().await;
    }
    // settle independent owners concurrently so their deadlines do not stack
    let (terminal_result, browser_result) = futures_util::future::join(
        async {
            match &state.terminals {
                Some(terminals) => terminals.close().await,
                None => Ok(()),
            }
        },
        async {
            match &state.browser {
                Some(browser) => browser.close().await,
                None => Ok(()),
            }
        },
    )
    .await;
    let scheduler_result = match scheduler {
        Some(scheduler) => scheduler
            .shutdown()
            .await
            .map(|_| ())
            .map_err(|_| io::Error::other("covered scheduler shutdown failed")),
        None => Ok(()),
    };
    // this separate model actor holds no provider or database capability
    if let Some(alert) = &state.development_alert {
        alert.close().await;
    }
    state.close_database().await;
    // diagnostics never override the shutdown result
    if let Some(telemetry) = &state.telemetry {
        let _ = telemetry.finish(io::stderr().lock());
    }
    stopped
        .and(terminal_result)
        .and(browser_result)
        .and(scheduler_result)
}

/// accept an explicit opt-in only on the local development HTTPS profile
fn development_opt_in(name: &str, development_host: bool) -> io::Result<bool> {
    match env::var(name) {
        Ok(value) if value == "1" && development_host => Ok(true),
        Err(env::VarError::NotPresent) => Ok(false),
        _ => Err(io::Error::other(format!(
            "{name} requires the local development HTTPS origin and an exact opt-in"
        ))),
    }
}

/// Bind a configured live Routes key or a marked loopback provider fixture.
async fn configure_sailing_recommendations(
    database: Option<&postgres::ReadinessDatabase>,
    terminals: Option<&Arc<terminal_actor::TerminalActor>>,
    live_providers: bool,
) -> io::Result<Option<sailing_recommendations_runtime::Runtime>> {
    // do not infer live provider permissions from any fixture setting
    let selected = if live_providers {
        // do not borrow credentials or initiate provider work on a disabled route
        if env::var("GOOGLE_ROUTES_ENABLED").as_deref() != Ok("true") {
            return Ok(None);
        }
        let Some(key) = env::var("GOOGLE_ROUTES_API_KEY")
            .ok()
            .filter(|key| !key.is_empty())
        else {
            return Ok(None);
        };
        let roots = production_http::load_system_roots()
            .map_err(|_| io::Error::other("invalid production provider certificate roots"))?;
        (google_routes_https::Transport::production(roots), key)
    } else {
        // fixture parameters never grant production routing capability
        match env::var("FERRY_LOCAL_ENABLE_PAID_ROUTES_FIXTURE").as_deref() {
            Err(env::VarError::NotPresent) => return Ok(None),
            Ok("1") => {}
            _ => {
                return Err(io::Error::other(
                    "invalid local Routes fixture configuration",
                ));
            }
        }
        database
            .ok_or_else(|| io::Error::other("local Routes fixture requires PostgreSQL"))?
            .verify_fixture()
            .await?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_CA",
        )?;
        (
            google_routes_https::Transport::fixture(endpoint, roots),
            "disposable-routes-fixture".to_owned(),
        )
    };
    let (transport, key) = selected;
    let (Some(database), Some(terminals)) = (database, terminals) else {
        return Err(io::Error::other(
            "routing requires the durable database and WSF cache",
        ));
    };
    let transport = transport.map_err(|_| io::Error::other("invalid Google Routes transport"))?;
    sailing_recommendations_runtime::Runtime::new(database, Arc::clone(terminals), transport, key)
        .map(Some)
}

/// Prove that the full provider path stays fenced to the caller's disposable database.
async fn verify_disposable_google_routes_transport() -> io::Result<()> {
    use ferry_application::api::{
        google_routes_provider::{
            GoogleRouteDestination, GoogleRouteRequest, GoogleRouteResult, get_google_route,
        },
        sailing_recommendations::{RecommendationOrigin, TravelMode},
    };
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_CA",
    )?;
    let transport = google_routes_https::Transport::fixture(endpoint, roots.clone())
        .map_err(|_| io::Error::other("invalid Google Routes fixture transport"))?;
    let mut usage = google_places_https::AccountedPlaces::new(endpoint, roots, &database)
        .map_err(|_| io::Error::other("invalid Google Routes fixture accounting"))?;
    let request = GoogleRouteRequest {
        mode: TravelMode::Drive,
        origin: RecommendationOrigin::Coordinates {
            latitude: 47.7,
            longitude: -122.3,
        },
    };
    let outcome = get_google_route(
        &mut google_routes_https::Effects {
            transport: &transport,
            usage: &mut usage,
        },
        "disposable-routes-fixture",
        &request,
        GoogleRouteDestination {
            latitude: 47.8,
            longitude: -122.4,
        },
    )
    .await;
    usage.close().await;
    database.close().await;
    if matches!(outcome, Ok(GoogleRouteResult::Completed(result)) if
        result.traffic_aware && result.duration_seconds == 601.0 && result.static_duration_seconds == Some(540.0))
    {
        return Ok(());
    }
    Err(io::Error::other(
        "disposable Google Routes projection mismatch",
    ))
}

struct RevenueCatFixture {
    endpoint: SocketAddr,
    roots: rustls::RootCertStore,
    project: String,
    key: String,
}

/// admit synthetic RevenueCat processing only on a signed loopback TLS fixture
async fn configure_revenuecat_fixture(
    database: Option<&postgres::ReadinessDatabase>,
    trusted_local_tls: bool,
) -> io::Result<Option<RevenueCatFixture>> {
    match env::var("FERRY_LOCAL_ENABLE_REVENUECAT_PRODUCTION_FIXTURE") {
        Err(env::VarError::NotPresent) => return Ok(None),
        Ok(flag)
            if flag == "1"
                && trusted_local_tls
                && env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() == Ok("1")
                && env::var_os("FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE").is_none() => {}
        _ => {
            return Err(io::Error::other(
                "RevenueCat production fixture requires local TLS and isolated signed auth",
            ));
        }
    }
    database
        .ok_or_else(|| io::Error::other("RevenueCat fixture database missing"))?
        .verify_fixture()
        .await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_REVENUECAT_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_REVENUECAT_FIXTURE_CA",
    )?;
    let project = env::var("FERRY_LOCAL_REVENUECAT_FIXTURE_PROJECT")
        .map_err(|_| io::Error::other("RevenueCat fixture project missing"))?;
    let key = env::var("FERRY_LOCAL_REVENUECAT_FIXTURE_KEY")
        .map_err(|_| io::Error::other("RevenueCat fixture key missing"))?;
    Ok(Some(RevenueCatFixture {
        endpoint,
        roots,
        project,
        key,
    }))
}

/// configure official fare queries independently of scheduled cache warming
async fn configure_fares(
    database: Option<&postgres::ReadinessDatabase>,
    deployed: bool,
    development_host: bool,
) -> io::Result<Option<fare_http::Fares>> {
    use fare_http::Configuration;
    use ferry_application::jobs::wsf_json_provider::WsfJsonTimeout;

    let configuration = Configuration::select(
        deployed,
        development_host,
        env::var_os(fare_http::DEVELOPMENT_ENABLE).as_deref(),
        env::var_os(fare_http::FIXTURE_ENABLE).as_deref(),
    )?;
    // a disabled owner must never require or open a database
    if configuration == Configuration::Disabled {
        return Ok(None);
    }
    let database = database.ok_or_else(|| io::Error::other("fare database missing"))?;
    // live dev fare reads may write only to the marked development cache
    if configuration == Configuration::Development {
        database.verify_development_database().await?;
    }
    let provider = if configuration != Configuration::Fixture {
        // a missing credential leaves retained fare data readable without upstream requests
        if let Some(key) = env::var("WSDOT_API_KEY")
            .ok()
            .filter(|key| !key.is_empty() && key.len() <= 4096)
        {
            let roots = production_http::load_system_roots()
                .map_err(|_| io::Error::other("invalid WSF provider certificate roots"))?;
            let transport = wsf_https::Transport::production(roots)
                .map_err(|_| io::Error::other("invalid WSF fare transport"))?;
            let timeout = match env::var("WSF_TIMEOUT_MS") {
                Ok(value) => value.trim().parse::<f64>().unwrap_or(f64::NAN),
                Err(_) => 10_000.0,
            };
            Some((transport, key, WsfJsonTimeout::from_number(timeout)))
        } else if configuration == Configuration::Development {
            return Err(io::Error::other(
                "live development fares require WSDOT_API_KEY",
            ));
        } else {
            None
        }
    } else {
        // use synthetic credentials only with a marked isolated datastore
        database.verify_fixture().await?;
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_WSF_FARE_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_WSF_FARE_FIXTURE_CA",
        )?;
        let transport = wsf_https::Transport::local(endpoint, roots)
            .map_err(|_| io::Error::other("invalid isolated WSF fare transport"))?;
        Some((
            transport,
            "fixture fare + key".to_owned(),
            WsfJsonTimeout::from_number(1500.0),
        ))
    };
    // pin only the isolated fixture to the audit clock
    let clock = if configuration == Configuration::Fixture {
        fare_http::Clock::fixture()?
    } else {
        fare_http::Clock::System
    };
    fare_http::Fares::new(database, provider, clock).map(Some)
}

/// Hydrate the exact bundled terminals and dock owner only when locally configured.
async fn configure_terminal_seed(
    database: Option<&postgres::ReadinessDatabase>,
    deployed: bool,
) -> io::Result<Option<Arc<terminal_actor::TerminalActor>>> {
    let history_enabled = match env::var("FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE") {
        Err(env::VarError::NotPresent) => deployed,
        Ok(flag) if flag == "1" => true,
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE must be 1 or unset",
            ));
        }
    };
    let enabled = match env::var("FERRY_LOCAL_ENABLE_WSF_SEED") {
        Err(env::VarError::NotPresent) => deployed,
        Ok(value) if value == "1" => true,
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_ENABLE_WSF_SEED must be 1 or unset",
            ));
        }
    };
    // never build historical query owners without the terminal catalog they resolve against
    if !enabled {
        return if history_enabled {
            Err(io::Error::other(
                "local schedule history requires FERRY_LOCAL_ENABLE_WSF_SEED",
            ))
        } else {
            Ok(None)
        };
    }
    let database = database.ok_or_else(|| io::Error::other("the WSF seed requires PostgreSQL"))?;
    let history = history_enabled.then(|| historical_schedule_sql::Database::new(database));
    terminal_actor::TerminalActor::start(
        terminal_dock_sql::Database::new(database),
        wsf_bulletin_sql::Database::new(database),
        wsf_schedule_sql::Database::new(database),
        wsf_short_sql::Database::new(database),
        history,
        deployed,
    )
    .await
    .map(Arc::new)
    .map(Some)
}

/// Enable Home only with real public sources and the legacy measurement-disabled ad decision.
#[expect(
    clippy::too_many_arguments,
    reason = "each public source has independent authority"
)]
fn configure_home(
    terminals: &Option<Arc<terminal_actor::TerminalActor>>,
    content: &Option<Arc<content_sql::Database>>,
    features: &Option<Arc<feature_sql::Database>>,
    ads: Option<&public_ads_sql::Database>,
    camera_line: Option<Arc<camera_line_read::CameraLineRead>>,
    fare_snapshots: Option<fare_http::Snapshot>,
    deployed: bool,
    development_integrations: bool,
) -> io::Result<Option<browser_documents::HomeStores>> {
    let no_ads = match env::var("FERRY_LOCAL_SSR_HOME_NO_ADS") {
        Err(env::VarError::NotPresent) => false,
        Ok(flag) if flag == "1" => true,
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_SSR_HOME_NO_ADS must be 1 or unset",
            ));
        }
    };
    // preserve explicit no-ads SSR and admit configured dev ads only in the integrations lane
    if deployed || development_integrations || no_ads {
        match (terminals, content, features) {
            (Some(terminals), Some(content), Some(features)) => {
                Ok(Some(browser_documents::HomeStores::new(
                    Arc::clone(terminals),
                    Arc::clone(content),
                    Arc::clone(features),
                    if deployed || (development_integrations && !no_ads) {
                        ads.cloned()
                    } else {
                        None
                    },
                    camera_line,
                    fare_snapshots,
                )))
            }
            _ => Err(io::Error::other(
                "Home SSR requires all public data adapters",
            )),
        }
    } else {
        Ok(None)
    }
}

/// Enable leaderboard documents only when the cache, consent, content and ranking stores exist.
fn configure_leaderboard_documents(
    terminals: &Option<Arc<terminal_actor::TerminalActor>>,
    content: &Option<Arc<content_sql::Database>>,
    features: &Option<Arc<feature_sql::Database>>,
    rankings: &Option<Arc<public_leaderboard_sql::Database>>,
    deployed: bool,
) -> io::Result<Option<leaderboard_documents::Stores>> {
    let enabled = match env::var("FERRY_LOCAL_SSR_LEADERBOARDS") {
        Err(env::VarError::NotPresent) => deployed,
        Ok(flag) if flag == "1" => true,
        _ => {
            return Err(io::Error::other(
                "FERRY_LOCAL_SSR_LEADERBOARDS must be 1 or unset",
            ));
        }
    };
    // rankings need the same public source and privacy gates in both profiles
    if enabled {
        let (Some(terminals), Some(content), Some(features), Some(rankings)) =
            (terminals, content, features, rankings)
        else {
            return Err(io::Error::other(
                "leaderboard SSR requires all public data adapters",
            ));
        };
        Ok(Some(leaderboard_documents::Stores {
            terminals: Arc::clone(terminals),
            content: Arc::clone(content),
            features: Arc::clone(features),
            rankings: Arc::clone(rankings),
        }))
    } else {
        Ok(None)
    }
}

/// Validate and start the SSR release before its browser routes can be admitted.
async fn configure_browser(
    origin: browser_documents::BrowserOrigin,
    home: Option<browser_documents::HomeStores>,
    leaderboards: Option<leaderboard_documents::Stores>,
    deployment: Option<&deployment_profile::DeploymentProfile>,
) -> io::Result<(
    Option<published_assets::Assets>,
    Option<Arc<browser_documents::Browser>>,
)> {
    use std::path::{Path, PathBuf};
    let asset_root = env::var_os("FERRY_LOCAL_ASSET_ROOT").map(PathBuf::from);
    let (release_root, node) = match deployment {
        Some(profile) => (
            Some(profile.release_root.clone()),
            Some(profile.renderer_node.clone()),
        ),
        None => (
            env::var_os("FERRY_LOCAL_RENDERER_RELEASE_ROOT").map(PathBuf::from),
            env::var_os("FERRY_LOCAL_RENDERER_NODE").map(PathBuf::from),
        ),
    };
    let (root, node) = match (release_root, node) {
        (None, None) if home.is_none() && leaderboards.is_none() => {
            return Ok((
                asset_root
                    .as_deref()
                    .map(published_assets::Assets::open)
                    .transpose()?,
                None,
            ));
        }
        (Some(root), Some(node)) if asset_root.is_none() => (root, node),
        _ => return Err(io::Error::other("invalid local renderer configuration")),
    };
    // launch only one explicitly supplied executable and the matching asset distribution
    if !node.is_absolute() || !std::fs::symlink_metadata(&node).is_ok_and(|meta| meta.is_file()) {
        return Err(io::Error::other("invalid local renderer executable"));
    }
    let release = Arc::new(
        renderer_release::RendererRelease::load(&root)
            .map_err(|_| io::Error::other("invalid local renderer release"))?,
    );
    let binding = release.launch_binding();
    // do not let a version other than this app's compiled inventory reach startup
    if binding.operation_manifest_version
        != ferry_application::contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION
    {
        return Err(io::Error::other("invalid local renderer manifest identity"));
    }
    let cwd = binding
        .process_entry
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("invalid local renderer working directory"))?
        .to_owned();
    // open the client directory through the same retained release identity
    let assets = published_assets::Assets::open(&release.client_assets_root())?;
    let renderer = renderer_actor::RendererActor::start(
        renderer_actor::RendererLaunch::new(
            node,
            binding.process_entry,
            binding.renderer_entry,
            cwd,
            binding.build_identity,
        )
        .with_release(Arc::clone(&release)),
    )
    .await
    .map_err(|_| io::Error::other("local renderer did not become ready"))?;
    let browser = browser_documents::Browser::new(
        release.template().clone(),
        release.markers().into_owned(),
        deployment.map_or_else(
            || browser_documents::EditorialRelease {
                version: release.binding().build_identity(),
                published_at: None,
            },
            |profile| browser_documents::EditorialRelease {
                version: profile.editorial.version.clone(),
                published_at: profile.editorial.published_at.clone(),
            },
        ),
        renderer,
        origin,
        home,
        leaderboards,
    );
    Ok((Some(assets), Some(browser)))
}

/// Read the existing nonpaid limit overrides only at production startup.
fn configure_api_limits(deployed: bool) -> OrdinaryApiRateLimits {
    // isolated smoke and benchmark profiles keep fixed source defaults
    if !deployed {
        return OrdinaryApiRateLimits::default();
    }
    let ad_measurement = env::var("API_AD_MEASUREMENT_LIMIT").ok();
    let anonymous_read = env::var("API_ANONYMOUS_READ_LIMIT").ok();
    let sensitive_lookup = env::var("API_SENSITIVE_LOOKUP_LIMIT").ok();
    let upstream_refresh = env::var("API_UPSTREAM_REFRESH_LIMIT").ok();
    OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: ad_measurement.as_deref(),
        anonymous_read: anonymous_read.as_deref(),
        sensitive_lookup: sensitive_lookup.as_deref(),
        upstream_refresh: upstream_refresh.as_deref(),
    })
}

/// Verify the live forecast lane against isolated PostgreSQL and TLS fixtures.
async fn verify_disposable_live_scheduler() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_ENVIRONMENT_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_ENVIRONMENT_FIXTURE_CA",
    )?;
    let result = live_scheduler::verify_disposable(endpoint, roots, &database).await;
    database.close().await;
    let evidence = result.map_err(|diagnostic| {
        io::Error::other(format!("disposable environment scheduler: {diagnostic:?}"))
    })?;
    // both operation rows must settle before idle loss closes the lane
    if evidence.phase != live_scheduler::LiveSchedulerPhase::Lost
        || evidence.completed_operations != 2
    {
        return Err(io::Error::other(
            "disposable scheduler lost-owner evidence missing",
        ));
    }
    Ok(())
}

/// Exercise only fixture mail custody under the real advisory-lock scheduler.
async fn verify_disposable_ticket_email_scheduler(
    database: &postgres::ReadinessDatabase,
) -> io::Result<()> {
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_TICKET_EMAIL_AUTH0_ENDPOINT",
        "FERRY_LOCAL_TICKET_EMAIL_AUTH0_CA",
    )?;
    let auth = feature_auth::FeatureAuth::new(endpoint, roots.clone())
        .map_err(|_| io::Error::other("invalid disposable mail identity provider"))?;
    let parser = ticket_pdf::Parser::configure("TICKET_EMAIL_PDF_URL", false)?;
    let mail = ticket_email::Runtime::configure(
        Some(database),
        ticket_email::Profile::Fixture,
        parser,
    )
    .await?
    .ok_or_else(|| io::Error::other("disposable mail custody is disabled"))?;
    let result = live_scheduler::verify_disposable_mail_owner(
        database,
        endpoint,
        roots,
        Arc::clone(&mail),
        auth,
    )
    .await;
    mail.close().await;
    result.map_err(|error| io::Error::other(format!("disposable mail ownership: {error:?}")))
}

/// Verify physical lock ownership separately from web or scheduler admission.
async fn verify_disposable_owner_lock() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let key = owner_lock::OwnerLockKey::new(i32::from_be_bytes(*b"FFYI"), 1)
        .map_err(|_| io::Error::other("invalid disposable owner lock key"))?;
    let result = owner_lock::verify_disposable(&database, key).await;
    database.close().await;
    result.map_err(|_| io::Error::other("disposable owner lock verification failed"))
}

/// Test operation lease acquisition and stale-writer fencing in a marked database.
async fn verify_disposable_operation_leases() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let key = owner_lock::OwnerLockKey::new(i32::from_be_bytes(*b"FFYI"), 1)
        .map_err(|_| io::Error::other("invalid disposable owner lock key"))?;
    let result = owner_lock::with_disposable_ownership(&database, key, |ownership| {
        operation_lease_sql::verify_disposable(&database, ownership)
    })
    .map_err(|_| io::Error::other("disposable operation lease owner not confirmed"));
    database.close().await;
    result?.map_err(|diagnostic| {
        io::Error::other(format!("disposable operation lease: {diagnostic:?}"))
    })
}

/// Compose physical scheduler ownership, lease fencing, provider I/O, and durable tide writes.
async fn verify_disposable_scheduler_runtime() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA",
    )?;
    let result = scheduler_runtime::verify_disposable(endpoint, roots, &database);
    database.close().await;
    match result {
        Ok(evidence)
            if evidence.completed_jobs == 1
                && evidence.duplicate_suppressed == 1
                && evidence.owner_loss_suppressed == 1
                && evidence.lease_fence_suppressed == 1 =>
        {
            Ok(())
        }
        Ok(_) => Err(io::Error::other(
            "disposable scheduler runtime evidence did not match",
        )),
        Err(diagnostic) => Err(io::Error::other(format!(
            "disposable scheduler runtime: {diagnostic:?}"
        ))),
    }
}

/// Check only synthetic identity and standalone watermark effects in the disposable fixture.
async fn verify_disposable_revocation() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = revocation_sql::verify_disposable(&database).await;
    database.close().await;
    result.map_err(|_| io::Error::other("disposable token revocation verification failed"))
}

/// Exercise the exact prepared leaderboard statements against their marked schema.
async fn verify_disposable_public_leaderboard() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = public_leaderboard_sql::verify_disposable(&database).await;
    database.close().await;
    result.map_err(|_| io::Error::other("disposable public leaderboard verification failed"))
}

/// Verify durable webhook ingestion against a marked local database without opening HTTP.
async fn verify_disposable_revenuecat_inbox() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = revenuecat_inbox_sql::verify_disposable(&database)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!("disposable RevenueCat inbox: {diagnostic:?}"))
        });
    // after the adapter checks, verify the actual byte-to-acknowledgement chain
    let result = match result {
        Ok(()) => revenuecat_wire_fixture::verify(&database).await,
        error => error,
    };
    database.close().await;
    result
}

/// Prove one canceled query without enabling application routes or scheduler admission.
async fn verify_disposable_pg_cancel() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let ca = env::var_os("FERRY_LOCAL_PG_CA").map(std::path::PathBuf::from);
    let database = postgres::ReadinessDatabase::local(&dsn, ca.as_deref(), false)?;
    database.verify_fixture().await?;
    let result = postgres::verify_cancellation(&database).await;
    database.close().await;
    result
}

/// Verify the physical SQL history port before using it from the cache actor.
async fn verify_disposable_historical_schedule() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = historical_schedule_sql::verify_disposable(&database).await;
    database.close().await;
    result
}

/// Verify the typed WSF physical port without starting a job or opening an external connection.
async fn verify_disposable_wsf_transport() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_WSF_FIXTURE_CA",
    )?;
    wsf_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| io::Error::other(format!("disposable WSF transport: {diagnostic:?}")))
}

/// Observe the actual weather normalization only through the pinned local TLS fixture.
async fn verify_disposable_weather_transport() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_OPEN_METEO_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_OPEN_METEO_FIXTURE_CA",
    )?;
    open_meteo_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!("disposable weather transport: {diagnostic:?}"))
        })
}

/// Verify typed forecast batch persistence against the owning disposable schema.
async fn verify_disposable_weather_store() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = weather_forecast_sql::verify_disposable(&database).await;
    database.close().await;
    result.map_err(|diagnostic| {
        io::Error::other(format!("disposable weather forecast: {diagnostic:?}"))
    })
}

/// Connect the typed weather refresh to verified loopback HTTPS and PostgreSQL.
async fn verify_disposable_weather_job() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_OPEN_METEO_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_OPEN_METEO_FIXTURE_CA",
    )?;
    let result = weather_forecast_job_fixture::verify(endpoint, roots, &database).await;
    database.close().await;
    result.map_err(|_| io::Error::other("disposable weather forecast job verification failed"))
}

/// Connect the exact NOAA prediction projection to its verified local HTTPS fixture.
async fn verify_disposable_tide_transport() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA",
    )?;
    noaa_tide_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!("disposable tide transport: {diagnostic:?}"))
        })
}

/// Exercise local tide rows and upsert semantics without opening a provider or running jobs.
async fn verify_disposable_tide_store() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = tide_forecast_sql::verify_disposable(&database).await;
    database.close().await;
    result
        .map_err(|diagnostic| io::Error::other(format!("disposable tide forecast: {diagnostic:?}")))
}

/// Exercise station fan-out and the original refresh TTL without registering a scheduler.
async fn verify_disposable_tide_job() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA",
    )?;
    let result = noaa_tide_job_fixture::verify(endpoint, roots, &database).await;
    database.close().await;
    result.map_err(|_| io::Error::other("disposable NOAA tide job verification failed"))
}

/// Validate the exact Google Places POST independently of HTTP route admission.
async fn verify_disposable_google_places_transport() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA",
    )?;
    google_places_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!(
                "disposable Google Places transport: {diagnostic:?}"
            ))
        })
}

/// Exercise monthly Google usage accounting without sending any provider query.
async fn verify_disposable_google_usage() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let result = google_usage_sql::verify_disposable(&database).await;
    database.close().await;
    result
        .map_err(|diagnostic| io::Error::other(format!("disposable Google usage: {diagnostic:?}")))
}

/// Close the verified Postgres and TLS fixture boundaries together after settlement.
async fn verify_disposable_accounted_places() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA",
    )?;
    let result = google_places_https::verify_accounted_fixture(endpoint, roots, &database).await;
    database.close().await;
    result.map_err(|diagnostic| {
        io::Error::other(format!("disposable accounted Places: {diagnostic:?}"))
    })
}

/// Exercise the scheduled notification sources only against marked SQL and pinned loopback Firebase.
async fn verify_disposable_wsf_notifications() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_FIREBASE_FIXTURE_CA",
    )?;
    let push = push_runtime::Runtime::fixture(&database, roots, endpoint).await?;
    let (wsf_endpoint, wsf_roots) = configure_provider_fixture(
        "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_WSF_FIXTURE_CA",
    )?;
    let owner_loss = env::var("FERRY_LOCAL_WSF_FIXTURE_OWNER_LOSS").as_deref() == Ok("true");
    let result = live_scheduler::verify_disposable_wsf_notifications(
        &database, wsf_endpoint, wsf_roots, Arc::clone(&push), owner_loss,
    ).await;
    // verify durable recovery only after scheduler and provider custody have drained
    let result = match result {
        Ok(()) => notification_delivery::verify_disposable(&database, &push)
            .await
            .map_err(|error| io::Error::other(format!("disposable WSF delivery SQL: {error:?}"))),
        Err(error) => Err(io::Error::other(format!("disposable WSF notification: {error:?}"))),
    };
    push.close().await;
    database.close().await;
    result
}

/// Exercise the synthetic discovery, key selection and claim boundary without admitting HTTP auth.
async fn verify_disposable_auth0_fixture() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA",
    )?;
    auth0_fixture_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!("disposable Auth0 transport: {diagnostic:?}"))
        })
}

/// Exercise application authorization only with the isolated issuer and revocation fixture.
async fn verify_disposable_auth_guard() -> io::Result<()> {
    let dsn = env::var("FERRY_LOCAL_DATABASE_URL")
        .map_err(|_| io::Error::other("missing disposable database configuration"))?;
    let database = postgres::ReadinessDatabase::local(&dsn, None, false)?;
    database.verify_fixture().await?;
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA",
    )?;
    let result = auth_guard_fixture::verify(endpoint, roots, &database).await;
    database.close().await;
    result
}

/// Verify one bounded composite camera request against the fixed verified TLS fixture.
async fn verify_disposable_openai_camera_transport() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_OPENAI_CAMERA_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_OPENAI_CAMERA_FIXTURE_CA",
    )?;
    openai_camera_https::verify_fixture(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!(
                "disposable OpenAI camera transport: {diagnostic:?}"
            ))
        })
}

/// Exercise the signed fixture S3 index and typed OTA manifest owner without ambient AWS access.
async fn verify_disposable_ota_release_index() -> io::Result<()> {
    let (endpoint, roots) = configure_provider_fixture(
        "FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT",
        "FERRY_LOCAL_OTA_S3_FIXTURE_CA",
    )?;
    ota_release_index::verify_disposable_ota_release_index(endpoint, roots)
        .await
        .map_err(|diagnostic| {
            io::Error::other(format!("disposable OTA release index: {diagnostic:?}"))
        })
}

/// Enable OTA index reads only when both disposable S3 fixture settings are present.
fn configure_ota_release_index_fixture()
-> io::Result<Option<ota_release_index::OtaReleaseIndexAdapter>> {
    let endpoint = env::var_os("FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT");
    let ca = env::var_os("FERRY_LOCAL_OTA_S3_FIXTURE_CA");
    match (endpoint, ca) {
        (None, None) => Ok(None),
        (Some(_), Some(_)) => {
            let (endpoint, roots) = configure_provider_fixture(
                "FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_OTA_S3_FIXTURE_CA",
            )?;
            ota_release_index::OtaReleaseIndexAdapter::fixture(endpoint, roots)
                .map(Some)
                .map_err(|_| io::Error::other("invalid local OTA S3 fixture"))
        }
        _ => Err(io::Error::other(
            "local OTA S3 fixture requires endpoint and CA together",
        )),
    }
}

/// Load only the named numeric fixture destination and its explicit trust roots.
fn configure_provider_fixture(
    endpoint_key: &'static str,
    ca_key: &'static str,
) -> io::Result<(SocketAddr, rustls::RootCertStore)> {
    let invalid = || io::Error::other("invalid disposable provider configuration");
    let endpoint = env::var(endpoint_key)
        .map_err(|_| invalid())?
        .parse::<SocketAddr>()
        .map_err(|_| invalid())?;
    // validate the numeric destination before accessing certificate material
    if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
        return Err(invalid());
    }
    let ca = env::var_os(ca_key).ok_or_else(invalid)?;
    let roots = postgres_tls::load_roots(std::path::Path::new(&ca)).map_err(|_| invalid())?;
    Ok((endpoint, roots))
}

/// Handle both interactive stop and the termination signal used by ECS.
async fn shutdown_signal(interrupt: &mut Signal, terminate: &mut Signal) -> io::Result<()> {
    let interrupt = std::pin::pin!(interrupt.recv());
    let terminate = std::pin::pin!(terminate.recv());
    match select(interrupt, terminate).await {
        Either::Left((Some(()), _)) | Either::Right((Some(()), _)) => Ok(()),
        _ => Err(io::Error::other("termination signal closed")),
    }
}
