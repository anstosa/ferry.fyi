//! Select the complete ordinary HTTP owner after the existing intake terminal.
//!
//! The root keeps paid and admin dispatches with their separate owners. No physical driver,
//! credential or request-local effect is constructed by this source-only selection.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response_writer::BufferedResponseSink,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRouteFamily, dispatch_account_ordinary,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatch, LeaderboardOrdinaryDispatchInput,
        LeaderboardOrdinaryRouteFamily, dispatch_leaderboard_ordinary,
        select_leaderboard_registered_mutation_family,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
        OrdinaryRuntimeEnvironment,
    },
    ordinary_application_dispatch::{
        OrdinaryApplicationFamily, OrdinaryApplicationSelection, select_ordinary_application,
    },
    ordinary_intake_terminal::{OrdinaryTerminalError, execute_ordinary_intake_terminal},
    ordinary_options_auth::{BoundOrdinaryOptionsAuth, ordinary_options_auth_mount},
};

/// The existing concrete terminal group that owns one non-admin ordinary registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum NonAdminOrdinaryOwner {
    PublicRead,
    WsfCamera,
    WsfRefresh,
    OtaSchedule,
    AuthenticatedRead,
    TicketRead,
    AccountMutation,
    EnrollmentList,
    LeaderboardMutation,
    PublicAds,
    DevelopmentCamera,
    DevelopmentAlert,
    Notifications,
}

/// Keep separate application owners and ordinary middleware explicit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NonAdminOrdinarySelection {
    Owner(NonAdminOrdinaryOwner),
    OwnerAdmin,
    Paid(OrdinaryApiEndpoint),
    Other,
}

