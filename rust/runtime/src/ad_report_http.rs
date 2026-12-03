//! Bind immutable shared-report reads to the installed private parser and limiter.

use super::{
    Output,
    admin_ads_sql::{AdminAdsDatabase, DatabaseError, SharedReportSource},
    postgres::ReadinessDatabase,
    request_codec::RequestCodec,
    static_delivery::RequestRate,
};
use ferry_application::{
    api::{
        ad_report_application::{
            AdReportApplicationEffects, AdReportRateLimitOwner, AdReportTaskOwner, AdReportTerminal,
        },
        ad_report_service::AdReportServiceError,
        ad_report_surface::{
            AD_REPORT_RATE_IDENTIFIER, AD_REPORT_RATE_LIMIT, AD_REPORT_RATE_WINDOW_MS,
            AdReportJsonParserFailure, AdReportParsedJsonBody, AdReportRateLimitResult,
            AdReportTokenInput,
        },
    },
    contract::generated_ads::AdCampaignReport,
    http::{
        ad_report_ingress::{
            AdReportIngressDecodedJson, AdReportIngressJsonParser, AdReportJsonInput,
            AdReportPostPreparation, OwnedAdReportPostRoute,
        },
        ad_report_terminal_application::{AdReportWireTerminal, execute_ad_report_post_terminal},
        body_policy::BodyMeta,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, RequestBodyFrame},
        rate_limit::{IpPartition, LimitHit, LimitPolicy, MemoryLimiter, draft8_headers},
    },
};
use serde_json::Value;
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinSet, time::timeout};

const POLICY: LimitPolicy = LimitPolicy {
    identifier: AD_REPORT_RATE_IDENTIFIER,
    environment_variable: "",
    default_limit: AD_REPORT_RATE_LIMIT,
    window_ms: AD_REPORT_RATE_WINDOW_MS,
};
type ReportResult = Result<Option<AdCampaignReport>, AdReportServiceError<DatabaseError>>;

pub(super) struct Reports {
    database: Arc<AdminAdsDatabase>,
    tasks: Mutex<JoinSet<()>>,
    limiter: Mutex<Limiter>,
}

struct Limiter {
    owner: MemoryLimiter<IpPartition>,
    period: u64,
}

impl Reports {
    /// Set up only the report's independent read, receipt and partition owners.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            database: Arc::new(AdminAdsDatabase::new(database)),
            tasks: Mutex::new(JoinSet::new()),
            limiter: Mutex::new(Limiter {
                owner: MemoryLimiter::new(POLICY, None),
                period: 0,
            }),
        }
    }

    /// Drain retained reads before retiring their PostgreSQL pool.
    pub(super) async fn close(&self) {
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("report tasks"));
        if timeout(Duration::from_secs(4), async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.shutdown().await;
        }
        self.database.close().await;
    }

    /// Parse and run only the sealed private document POST.
    pub(super) async fn write<'request>(
        &self,
        mut route: OwnedAdReportPostRoute<'request>,
        metadata: BodyMeta<'request>,
        body: &[u8],
        rate: RequestRate,
        output: &mut Output,
    ) -> Result<bool, super::InvalidOutput> {
        let writable = BodyOutputReadiness::Drained;
        let Some(preparation) = route.prepare_body(metadata, RequestCodec::new) else {
            return Ok(false);
        };
        let request = match preparation {
            Ok(AdReportPostPreparation::Read(reader)) => reader
                .frame(RequestBodyFrame::Data(body))
                .and_then(|reader| reader.end()),
            Ok(AdReportPostPreparation::Complete(request)) => Ok(request),
            Err(error) => Err(error),
        };
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                return error
                    .settle(writable, output)
                    .map(|result| matches!(result, BodyErrorOutput::Written))
                    .map_err(|_| super::InvalidOutput);
            }
        };
        let mut effects = AdReportApplicationEffects::new(
            TaskOwner(self),
            Partition {
                reports: self,
                rate,
            },
        );
        let outcome = execute_ad_report_post_terminal(
            request,
            writable.drained().expect("bounded body drained"),
            &mut Parser,
            &mut effects,
            output,
        )
        .await
        .map_err(|_| super::InvalidOutput)?;
        Ok(matches!(outcome, AdReportWireTerminal::Responded))
    }
}

