//! Bind canonical public and owner-admin ads registrations to existing typed handlers.
//!
//! The sealed ingress retains the installed body parser and route-class limiter context.
//! This boundary does not authenticate, admit a limit, decode JSON, or execute owner and
//! confirmation middleware. It accepts only canonical registered identities and returns
//! every outer-middleware or parameter-decoder condition as a nonterminal handoff.

#[path = "ads_ordinary_mutation_selectors.rs"]
mod mutation_selectors;
pub(super) use mutation_selectors::{
    AdminAdConfigurationMutationDispatchRoute, AdminAdReportShareMutationDispatchRoute,
    select_admin_ad_configuration_mutation, select_admin_ad_report_share_mutation,
};

use js_json_text::Json;

use crate::{
    contract::{WsfStatus, generated_backend_operations::BackendHttpOperation},
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        api_policy::ApiClass,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        body_policy::BodyProfile,
        ingress_dispatch::{ApiErrorBoundary, IngressBody, IngressMount},
        rate_limit::{LimitPolicy, ordinary_limit},
    },
};

use super::{
    ad_exposure_route::{AdExposureAuth, AdExposureEffects, AdExposureOrigin},
    ad_mutation_route::AdMutationEffects,
    ad_route_wire::{
        AdRouteWireResponse, serve_ad_click_json_route, serve_ad_exposure_json_route,
        serve_ad_measure_json_route,
    },
    admin_ad_campaign_route_wire::{
        AdminAdCampaignReadMethod, AdminAdCampaignWireResponse, post_admin_ad_campaign_route,
        post_admin_ad_report_share_route, post_end_admin_ad_campaign_route,
        post_revoke_admin_ad_report_share_route, read_admin_ad_campaign_report_csv_route,
        read_admin_ad_campaign_report_route, read_admin_ad_campaigns_route,
        read_admin_ad_report_shares_route,
    },
    admin_ad_campaign_routes::{AdminAdCampaignPlacementFilter, AdminAdCampaignRoutesEffects},
    admin_ad_configuration_route_wire::{
        AdminAdConfigurationReadMethod, AdminAdConfigurationWireResponse,
        put_admin_ad_global_route, put_admin_ad_placement_route, read_admin_ad_configuration_route,
    },
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    admin_ad_inventory_route::{
        AdminAdInventoryEffects, AdminAdInventoryQuery, AdminAdInventoryQueryValue,
    },
    admin_ad_inventory_route_wire::{
        AdminAdInventoryReadMethod, AdminAdInventoryWireResponse, read_admin_ad_inventory_route,
    },
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
};

const AD_EXPOSURE: &str = "http.api-ads.post.api-ads-exposures";
const AD_MEASURE: &str = "http.api-ads.post.api-ads-measure";
const AD_CLICK: &str = "http.api-ads.post.api-ads-click";
const ADMIN_CONFIGURATION: &str = "http.api-admin-ads.get.api-admin-ads";
const ADMIN_GLOBAL: &str = "http.api-admin-ads.put.api-admin-ads-global";
const ADMIN_CAMPAIGNS: &str = "http.api-admin-ads.get.api-admin-ads-campaigns";
const ADMIN_CREATE_CAMPAIGN: &str = "http.api-admin-ads.post.api-admin-ads-campaigns";
const ADMIN_END_CAMPAIGN: &str = "http.api-admin-ads.post.api-admin-ads-campaigns-id-end";
const ADMIN_INVENTORY: &str = "http.api-admin-ads.get.api-admin-ads-reports-inventory";
const ADMIN_CAMPAIGN_REPORT_CSV: &str =
    "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id-csv";
const ADMIN_CAMPAIGN_REPORT: &str = "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id";
const ADMIN_REPORT_SHARES: &str = "http.api-admin-ads.get.api-admin-ads-campaigns-id-shares";
const ADMIN_CREATE_REPORT_SHARE: &str = "http.api-admin-ads.post.api-admin-ads-campaigns-id-shares";
const ADMIN_REVOKE_REPORT_SHARE: &str = "http.api-admin-ads.post.api-admin-ads-shares-id-revoke";
const ADMIN_PLACEMENT: &str = "http.api-admin-ads.put.api-admin-ads-placements-key";

