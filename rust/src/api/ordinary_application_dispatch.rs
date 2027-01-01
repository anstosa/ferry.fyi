//! Select one already-owned ordinary API application family before decoding its input.
//!
//! This layer retains the sealed ordinary resolution. It does not authenticate, rate-limit,
//! parse the common body or produce terminal errors; every selected family delegates to its
//! existing typed dispatcher, then the existing route owner executes the handler.

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryDispatchHandoff, AccountOrdinaryRoute,
        dispatch_account_ordinary,
    },
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatch, AdminBusinessDispatchHandoff, AdminBusinessDispatchInput,
        AdminBusinessRoute, dispatch_admin_business_ordinary,
    },
    ads_ordinary_dispatch::{
        AdsOrdinaryDispatch, AdsOrdinaryDispatchHandoff, AdsOrdinaryDispatchInput,
        AdsOrdinaryRoute, dispatch_ads_ordinary,
    },
    camera_diagnostic_dispatch::{
        CameraDiagnosticDispatch, CameraDiagnosticDispatchHandoff, CameraDiagnosticDispatchInput,
        CameraDiagnosticRoute, dispatch_camera_diagnostic,
    },
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    development_alert_route::{
        DevelopmentAlertDispatch, DevelopmentAlertDispatchHandoff, DevelopmentAlertRoute,
        dispatch_development_alert,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatch, LeaderboardOrdinaryDispatchHandoff,
        LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute, dispatch_leaderboard_ordinary,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
    },
    ota_schedule_ordinary_dispatch::{
        OtaScheduleOrdinaryDispatch, OtaScheduleOrdinaryDispatchHandoff,
        OtaScheduleOrdinaryDispatchInput, OtaScheduleOrdinaryRoute, dispatch_ota_schedule_ordinary,
    },
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchHandoff, OwnerAdminDispatchInput, OwnerAdminRoute,
        dispatch_owner_admin_ordinary,
    },
    public_nonwsf_dispatch::{
        PublicNonWsfDispatch, PublicNonWsfDispatchHandoff, PublicNonWsfDispatchInput,
        PublicNonWsfRoute, dispatch_public_nonwsf,
    },
    wsf_ordinary_dispatch::{
        WsfOrdinaryDispatch, WsfOrdinaryDispatchHandoff, WsfOrdinaryDispatchInput,
        WsfOrdinaryRoute, dispatch_wsf_ordinary,
    },
};

/// Existing typed application owner selected before route-specific input decoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryApplicationFamily {
    Wsf,
    PublicNonWsf,
    Account,
    CameraDiagnostic,
    OwnerAdmin,
    AdminBusiness,
    Ads,
    Leaderboard,
    OtaSchedule,
    DevelopmentAlert,
    Notifications,
}

/// A selected application retains its original sealed request head and declaration.
pub struct BoundOrdinaryApplication<'resolution, 'head, 'request> {
    resolution: &'resolution OrdinaryApiResolution<'head, 'request>,
    family: OrdinaryApplicationFamily,
}

/// Outer policy, paid ingress and not-yet-owned registrations remain nonterminal.
pub enum OrdinaryApplicationSelection<'resolution, 'head, 'request> {
    Route(BoundOrdinaryApplication<'resolution, 'head, 'request>),
    OrdinaryMiddleware(OrdinaryApiResolutionKind),
    PaidIngress(OrdinaryApiEndpoint),
    NativeOwnerUnavailable(OrdinaryApiEndpoint),
}

