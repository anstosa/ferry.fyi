//! connect the report surface to retained token resolution and limiter owners.

use core::future::Future;

use crate::contract::generated_ads::AdCampaignReport;

use super::{
    ad_report_service::{
        AdReportServiceEffects, AdReportServiceError, AdReportServiceToken, campaign_report_csv,
        get_shared_ad_campaign_report,
    },
    ad_report_surface::{AdReportRateLimitResult, AdReportSurfaceEffects, AdReportTokenInput},
};

type ReportResult<O> = Result<
    Option<AdCampaignReport>,
    AdReportServiceError<<<O as AdReportTaskOwner>::Source as AdReportServiceEffects>::Error>,
>;

/// retain report-resolution completion without receiving the opaque token.
pub trait AdReportTerminal<E>: Send + 'static {
    /// record only the terminal result class after the source settles.
    fn retain_terminal(
        &mut self,
        result: &Result<Option<AdCampaignReport>, AdReportServiceError<E>>,
    );
}

/// runtime custody for one token-private report resolution.
pub trait AdReportTaskOwner: Sync {
    type Source: AdReportServiceEffects + Send + 'static;
    type Terminal: AdReportTerminal<<Self::Source as AdReportServiceEffects>::Error>;
    type Receipt: Future<Output = ReportResult<Self>> + Send;

    /// obtain one held report source without starting any lookup.
    fn source(&self) -> Self::Source;

    /// reserve terminal evidence without exposing the raw token.
    fn terminal(&self) -> Self::Terminal;

    /// admit owned work that survives a dropped HTTP observer.
    fn issue(
        &self,
        operation: impl Future<Output = ReportResult<Self>> + Send + 'static,
    ) -> Self::Receipt;
}

/// consume only the independent ad-report limiter.
pub trait AdReportRateLimitOwner {
    /// return one complete draft-8 limiter observation.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult;
}

/// retain the report task owner beside its independent limiter owner.
pub struct AdReportApplicationEffects<O, L> {
    report: O,
    limiter: L,
}

impl<O, L> AdReportApplicationEffects<O, L> {
    /// join retained report and limiter owners without starting work.
    pub const fn new(report: O, limiter: L) -> Self {
        Self { report, limiter }
    }

    /// return both owners after one bounded application lifetime.
    pub fn into_parts(self) -> (O, L) {
        (self.report, self.limiter)
    }

    /// transfer one token-private lookup into retained runtime custody.
    fn start_report(&self, token: Option<String>) -> O::Receipt
    where
        O: AdReportTaskOwner,
    {
        let mut source = self.report.source();
        let mut terminal = self.report.terminal();
        self.report.issue(async move {
            let service_token = match token.as_deref() {
                Some(token) => AdReportServiceToken::String(token),
                None => AdReportServiceToken::Other,
            };
            let result = get_shared_ad_campaign_report(service_token, &mut source).await;
            terminal.retain_terminal(&result);
            result
        })
    }
}

impl<O, L> AdReportSurfaceEffects for AdReportApplicationEffects<O, L>
where
    O: AdReportTaskOwner,
    L: AdReportRateLimitOwner,
{
    type Error = AdReportServiceError<<O::Source as AdReportServiceEffects>::Error>;
    type Report = AdCampaignReport;

    /// delegate only the report-local limiter observation.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        self.limiter.take_ad_report_rate_limit()
    }

    /// resolve the opaque token through retained source custody.
    fn get_shared_ad_campaign_report<'effect>(
        &'effect mut self,
        token: AdReportTokenInput<'effect>,
    ) -> impl Future<Output = Result<Option<Self::Report>, Self::Error>> + Send + 'effect {
        let token = match token {
            AdReportTokenInput::String(token) => Some(token.to_owned()),
            AdReportTokenInput::Other => None,
        };
        self.start_report(token)
    }

    /// serialize only the already-resolved canonical report.
    fn campaign_report_csv(&mut self, report: &Self::Report) -> Result<String, Self::Error> {
        Ok(campaign_report_csv(report))
    }
}