/// Already-decoded query shapes supplied by the ordinary query owner.
pub struct AdsOrdinaryDispatchInput<'request> {
    pub campaign_placement_filter: AdminAdCampaignPlacementFilter<'request>,
    pub inventory_query: AdminAdInventoryQuery,
}

impl AdsOrdinaryDispatchInput<'_> {
    /// Construct source-equivalent absent query values.
    pub fn without_queries() -> Self {
        Self {
            campaign_placement_filter: AdminAdCampaignPlacementFilter::MissingOrOther,
            inventory_query: AdminAdInventoryQuery {
                end_date: AdminAdInventoryQueryValue::Missing,
                placement_key: AdminAdInventoryQueryValue::Missing,
                start_date: AdminAdInventoryQueryValue::Missing,
            },
        }
    }
}

/// A nonterminal return to an installed ordinary middleware or parameter owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdsOrdinaryDispatchHandoff {
    OrdinaryMiddleware,
    NotAdsOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
}

/// Existing handler family selected by one canonical ads registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdsOrdinaryRouteFamily {
    AdExposure,
    AdMeasure,
    AdClick,
    AdminConfiguration,
    AdminGlobal,
    AdminCampaigns,
    AdminCreateCampaign,
    AdminEndCampaign,
    AdminInventory,
    AdminCampaignReportCsv,
    AdminCampaignReport,
    AdminReportShares,
    AdminCreateReportShare,
    AdminRevokeReportShare,
    AdminPlacement,
}

/// A canonical ads route ready for its existing handler, or a nonterminal handoff.
pub enum AdsOrdinaryDispatch<'request> {
    Route(AdsOrdinaryRoute<'request>),
    Handoff(AdsOrdinaryDispatchHandoff),
}

/// Every selected ads registration grouped by its actual wire handler.
pub enum AdsOrdinaryRoute<'request> {
    AdExposure(PublicAdExposureDispatchRoute),
    AdMeasure(PublicAdMeasureDispatchRoute),
    AdClick(PublicAdClickDispatchRoute),
    AdminConfiguration(AdminAdConfigurationDispatchRoute),
    AdminGlobal(AdminAdGlobalDispatchRoute),
    AdminCampaigns(AdminAdCampaignsDispatchRoute<'request>),
    AdminCreateCampaign(AdminAdCreateCampaignDispatchRoute),
    AdminEndCampaign(AdminAdEndCampaignDispatchRoute),
    AdminInventory(AdminAdInventoryDispatchRoute),
    AdminCampaignReportCsv(AdminAdCampaignReportCsvDispatchRoute),
    AdminCampaignReport(AdminAdCampaignReportDispatchRoute),
    AdminReportShares(AdminAdReportSharesDispatchRoute),
    AdminCreateReportShare(AdminAdCreateReportShareDispatchRoute),
    AdminRevokeReportShare(AdminAdRevokeReportShareDispatchRoute),
    AdminPlacement(AdminAdPlacementDispatchRoute),
}