/// One family-specific decoded input supplied only after selection by the ordinary boundary.
pub enum OrdinaryApplicationInput<'request> {
    Wsf(WsfOrdinaryDispatchInput<'request>),
    PublicNonWsf(PublicNonWsfDispatchInput<'request>),
    Account,
    CameraDiagnostic {
        environment: DevelopmentCameraDiagnostics,
        input: CameraDiagnosticDispatchInput<'request>,
    },
    OwnerAdmin(OwnerAdminDispatchInput),
    AdminBusiness(AdminBusinessDispatchInput),
    Ads(AdsOrdinaryDispatchInput<'request>),
    Leaderboard(LeaderboardOrdinaryDispatchInput<'request>),
    OtaSchedule(OtaScheduleOrdinaryDispatchInput),
    DevelopmentAlert,
}

/// Preserve the owning family's exact route or decoder handoff.
pub enum OrdinaryApplicationBinding<'request> {
    Route(OrdinaryApplicationRoute<'request>),
    Handoff(OrdinaryApplicationHandoff),
}

/// Retain concrete existing handler owners rather than introducing a replacement service trait.
pub enum OrdinaryApplicationRoute<'request> {
    Wsf(WsfOrdinaryRoute),
    PublicNonWsf(PublicNonWsfRoute<'request>),
    Account(AccountOrdinaryRoute),
    CameraDiagnostic(CameraDiagnosticRoute<'request>),
    OwnerAdmin(OwnerAdminRoute),
    AdminBusiness(AdminBusinessRoute),
    Ads(AdsOrdinaryRoute<'request>),
    Leaderboard(LeaderboardOrdinaryRoute<'request>),
    OtaSchedule(OtaScheduleOrdinaryRoute),
    DevelopmentAlert(DevelopmentAlertRoute),
}

/// A nonterminal return to the exact decoder/middleware owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryApplicationHandoff {
    InputFamily(OrdinaryApplicationFamily),
    Wsf(WsfOrdinaryDispatchHandoff),
    PublicNonWsf(PublicNonWsfDispatchHandoff),
    Account(AccountOrdinaryDispatchHandoff),
    CameraDiagnostic(CameraDiagnosticDispatchHandoff),
    OwnerAdmin(OwnerAdminDispatchHandoff),
    AdminBusiness(AdminBusinessDispatchHandoff),
    Ads(AdsOrdinaryDispatchHandoff),
    Leaderboard(LeaderboardOrdinaryDispatchHandoff),
    OtaSchedule(OtaScheduleOrdinaryDispatchHandoff),
    DevelopmentAlert(DevelopmentAlertDispatchHandoff),
}

impl BoundOrdinaryApplication<'_, '_, '_> {
    /// Return the selected input family before doing route-local decoding work.
    pub const fn family(&self) -> OrdinaryApplicationFamily {
        self.family
    }

    /// Retain the original immutable ingress classification with the selected owner.
    pub fn resolution(&self) -> &OrdinaryApiResolution<'_, '_> {
        self.resolution
    }

    /// Dispatch exactly one decoded input to the existing concrete route owner.
    pub fn bind<'input>(
        self,
        input: OrdinaryApplicationInput<'input>,
    ) -> OrdinaryApplicationBinding<'input> {
        use OrdinaryApplicationBinding::{Handoff, Route};
        match (self.family, input) {
            (OrdinaryApplicationFamily::Wsf, OrdinaryApplicationInput::Wsf(input)) => {
                match dispatch_wsf_ordinary(self.resolution, input) {
                    WsfOrdinaryDispatch::Route(route) => {
                        Route(OrdinaryApplicationRoute::Wsf(route))
                    }
                    WsfOrdinaryDispatch::Handoff(error) => {
                        Handoff(OrdinaryApplicationHandoff::Wsf(error))
                    }
                }
            }
            (
                OrdinaryApplicationFamily::PublicNonWsf,
                OrdinaryApplicationInput::PublicNonWsf(input),
            ) => match dispatch_public_nonwsf(self.resolution, input) {
                PublicNonWsfDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::PublicNonWsf(route))
                }
                PublicNonWsfDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::PublicNonWsf(error))
                }
            },
            (OrdinaryApplicationFamily::Account, OrdinaryApplicationInput::Account) => {
                match dispatch_account_ordinary(self.resolution) {
                    AccountOrdinaryDispatch::Route(route) => {
                        Route(OrdinaryApplicationRoute::Account(route))
                    }
                    AccountOrdinaryDispatch::Handoff(error) => {
                        Handoff(OrdinaryApplicationHandoff::Account(error))
                    }
                }
            }
            (
                OrdinaryApplicationFamily::CameraDiagnostic,
                OrdinaryApplicationInput::CameraDiagnostic { environment, input },
            ) => match dispatch_camera_diagnostic(self.resolution, environment, input) {
                CameraDiagnosticDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::CameraDiagnostic(route))
                }
                CameraDiagnosticDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::CameraDiagnostic(error))
                }
            },
            (
                OrdinaryApplicationFamily::OwnerAdmin,
                OrdinaryApplicationInput::OwnerAdmin(input),
            ) => match dispatch_owner_admin_ordinary(self.resolution, input) {
                OwnerAdminDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::OwnerAdmin(route))
                }
                OwnerAdminDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::OwnerAdmin(error))
                }
            },
            (
                OrdinaryApplicationFamily::AdminBusiness,
                OrdinaryApplicationInput::AdminBusiness(input),
            ) => match dispatch_admin_business_ordinary(self.resolution, input) {
                AdminBusinessDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::AdminBusiness(route))
                }
                AdminBusinessDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::AdminBusiness(error))
                }
            },
            (OrdinaryApplicationFamily::Ads, OrdinaryApplicationInput::Ads(input)) => {
                match dispatch_ads_ordinary(self.resolution, input) {
                    AdsOrdinaryDispatch::Route(route) => {
                        Route(OrdinaryApplicationRoute::Ads(route))
                    }
                    AdsOrdinaryDispatch::Handoff(error) => {
                        Handoff(OrdinaryApplicationHandoff::Ads(error))
                    }
                }
            }
            (
                OrdinaryApplicationFamily::Leaderboard,
                OrdinaryApplicationInput::Leaderboard(input),
            ) => match dispatch_leaderboard_ordinary(self.resolution, input) {
                LeaderboardOrdinaryDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::Leaderboard(route))
                }
                LeaderboardOrdinaryDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::Leaderboard(error))
                }
            },
            (
                OrdinaryApplicationFamily::OtaSchedule,
                OrdinaryApplicationInput::OtaSchedule(input),
            ) => match dispatch_ota_schedule_ordinary(self.resolution, input) {
                OtaScheduleOrdinaryDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::OtaSchedule(route))
                }
                OtaScheduleOrdinaryDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::OtaSchedule(error))
                }
            },
            (
                OrdinaryApplicationFamily::DevelopmentAlert,
                OrdinaryApplicationInput::DevelopmentAlert,
            ) => match dispatch_development_alert(self.resolution) {
                DevelopmentAlertDispatch::Route(route) => {
                    Route(OrdinaryApplicationRoute::DevelopmentAlert(route))
                }
                DevelopmentAlertDispatch::Handoff(error) => {
                    Handoff(OrdinaryApplicationHandoff::DevelopmentAlert(error))
                }
            },
            // a decoder cannot substitute a different handler family for the selected registration
            (family, _) => Handoff(OrdinaryApplicationHandoff::InputFamily(family)),
        }
    }
}