/// Resolve one existing canonical operation without opening a decoder or effect factory.
pub fn select_nonadmin_ordinary_owner(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> NonAdminOrdinarySelection {
    use NonAdminOrdinaryOwner as Owner;
    use NonAdminOrdinarySelection as Selection;
    let family = match select_ordinary_application(resolution) {
        OrdinaryApplicationSelection::Route(route) => route.family(),
        OrdinaryApplicationSelection::PaidIngress(endpoint) => return Selection::Paid(endpoint),
        _ => return Selection::Other,
    };
    let OrdinaryApiResolutionKind::Endpoint(endpoint) = resolution.kind() else {
        return Selection::Other;
    };
    let owner = match family {
        OrdinaryApplicationFamily::Notifications => Owner::Notifications,
        OrdinaryApplicationFamily::Wsf => match endpoint.id() {
            "listTerminals"
            | "getTerminal"
            | "getBulletinFreshness"
            | "getCurrentSchedule"
            | "getDatedSchedule"
            | "listVessels"
            | "getVesselSnapshot"
            | "getVessel" => Owner::PublicRead,
            "getCameraFrames" | "getCameraLineDetection" => Owner::WsfCamera,
            "refreshVesselsInternal"
            | "http.api-terminals.post.api-terminals-bulletins-refresh" => Owner::WsfRefresh,
            _ => return Selection::Other,
        },
        OrdinaryApplicationFamily::PublicNonWsf => match endpoint.id() {
            "getFareCatalog"
            | "quoteFare"
            | "getPublicFeatures"
            | "getTerminalLeaderboard"
            | "getVesselLeaderboard"
            | "getRouteWeatherAdvisories" => Owner::PublicRead,
            _ => return Selection::Other,
        },
        OrdinaryApplicationFamily::Account => {
            // use the actual account dispatcher for decoded route identity and exact family
            let AccountOrdinaryDispatch::Route(route) = dispatch_account_ordinary(resolution)
            else {
                return Selection::Other;
            };
            match route.family() {
                AccountOrdinaryRouteFamily::UserRead
                | AccountOrdinaryRouteFamily::FeatureMe
                | AccountOrdinaryRouteFamily::SupporterStatus
                | AccountOrdinaryRouteFamily::IosMigrationStatus => Owner::AuthenticatedRead,
                AccountOrdinaryRouteFamily::TicketRead => Owner::TicketRead,
                AccountOrdinaryRouteFamily::UserUpdate
                | AccountOrdinaryRouteFamily::UserDelete
                | AccountOrdinaryRouteFamily::TicketDelete
                | AccountOrdinaryRouteFamily::SupporterPreferences
                | AccountOrdinaryRouteFamily::SupporterReconcile
                | AccountOrdinaryRouteFamily::SupporterManagement
                | AccountOrdinaryRouteFamily::IosMigrationVerification
                | AccountOrdinaryRouteFamily::IosMigrationLink => Owner::AccountMutation,
            }
        }
        OrdinaryApplicationFamily::Leaderboard => {
            // exact registered mutations are recognized before a body-specific owner is built
            if select_leaderboard_registered_mutation_family(resolution).is_some() {
                Owner::LeaderboardMutation
            } else {
                let LeaderboardOrdinaryDispatch::Route(route) = dispatch_leaderboard_ordinary(
                    resolution,
                    LeaderboardOrdinaryDispatchInput::without_body(),
                ) else {
                    return Selection::Other;
                };
                match route.family() {
                    LeaderboardOrdinaryRouteFamily::EnrollmentList => Owner::EnrollmentList,
                    LeaderboardOrdinaryRouteFamily::PreferencesRead
                    | LeaderboardOrdinaryRouteFamily::CheckinStatus => Owner::AuthenticatedRead,
                    _ => return Selection::Other,
                }
            }
        }
        OrdinaryApplicationFamily::Ads => match endpoint.id() {
            "http.api-ads.post.api-ads-exposures"
            | "http.api-ads.post.api-ads-measure"
            | "http.api-ads.post.api-ads-click" => Owner::PublicAds,
            _ => {
                return if matches!(endpoint, OrdinaryApiEndpoint::Registered(operation) if operation.surface == "api-admin-ads")
                {
                    Selection::OwnerAdmin
                } else {
                    Selection::Other
                };
            }
        },
        OrdinaryApplicationFamily::CameraDiagnostic => match endpoint.id() {
            "http.api-debug-camera.get.api-debug-camera-detection-camera-detection-areas-json"
            | "http.api-debug-camera.get.api-debug-camera-detection-camera-display-overrides-json"
            | "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-json"
            | "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-labels-json"
            | "http.api-debug-camera.get.api-debug-camera-detection-capture-runs"
            | "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-frame-filename" => {
                Owner::DevelopmentCamera
            }
            _ => {
                return if matches!(endpoint, OrdinaryApiEndpoint::Registered(operation) if matches!(operation.surface, "api-admin-camera-ai" | "api-admin-camera-debug"))
                {
                    Selection::OwnerAdmin
                } else {
                    Selection::Other
                };
            }
        },
        OrdinaryApplicationFamily::OtaSchedule => match endpoint.id() {
            "http.api-ota.post.api-ota-manifest"
            | "http.api-schedule.post.api-schedule-departingid-arrivingid"
            | "http.api-schedule.post.api-schedule-departingid-arrivingid-date" => {
                Owner::OtaSchedule
            }
            _ => return Selection::Other,
        },
        OrdinaryApplicationFamily::DevelopmentAlert => match endpoint.id() {
            "http.api-debug.post.api-debug-alert" => Owner::DevelopmentAlert,
            _ => return Selection::Other,
        },
        OrdinaryApplicationFamily::OwnerAdmin | OrdinaryApplicationFamily::AdminBusiness => {
            return Selection::OwnerAdmin;
        }
    };
    Selection::Owner(owner)
}

/// A selected group owns its original dispatch until the matching terminal accepts it.
pub struct BoundNonAdminOrdinary<'request, T> {
    owner: NonAdminOrdinaryOwner,
    environment: OrdinaryRuntimeEnvironment,
    dispatch: OrdinaryParsedDispatch<'request, T>,
}

/// Opaque owner-admin custody fixed to the environment used by ordinary intake.
pub struct BoundOwnerAdminOrdinary<'request, T> {
    environment: OrdinaryRuntimeEnvironment,
    dispatch: OrdinaryParsedDispatch<'request, T>,
}