/// one preselected campaign mutation retaining its typed body
pub(super) enum AdminAdCampaignMutationDispatchRoute {
    Create {
        route: AdminAdCreateCampaignDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
    Disable {
        route: AdminAdEndCampaignDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
}

/// select campaign creation or disable before transferring body custody
pub(super) fn select_admin_ad_campaign_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<AdminAdCampaignMutationDispatchRoute, AdminTypedConfirmationBody> {
    // require one exact generated endpoint before inspecting route identity
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    // preserve the authenticated common-json outer owner before moving the body
    if operation.surface != "api-admin-ads"
        || !has_expected_outer_context(resolution, operation.id)
        || resolution.ingress().request().method != "POST"
    {
        return Err(body);
    }
    // decode the selected campaign identifier while the body remains returnable
    match operation.id {
        ADMIN_CREATE_CAMPAIGN => Ok(AdminAdCampaignMutationDispatchRoute::Create {
            route: AdminAdCreateCampaignDispatchRoute { operation },
            body,
        }),
        ADMIN_END_CAMPAIGN => {
            let parameters = match resolution.decode_parameters() {
                Ok(parameters) => parameters,
                Err(_) => return Err(body),
            };
            let campaign_id = match parameter(&parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(_) => return Err(body),
            };
            Ok(AdminAdCampaignMutationDispatchRoute::Disable {
                route: AdminAdEndCampaignDispatchRoute {
                    operation,
                    campaign_id,
                },
                body,
            })
        }
        _ => Err(body),
    }
}

impl AdsOrdinaryRoute<'_> {
    /// Return the exact canonical registered identity retained by this route.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        match self {
            Self::AdExposure(route) => route.operation,
            Self::AdMeasure(route) => route.operation,
            Self::AdClick(route) => route.operation,
            Self::AdminConfiguration(route) => route.operation,
            Self::AdminGlobal(route) => route.operation,
            Self::AdminCampaigns(route) => route.operation,
            Self::AdminCreateCampaign(route) => route.operation,
            Self::AdminEndCampaign(route) => route.operation,
            Self::AdminInventory(route) => route.operation,
            Self::AdminCampaignReportCsv(route) => route.operation,
            Self::AdminCampaignReport(route) => route.operation,
            Self::AdminReportShares(route) => route.operation,
            Self::AdminCreateReportShare(route) => route.operation,
            Self::AdminRevokeReportShare(route) => route.operation,
            Self::AdminPlacement(route) => route.operation,
        }
    }

    /// Return the actual typed handler family without consuming route values.
    pub const fn family(&self) -> AdsOrdinaryRouteFamily {
        match self {
            Self::AdExposure(_) => AdsOrdinaryRouteFamily::AdExposure,
            Self::AdMeasure(_) => AdsOrdinaryRouteFamily::AdMeasure,
            Self::AdClick(_) => AdsOrdinaryRouteFamily::AdClick,
            Self::AdminConfiguration(_) => AdsOrdinaryRouteFamily::AdminConfiguration,
            Self::AdminGlobal(_) => AdsOrdinaryRouteFamily::AdminGlobal,
            Self::AdminCampaigns(_) => AdsOrdinaryRouteFamily::AdminCampaigns,
            Self::AdminCreateCampaign(_) => AdsOrdinaryRouteFamily::AdminCreateCampaign,
            Self::AdminEndCampaign(_) => AdsOrdinaryRouteFamily::AdminEndCampaign,
            Self::AdminInventory(_) => AdsOrdinaryRouteFamily::AdminInventory,
            Self::AdminCampaignReportCsv(_) => AdsOrdinaryRouteFamily::AdminCampaignReportCsv,
            Self::AdminCampaignReport(_) => AdsOrdinaryRouteFamily::AdminCampaignReport,
            Self::AdminReportShares(_) => AdsOrdinaryRouteFamily::AdminReportShares,
            Self::AdminCreateReportShare(_) => AdsOrdinaryRouteFamily::AdminCreateReportShare,
            Self::AdminRevokeReportShare(_) => AdsOrdinaryRouteFamily::AdminRevokeReportShare,
            Self::AdminPlacement(_) => AdsOrdinaryRouteFamily::AdminPlacement,
        }
    }

    /// Return the exact installed route class used by outer rate-limit middleware.
    pub const fn api_class(&self) -> ApiClass {
        match self {
            Self::AdExposure(_) | Self::AdMeasure(_) | Self::AdClick(_) => ApiClass::AdMeasurement,
            _ => ApiClass::Authenticated,
        }
    }

    /// Return the existing limiter policy without admitting or mutating its state.
    pub const fn limiter_policy(&self) -> Option<LimitPolicy> {
        ordinary_limit(self.api_class())
    }

    /// Return the exact already-selected body parser profile.
    pub const fn body_profile(&self) -> BodyProfile {
        match self {
            Self::AdExposure(_) | Self::AdMeasure(_) | Self::AdClick(_) => BodyProfile::AdsJson,
            _ => BodyProfile::CommonJson,
        }
    }
}

/// One admitted public exposure registration awaiting its decoded JSON graph.
pub struct PublicAdExposureDispatchRoute {
    operation: &'static BackendHttpOperation,
}