/// Resolve the canonical application owner without re-matching the raw request path.
pub fn select_ordinary_application<'resolution, 'head, 'request>(
    resolution: &'resolution OrdinaryApiResolution<'head, 'request>,
) -> OrdinaryApplicationSelection<'resolution, 'head, 'request> {
    let OrdinaryApiResolutionKind::Endpoint(endpoint) = resolution.kind() else {
        return OrdinaryApplicationSelection::OrdinaryMiddleware(resolution.kind());
    };
    let family = match endpoint {
        OrdinaryApiEndpoint::Public(operation) => match operation.operation_id {
            "listTerminals"
            | "getTerminal"
            | "getBulletinFreshness"
            | "getCurrentSchedule"
            | "getDatedSchedule"
            | "listVessels"
            | "getVesselSnapshot"
            | "getVessel"
            | "getCameraFrames"
            | "getCameraLineDetection"
            | "refreshVesselsInternal" => OrdinaryApplicationFamily::Wsf,
            "getFareCatalog"
            | "quoteFare"
            | "getPublicFeatures"
            | "getTerminalLeaderboard"
            | "getVesselLeaderboard"
            | "getRouteWeatherAdvisories" => OrdinaryApplicationFamily::PublicNonWsf,
            "getCurrentUser" | "updateCurrentUser" | "deleteCurrentUser" | "getTicket" => {
                OrdinaryApplicationFamily::Account
            }
            "suggestStartingAddress" | "recommendSailing" => {
                return OrdinaryApplicationSelection::PaidIngress(endpoint);
            }
            _ => return OrdinaryApplicationSelection::NativeOwnerUnavailable(endpoint),
        },
        OrdinaryApiEndpoint::Registered(operation) => match operation.surface {
            "api-terminals" => OrdinaryApplicationFamily::Wsf,
            "api-features" | "api-tickets" | "api-supporter" | "api-ios-migration" => {
                OrdinaryApplicationFamily::Account
            }
            "api-debug-camera" | "api-admin-camera-ai" | "api-admin-camera-debug" => {
                OrdinaryApplicationFamily::CameraDiagnostic
            }
            "api-admin"
            | "api-admin-users"
            | "api-admin-features"
            | "api-admin-operations"
            | "api-admin-tickets"
            | "api-admin-terminal-locations"
            | "api-admin-openai-cameras" => OrdinaryApplicationFamily::OwnerAdmin,
            "api-admin-content" | "api-admin-notifications" | "api-admin-leaderboards" => {
                OrdinaryApplicationFamily::AdminBusiness
            }
            "api-ads" | "api-admin-ads" => OrdinaryApplicationFamily::Ads,
            "api-leaderboards" => OrdinaryApplicationFamily::Leaderboard,
            "api-ota" | "api-schedule" => OrdinaryApplicationFamily::OtaSchedule,
            "api-debug" => OrdinaryApplicationFamily::DevelopmentAlert,
            "api-notifications" => OrdinaryApplicationFamily::Notifications,
            "api-sailing-recommendations" => {
                return OrdinaryApplicationSelection::PaidIngress(endpoint);
            }
            _ => return OrdinaryApplicationSelection::NativeOwnerUnavailable(endpoint),
        },
    };
    OrdinaryApplicationSelection::Route(BoundOrdinaryApplication { resolution, family })
}

#[cfg(test)]
#[path = "ordinary_application_dispatch_tests.rs"]
mod tests;
