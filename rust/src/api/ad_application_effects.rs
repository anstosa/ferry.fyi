//! connect reviewed ad source owners to the exposure and mutation route effects.

use std::future::Future;

use super::{
    ad_exposure_route,
    ad_mutation_route::{self, ForwardedAdMeasurementEvent},
};
use crate::{
    contract::{generated_ads as canonical_ads, generated_supporter as canonical_supporter},
    persistence::{
        ad_exposure_claim::{
            AdAccountingOperation, AdAccountingOutcome, AdAccountingTaskOwner, ClaimEvent,
            start_ad_accounting,
        },
        ad_exposure_issue::{AdExposureIssueError, AdExposureIssueOwner, issue_ad_exposure},
        supporter_runtime_read::{
            SupporterRuntimeRead, SupporterRuntimeReadError, supporter_summary,
        },
    },
};

type SupporterResult<O> = Result<
    canonical_supporter::SupporterSummary,
    SupporterRuntimeReadError<
        <<O as AdSupporterTaskOwner>::Transport as SupporterRuntimeRead>::Error,
    >,
>;
type ExposureResult<O> = Result<
    canonical_ads::AdExposure,
    AdExposureIssueError<<<O as AdExposureTaskOwner>::Source as AdExposureIssueOwner>::Error>,
>;

/// retain a private supporter-read terminal independently from its response observer.
pub trait AdSupporterTerminal<E>: Send + 'static {
    /// record the actual compact-source result before it becomes observable to HTTP.
    fn retain_terminal(
        &mut self,
        result: &Result<canonical_supporter::SupporterSummary, SupporterRuntimeReadError<E>>,
    );
}

/// runtime custody for one actual compact supporter read.
pub trait AdSupporterTaskOwner: Sync {
    type Transport: SupporterRuntimeRead + 'static;
    type Terminal: AdSupporterTerminal<<Self::Transport as SupporterRuntimeRead>::Error>;
    type Receipt: Future<Output = SupporterResult<Self>> + Send;

    /// obtain a held source transport without opening a connection.
    fn transport(&self) -> Self::Transport;

    /// reserve terminal evidence before admitting work.
    fn terminal(&self, subject: &str) -> Self::Terminal;

    /// admit owned work that survives a dropped response observer.
    fn issue(
        &self,
        operation: impl Future<Output = SupporterResult<Self>> + Send + 'static,
    ) -> Self::Receipt;
}

/// retain an exposure-source terminal independently from its response observer.
pub trait AdExposureTerminal<E>: Send + 'static {
    /// record the actual issue result before it becomes observable to HTTP.
    fn retain_terminal(
        &mut self,
        result: &Result<canonical_ads::AdExposure, AdExposureIssueError<E>>,
    );
}

/// runtime custody for one actual exposure issue operation.
pub trait AdExposureTaskOwner: Sync {
    type Source: AdExposureIssueOwner + Send + 'static;
    type Terminal: AdExposureTerminal<<Self::Source as AdExposureIssueOwner>::Error>;
    type Receipt: Future<Output = ExposureResult<Self>> + Send;

    /// obtain one held source owner without starting its reads.
    fn source(&self) -> Self::Source;

    /// reserve terminal evidence before admitting work.
    fn terminal(&self, placement_key: &str) -> Self::Terminal;

    /// admit owned work that survives a dropped response observer.
    fn issue(
        &self,
        operation: impl Future<Output = ExposureResult<Self>> + Send + 'static,
    ) -> Self::Receipt;
}

/// one inert composition of supporter, exposure, and accounting owners.
pub struct AdApplicationEffects<S, I, A> {
    supporter: S,
    exposure: I,
    accounting: A,
}

impl<S, I, A> AdApplicationEffects<S, I, A> {
    /// retain physical capabilities without performing any effect.
    pub const fn new(supporter: S, exposure: I, accounting: A) -> Self {
        Self {
            supporter,
            exposure,
            accounting,
        }
    }

    /// transfer one private supporter read into retained runtime custody.
    fn start_supporter(&self, subject: String) -> S::Receipt
    where
        S: AdSupporterTaskOwner,
    {
        let mut transport = self.supporter.transport();
        let mut terminal = self.supporter.terminal(&subject);
        self.supporter.issue(async move {
            let result = supporter_summary(&mut transport, &subject).await;
            terminal.retain_terminal(&result);
            result
        })
    }