impl PublicAdExposureDispatchRoute {
    /// Execute the existing optional-auth, origin, and exposure wire owner.
    pub async fn execute<E, J>(
        self,
        auth: AdExposureAuth<'_, '_>,
        origin: AdExposureOrigin<'_>,
        json: &J,
        root: Option<J::Node>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdRouteWireResponse, ScheduleWireError>
    where
        E: AdExposureEffects,
        J: Json,
    {
        serve_ad_exposure_json_route(auth, origin, json, root, status, effects).await
    }
}

/// One admitted public measurement registration awaiting its decoded JSON graph.
pub struct PublicAdMeasureDispatchRoute {
    operation: &'static BackendHttpOperation,
}

impl PublicAdMeasureDispatchRoute {
    /// Execute the existing optional-auth, origin, and measurement wire owner.
    pub async fn execute<E, J>(
        self,
        auth: AdExposureAuth<'_, '_>,
        origin: AdExposureOrigin<'_>,
        json: &J,
        root: Option<J::Node>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdRouteWireResponse, ScheduleWireError>
    where
        E: AdMutationEffects,
        J: Json,
    {
        serve_ad_measure_json_route(auth, origin, json, root, status, effects).await
    }
}

/// One admitted public click registration awaiting its decoded JSON graph.
pub struct PublicAdClickDispatchRoute {
    operation: &'static BackendHttpOperation,
}

impl PublicAdClickDispatchRoute {
    /// Execute the existing optional-auth, origin, and click wire owner.
    pub async fn execute<E, J>(
        self,
        auth: AdExposureAuth<'_, '_>,
        origin: AdExposureOrigin<'_>,
        json: &J,
        root: Option<J::Node>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdRouteWireResponse, ScheduleWireError>
    where
        E: AdMutationEffects,
        J: Json,
    {
        serve_ad_click_json_route(auth, origin, json, root, status, effects).await
    }
}

/// One owner-admin configuration GET or implicit HEAD registration.
pub struct AdminAdConfigurationDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminAdConfigurationReadMethod,
}

impl AdminAdConfigurationDispatchRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdConfigurationReadMethod {
        self.method
    }

    /// Execute the existing owner-authorized configuration read.
    pub async fn execute<E: AdminAdConfigurationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
        read_admin_ad_configuration_route(authorizer, user, status, effects).await
    }
}

/// One owner-admin confirmed global configuration replacement.
pub struct AdminAdGlobalDispatchRoute {
    operation: &'static BackendHttpOperation,
}

impl AdminAdGlobalDispatchRoute {
    /// Execute the existing owner and typed-confirmation mutation owner.
    pub async fn execute<E: AdminAdConfigurationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
        put_admin_ad_global_route(authorizer, user, body, status, effects).await
    }
}

/// One owner-admin campaign list retaining the decoded placement filter.
pub struct AdminAdCampaignsDispatchRoute<'request> {
    operation: &'static BackendHttpOperation,
    method: AdminAdCampaignReadMethod,
    filter: AdminAdCampaignPlacementFilter<'request>,
}

impl<'request> AdminAdCampaignsDispatchRoute<'request> {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdCampaignReadMethod {
        self.method
    }

    /// Return the already-decoded source placement query.
    pub const fn placement_filter(&self) -> AdminAdCampaignPlacementFilter<'request> {
        self.filter
    }

    /// Execute the existing owner-authorized campaign-list route.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        read_admin_ad_campaigns_route(authorizer, user, self.filter, status, effects).await
    }
}

/// One owner-admin confirmed campaign creation.
pub struct AdminAdCreateCampaignDispatchRoute {
    operation: &'static BackendHttpOperation,
}

impl AdminAdCreateCampaignDispatchRoute {
    /// Execute the existing owner and typed-confirmation campaign mutation.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        post_admin_ad_campaign_route(authorizer, user, body, status, effects).await
    }
}

/// One decoded owner-admin confirmed campaign end.
pub struct AdminAdEndCampaignDispatchRoute {
    operation: &'static BackendHttpOperation,
    campaign_id: String,
}

impl AdminAdEndCampaignDispatchRoute {
    /// Borrow the decoded campaign identifier supplied to confirmation and mutation owners.
    pub fn campaign_id(&self) -> &str {
        &self.campaign_id
    }