impl<'request, T> BoundOwnerAdminOrdinary<'request, T> {
    /// Keep the environment selected at ordinary intake fixed through admin execution.
    pub const fn environment(&self) -> OrdinaryRuntimeEnvironment {
        self.environment
    }

    /// Inspect the retained parser owner without permitting independent reconstruction.
    pub const fn dispatch(&self) -> &OrdinaryParsedDispatch<'request, T> {
        &self.dispatch
    }

    /// Transfer the inseparable environment and parser custody to the admin root.
    pub fn into_parts(
        self,
    ) -> (
        OrdinaryParsedDispatch<'request, T>,
        OrdinaryRuntimeEnvironment,
    ) {
        (self.dispatch, self.environment)
    }
}

impl<'request, T> BoundNonAdminOrdinary<'request, T> {
    /// Inspect the exact selected terminal group without moving its parser.
    pub const fn owner(&self) -> NonAdminOrdinaryOwner {
        self.owner
    }

    /// Keep the environment selected at ordinary intake fixed through execution.
    pub const fn environment(&self) -> OrdinaryRuntimeEnvironment {
        self.environment
    }

    /// Consume only into the exact selected terminal group, retaining custody on a miss.
    #[expect(
        clippy::result_large_err,
        reason = "a mismatched terminal group retains its original linear parser owner without allocating"
    )]
    pub fn into_selected(
        self,
        owner: NonAdminOrdinaryOwner,
    ) -> Result<OrdinaryParsedDispatch<'request, T>, Self> {
        // do not allow a different terminal group to consume the admitted request
        if self.owner != owner {
            return Err(self);
        }
        Ok(self.dispatch)
    }
}

/// The ordinary intake writes its own outcomes before handing off any selected handler.
pub enum NonAdminOrdinaryIntake<'request, T> {
    Written,
    Selected(BoundNonAdminOrdinary<'request, T>),
    Admin(BoundOwnerAdminOrdinary<'request, T>),
    OptionsAuth(BoundOrdinaryOptionsAuth<'request, T>),
    Handoff {
        selection: NonAdminOrdinarySelection,
        dispatch: OrdinaryParsedDispatch<'request, T>,
    },
}

/// Complete existing ordinary middleware and bind one exact terminal group.
pub fn execute_nonadmin_ordinary_root_intake<'request, T, O: BufferedResponseSink>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    status: impl FnOnce() -> WsfStatus,
    output: &mut O,
) -> Result<NonAdminOrdinaryIntake<'request, T>, OrdinaryTerminalError<O::Error>> {
    // terminal parser, development guard and ordinary not-found policy remain the original owners
    let Some(dispatch) = execute_ordinary_intake_terminal(dispatch, environment, status, output)?
    else {
        return Ok(NonAdminOrdinaryIntake::Written);
    };
    // held middleware is never allowed to construct a route-specific decoder or port bundle
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(NonAdminOrdinaryIntake::Handoff {
            selection: NonAdminOrdinarySelection::Other,
            dispatch,
        });
    };
    // an options child may require mount-level auth before matching any verb
    if let Some(mount) = ordinary_options_auth_mount(&request, environment) {
        return Ok(NonAdminOrdinaryIntake::OptionsAuth(
            BoundOrdinaryOptionsAuth::new(mount, request, environment),
        ));
    }
    let selection = select_nonadmin_ordinary_owner(&request.resolution(environment));
    let dispatch = OrdinaryParsedDispatch::Admitted(request);
    match selection {
        NonAdminOrdinarySelection::Owner(owner) => {
            Ok(NonAdminOrdinaryIntake::Selected(BoundNonAdminOrdinary {
                owner,
                environment,
                dispatch,
            }))
        }
        NonAdminOrdinarySelection::OwnerAdmin => {
            Ok(NonAdminOrdinaryIntake::Admin(BoundOwnerAdminOrdinary {
                environment,
                dispatch,
            }))
        }
        selection => Ok(NonAdminOrdinaryIntake::Handoff {
            selection,
            dispatch,
        }),
    }
}

#[cfg(test)]
#[path = "ordinary_nonadmin_root_application_tests.rs"]
mod tests;