    /// transfer one exposure issue into retained runtime custody.
    fn start_exposure(&self, placement_key: String) -> I::Receipt
    where
        I: AdExposureTaskOwner,
    {
        let mut source = self.exposure.source();
        let mut terminal = self.exposure.terminal(&placement_key);
        self.exposure.issue(async move {
            let result = issue_ad_exposure(&mut source, &placement_key).await;
            terminal.retain_terminal(&result);
            result
        })
    }
}

impl<S, I, A> ad_exposure_route::AdExposureEffects for AdApplicationEffects<S, I, A>
where
    S: AdSupporterTaskOwner,
    I: AdExposureTaskOwner,
    A: Sync,
{
    /// map every compact-source failure to the route's private failure class.
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<ad_exposure_route::AdExposureSupporter, ()>> + Send + 'effect
    {
        let receipt = self.start_supporter(subject.to_owned());
        async move { receipt.await.map(supporter_route_value).map_err(|_| ()) }
    }

    /// return the actual canonical exposure without a route-local copy.
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<ad_exposure_route::AdExposure, ()>> + Send + 'effect {
        let receipt = self.start_exposure(placement_key.to_owned());
        async move { receipt.await.map_err(|_| ()) }
    }
}

impl<S, I, A> ad_mutation_route::AdMutationEffects for AdApplicationEffects<S, I, A>
where
    S: AdSupporterTaskOwner,
    I: Sync,
    A: AdAccountingTaskOwner + Sync,
{
    /// reuse the compact source while preserving its failure as a route failure.
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<ad_exposure_route::AdExposureSupporter, ()>> + Send + 'effect
    {
        let receipt = self.start_supporter(subject.to_owned());
        async move { receipt.await.map(supporter_route_value).map_err(|_| ()) }
    }

    /// retain the admitted raw event kind through the strict source comparison boundary.
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect {
        let receipt = start_ad_accounting(
            &self.accounting,
            AdAccountingOperation::Claim {
                token: token.to_owned(),
                event: claim_event(event),
            },
        );
        async move {
            match receipt.await {
                AdAccountingOutcome::Claim(result) => result.map_err(|_| ()),
                AdAccountingOutcome::ResolveClick(_) => Err(()),
            }
        }
    }

    /// retain click accounting and return only the trusted persisted destination.
    fn resolve_click<'effect>(
        &'effect self,
        campaign_id: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect {
        let receipt = start_ad_accounting(
            &self.accounting,
            AdAccountingOperation::ResolveClick {
                campaign: campaign_id.to_owned(),
                token: token.to_owned(),
            },
        );
        async move {
            match receipt.await {
                AdAccountingOutcome::ResolveClick(result) => result.map_err(|_| ()),
                AdAccountingOutcome::Claim(_) => Err(()),
            }
        }
    }
}

/// project only the two supporter fields consumed by ad suppression.
fn supporter_route_value(
    value: canonical_supporter::SupporterSummary,
) -> ad_exposure_route::AdExposureSupporter {
    ad_exposure_route::AdExposureSupporter {
        active: value.active,
        ads_enabled: value.ads_enabled,
    }
}

/// preserve non-string raw events as the source's strict-comparison fallback.
const fn claim_event(value: ForwardedAdMeasurementEvent) -> ClaimEvent {
    match value {
        ForwardedAdMeasurementEvent::String(canonical_ads::AdMeasurementEvent::Opportunity) => {
            ClaimEvent::Opportunity
        }
        ForwardedAdMeasurementEvent::String(canonical_ads::AdMeasurementEvent::Served) => {
            ClaimEvent::Served
        }
        ForwardedAdMeasurementEvent::String(canonical_ads::AdMeasurementEvent::Viewable) => {
            ClaimEvent::Viewable
        }
        ForwardedAdMeasurementEvent::Array(_) | ForwardedAdMeasurementEvent::Other(_) => {
            ClaimEvent::Other
        }
    }
}

#[cfg(test)]
#[path = "ad_application_effects_tests.rs"]
mod tests;