    /// Execute the existing owner and typed-confirmation campaign-end mutation.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        post_end_admin_ad_campaign_route(authorizer, user, &self.campaign_id, body, status, effects)
            .await
    }
}

/// One owner-admin inventory read retaining exact decoded query shapes.
pub struct AdminAdInventoryDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminAdInventoryReadMethod,
    query: AdminAdInventoryQuery,
}

impl AdminAdInventoryDispatchRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdInventoryReadMethod {
        self.method
    }

    /// Borrow the complete decoded query passed to the existing service boundary.
    pub const fn query(&self) -> &AdminAdInventoryQuery {
        &self.query
    }

    /// Execute the existing owner-authorized inventory report route.
    pub async fn execute<E: AdminAdInventoryEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdInventoryWireResponse, ScheduleWireError> {
        read_admin_ad_inventory_route(authorizer, user, &self.query, status, effects).await
    }
}

/// One decoded owner-admin campaign CSV report read.
pub struct AdminAdCampaignReportCsvDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminAdCampaignReadMethod,
    campaign_id: String,
}

impl AdminAdCampaignReportCsvDispatchRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdCampaignReadMethod {
        self.method
    }

    /// Borrow the decoded identifier with the literal CSV suffix removed.
    pub fn campaign_id(&self) -> &str {
        &self.campaign_id
    }

    /// Execute the existing owner-authorized campaign CSV report route.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        read_admin_ad_campaign_report_csv_route(
            authorizer,
            user,
            &self.campaign_id,
            status,
            effects,
        )
        .await
    }
}

/// One decoded owner-admin campaign JSON report read.
pub struct AdminAdCampaignReportDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminAdCampaignReadMethod,
    campaign_id: String,
}

impl AdminAdCampaignReportDispatchRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdCampaignReadMethod {
        self.method
    }

    /// Borrow the decoded campaign identifier.
    pub fn campaign_id(&self) -> &str {
        &self.campaign_id
    }

    /// Execute the existing owner-authorized campaign report route.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        read_admin_ad_campaign_report_route(authorizer, user, &self.campaign_id, status, effects)
            .await
    }
}

/// One decoded owner-admin campaign report-share list.
pub struct AdminAdReportSharesDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminAdCampaignReadMethod,
    campaign_id: String,
}

impl AdminAdReportSharesDispatchRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminAdCampaignReadMethod {
        self.method
    }

    /// Borrow the decoded campaign identifier.
    pub fn campaign_id(&self) -> &str {
        &self.campaign_id
    }

    /// Execute the existing owner-authorized report-share list route.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        read_admin_ad_report_shares_route(authorizer, user, &self.campaign_id, status, effects)
            .await
    }
}

/// One decoded owner-admin confirmed report-share creation.
pub struct AdminAdCreateReportShareDispatchRoute {
    operation: &'static BackendHttpOperation,
    campaign_id: String,
}

impl AdminAdCreateReportShareDispatchRoute {
    /// Borrow the decoded campaign identifier supplied to confirmation and mutation owners.
    pub fn campaign_id(&self) -> &str {
        &self.campaign_id
    }

    /// Execute the existing owner and typed-confirmation report-share mutation.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        post_admin_ad_report_share_route(authorizer, user, &self.campaign_id, body, status, effects)
            .await
    }
}

/// One decoded owner-admin confirmed report-share revocation.
pub struct AdminAdRevokeReportShareDispatchRoute {
    operation: &'static BackendHttpOperation,
    share_id: String,
}

impl AdminAdRevokeReportShareDispatchRoute {
    /// Borrow the decoded share identifier supplied to confirmation and mutation owners.
    pub fn share_id(&self) -> &str {
        &self.share_id
    }

    /// Execute the existing owner and typed-confirmation report-share revocation.
    pub async fn execute<E: AdminAdCampaignRoutesEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
        post_revoke_admin_ad_report_share_route(
            authorizer,
            user,
            &self.share_id,
            body,
            status,
            effects,
        )
        .await
    }
}

/// One decoded owner-admin confirmed placement configuration replacement.
pub struct AdminAdPlacementDispatchRoute {
    operation: &'static BackendHttpOperation,
    placement_key: String,
}