struct TaskOwner<'a>(&'a Reports);

impl AdReportTaskOwner for TaskOwner<'_> {
    type Source = SharedReportSource;
    type Terminal = Terminal;
    type Receipt = std::pin::Pin<Box<dyn Future<Output = ReportResult> + Send>>;

    /// Retain only the read-only report capability in asynchronous work.
    fn source(&self) -> SharedReportSource {
        SharedReportSource(Arc::clone(&self.0.database))
    }

    /// A terminal carries no token or private aggregate.
    fn terminal(&self) -> Terminal {
        Terminal
    }

    /// Start the bounded pool query under owned task custody.
    fn issue(
        &self,
        operation: impl Future<Output = ReportResult> + Send + 'static,
    ) -> Self::Receipt {
        let (output, receipt) = oneshot::channel();
        let mut tasks = self.0.tasks.lock().expect("report tasks");
        // retire completed task records, without closing active observations
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let _ = output.send(operation.await);
        });
        Box::pin(async move {
            receipt
                .await
                .unwrap_or(Err(AdReportServiceError::Effect(DatabaseError)))
        })
    }
}

struct Terminal;

impl AdReportTerminal<DatabaseError> for Terminal {
    /// Keep source failure independent of tokens and campaign identifiers.
    fn retain_terminal(&mut self, outcome: &ReportResult) {
        if outcome.is_err() {
            eprintln!("shared campaign report unavailable");
        }
    }
}

struct Partition<'a> {
    reports: &'a Reports,
    rate: RequestRate,
}

impl AdReportRateLimitOwner for Partition<'_> {
    /// Count reports only after their independent parser admits the body.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        let hit = self.reports.limiter.lock().map_or(
            LimitHit {
                limit: 0,
                used: 1,
                reset_at_ms: self.rate.now_ms + POLICY.window_ms,
            },
            |mut limiter| {
                let current = self.rate.now_ms / POLICY.window_ms;
                // bounds retained addresses to active and previous minute
                for _ in 0..current.saturating_sub(limiter.period).min(2) {
                    limiter.owner.rotate();
                }
                limiter.period = current;
                limiter.owner.hit(self.rate.partition, self.rate.now_ms)
            },
        );
        let headers = draft8_headers(POLICY, hit, self.rate.now_ms, self.rate.digest);
        AdReportRateLimitResult {
            blocked: headers.retry_after.is_some(),
            rate_limit: headers.rate_limit,
            rate_limit_policy: headers.policy,
            retry_after_seconds: headers.retry_after,
        }
    }
}

struct Parser;

impl AdReportIngressJsonParser for Parser {
    type Decoded<'body> = Decoded;

    /// Read strict JSON without forwarding or retaining the report token outside custody.
    fn decode<'body>(
        &'body mut self,
        input: AdReportJsonInput<'body>,
    ) -> Result<Decoded, AdReportJsonParserFailure> {
        super::request_codec::json_value(input.bytes, Some(input.charset))
            .map(Decoded)
            .ok_or(AdReportJsonParserFailure::InvalidJson)
    }
}

struct Decoded(Value);

impl AdReportIngressDecodedJson for Decoded {
    /// Project only an own top-level token with the installed object/array distinction.
    fn parsed_body(&self) -> AdReportParsedJsonBody<'_> {
        match &self.0 {
            Value::Object(fields) => AdReportParsedJsonBody::ObjectLike {
                token: fields
                    .get("token")
                    .and_then(Value::as_str)
                    .map_or(AdReportTokenInput::Other, AdReportTokenInput::String),
            },
            Value::Array(_) => AdReportParsedJsonBody::ObjectLike {
                token: AdReportTokenInput::Other,
            },
            _ => AdReportParsedJsonBody::Other,
        }
    }
}