impl AdminAdPlacementDispatchRoute {
    /// Borrow the decoded placement key supplied to confirmation and mutation owners.
    pub fn placement_key(&self) -> &str {
        &self.placement_key
    }

    /// Execute the existing owner and typed-confirmation placement mutation.
    pub async fn execute<E: AdminAdConfigurationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        body: AdminTypedConfirmationBody,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
        put_admin_ad_placement_route(authorizer, user, &self.placement_key, body, status, effects)
            .await
    }
}

/// Dispatch one sealed canonical ads registration without owning middleware errors.
pub fn dispatch_ads_ordinary<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdsOrdinaryDispatchInput<'request>,
) -> AdsOrdinaryDispatch<'request> {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Public(_)) => {
            return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::NotAdsOperation);
        }
        _ => {
            return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::OrdinaryMiddleware);
        }
    };
    // reject unrelated registrations before any component decoder handles their values
    if !is_ads_operation(operation.id) {
        return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::NotAdsOperation);
    }
    // retain the exact parser, error boundary, and route-class limiter selected at ingress
    if !has_expected_outer_context(resolution, operation.id) {
        return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::OrdinaryMiddleware);
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::RouteParameters(
                error,
            ));
        }
    };
    dispatch_ads_operation(
        operation,
        resolution.ingress().request().method,
        &parameters,
        input,
    )
}

/// Bind one exact operation and method to its existing typed wire owner.
fn dispatch_ads_operation<'request>(
    operation: &'static BackendHttpOperation,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
    input: AdsOrdinaryDispatchInput<'request>,
) -> AdsOrdinaryDispatch<'request> {
    let route = match (operation.id, method) {
        (AD_EXPOSURE, "POST") => {
            AdsOrdinaryRoute::AdExposure(PublicAdExposureDispatchRoute { operation })
        }
        (AD_MEASURE, "POST") => {
            AdsOrdinaryRoute::AdMeasure(PublicAdMeasureDispatchRoute { operation })
        }
        (AD_CLICK, "POST") => AdsOrdinaryRoute::AdClick(PublicAdClickDispatchRoute { operation }),
        (ADMIN_CONFIGURATION, "GET" | "HEAD") => {
            AdsOrdinaryRoute::AdminConfiguration(AdminAdConfigurationDispatchRoute {
                operation,
                method: configuration_read_method(method),
            })
        }
        (ADMIN_GLOBAL, "PUT") => {
            AdsOrdinaryRoute::AdminGlobal(AdminAdGlobalDispatchRoute { operation })
        }
        (ADMIN_CAMPAIGNS, "GET" | "HEAD") => {
            AdsOrdinaryRoute::AdminCampaigns(AdminAdCampaignsDispatchRoute {
                operation,
                method: campaign_read_method(method),
                filter: input.campaign_placement_filter,
            })
        }
        (ADMIN_CREATE_CAMPAIGN, "POST") => {
            AdsOrdinaryRoute::AdminCreateCampaign(AdminAdCreateCampaignDispatchRoute { operation })
        }
        (ADMIN_END_CAMPAIGN, "POST") => {
            let campaign_id = match parameter(parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminEndCampaign(AdminAdEndCampaignDispatchRoute {
                operation,
                campaign_id,
            })
        }
        (ADMIN_INVENTORY, "GET" | "HEAD") => {
            AdsOrdinaryRoute::AdminInventory(AdminAdInventoryDispatchRoute {
                operation,
                method: inventory_read_method(method),
                query: input.inventory_query,
            })
        }
        (ADMIN_CAMPAIGN_REPORT_CSV, "GET" | "HEAD") => {
            let campaign_id = match parameter(parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminCampaignReportCsv(AdminAdCampaignReportCsvDispatchRoute {
                operation,
                method: campaign_read_method(method),
                campaign_id,
            })
        }
        (ADMIN_CAMPAIGN_REPORT, "GET" | "HEAD") => {
            let campaign_id = match parameter(parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminCampaignReport(AdminAdCampaignReportDispatchRoute {
                operation,
                method: campaign_read_method(method),
                campaign_id,
            })
        }
        (ADMIN_REPORT_SHARES, "GET" | "HEAD") => {
            let campaign_id = match parameter(parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminReportShares(AdminAdReportSharesDispatchRoute {
                operation,
                method: campaign_read_method(method),
                campaign_id,
            })
        }
        (ADMIN_CREATE_REPORT_SHARE, "POST") => {
            let campaign_id = match parameter(parameters, "id") {
                Ok(campaign_id) => campaign_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminCreateReportShare(AdminAdCreateReportShareDispatchRoute {
                operation,
                campaign_id,
            })
        }
        (ADMIN_REVOKE_REPORT_SHARE, "POST") => {
            let share_id = match parameter(parameters, "id") {
                Ok(share_id) => share_id,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminRevokeReportShare(AdminAdRevokeReportShareDispatchRoute {
                operation,
                share_id,
            })
        }
        (ADMIN_PLACEMENT, "PUT") => {
            let placement_key = match parameter(parameters, "key") {
                Ok(placement_key) => placement_key,
                Err(handoff) => return AdsOrdinaryDispatch::Handoff(handoff),
            };
            AdsOrdinaryRoute::AdminPlacement(AdminAdPlacementDispatchRoute {
                operation,
                placement_key,
            })
        }
        _ => return AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::NotAdsOperation),
    };
    AdsOrdinaryDispatch::Route(route)
}

/// Recognize only the fifteen source registrations owned by this dispatcher.
fn is_ads_operation(operation_id: &str) -> bool {
    matches!(
        operation_id,
        AD_EXPOSURE
            | AD_MEASURE
            | AD_CLICK
            | ADMIN_CONFIGURATION
            | ADMIN_GLOBAL
            | ADMIN_CAMPAIGNS
            | ADMIN_CREATE_CAMPAIGN
            | ADMIN_END_CAMPAIGN
            | ADMIN_INVENTORY
            | ADMIN_CAMPAIGN_REPORT_CSV
            | ADMIN_CAMPAIGN_REPORT
            | ADMIN_REPORT_SHARES
            | ADMIN_CREATE_REPORT_SHARE
            | ADMIN_REVOKE_REPORT_SHARE
            | ADMIN_PLACEMENT
    )
}

/// Verify the sealed parser, error boundary, and outer limiter class remain attached.
fn has_expected_outer_context(
    resolution: &OrdinaryApiResolution<'_, '_>,
    operation_id: &str,
) -> bool {
    let public = matches!(operation_id, AD_EXPOSURE | AD_MEASURE | AD_CLICK);
    // public mutations retain their dedicated measurement limiter class
    let expected_class = if public {
        ApiClass::AdMeasurement
    } else {
        ApiClass::Authenticated
    };
    // public mutations retain the narrower two-kibibyte parser
    let expected_profile = if public {
        BodyProfile::AdsJson
    } else {
        BodyProfile::CommonJson
    };
    matches!(
        resolution.ingress().selection().mount,
        IngressMount::OrdinaryApi(class) if class == expected_class
    ) && resolution.ingress().selection().body == IngressBody::Verified(expected_profile)
        && resolution.ingress().selection().api_error_boundary == ApiErrorBoundary::Ordinary
}

/// Copy one decoded path component rather than its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, AdsOrdinaryDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(AdsOrdinaryDispatchHandoff::MissingRouteParameter(name))
}

/// Project one owner configuration GET or implicit HEAD registration.
fn configuration_read_method(method: &str) -> AdminAdConfigurationReadMethod {
    match method {
        "HEAD" => AdminAdConfigurationReadMethod::Head,
        _ => AdminAdConfigurationReadMethod::Get,
    }
}

/// Project one owner campaign GET or implicit HEAD registration.
fn campaign_read_method(method: &str) -> AdminAdCampaignReadMethod {
    match method {
        "HEAD" => AdminAdCampaignReadMethod::Head,
        _ => AdminAdCampaignReadMethod::Get,
    }
}

/// Project one owner inventory GET or implicit HEAD registration.
fn inventory_read_method(method: &str) -> AdminAdInventoryReadMethod {
    match method {
        "HEAD" => AdminAdInventoryReadMethod::Head,
        _ => AdminAdInventoryReadMethod::Get,
    }
}

#[cfg(test)]
#[path = "ads_ordinary_dispatch_tests.rs"]
mod tests;
