//! Select the existing owner-admin read or mutation group before building request-local ports.
//!
//! The physical adapter remains responsible for authenticated owner provenance and decoded
//! sidecars. This source-only boundary recognizes only registrations already owned by the admin
//! read composition, owner camera-read terminal, or mutation root, preserves unopened factories
//! for every other parser owner, and delegates selected work without changing leaf authorization,
//! effects, errors, or output.

use std::future::Future;

use crate::{
    contract::WsfStatus,
    http::{
        application_owner::OwnerIdentityEffects,
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
};

use super::{
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    admin_ad_inventory_route::AdminAdInventoryEffects,
    admin_content_policy::AdminContentPolicyEffects,
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_force_sign_out_route::{
        AdminForceSignOutAuth0Effects, AdminForceSignOutDatabase, AdminForceSignOutStatusPort,
    },
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_send::AdminNotificationSendEffects,
    admin_openai_camera::AdminOpenaiCameraEffects,
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::AdminOperationsRouteStatusPort,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_user_data_delete::AdminUserDataDeleteEffects,
    admin_user_support::{AdminUserSupportIdentityEffects, AdminUserSupportPublicFailure},
    admin_users_list::AdminUsersListEffects,
    camera_ai_mutation::CameraAiMutationEffects,
    camera_ai_read_application::CameraAiReadEffects,
    camera_capture_mutation::CameraCaptureMutationEffects,
    camera_detect_current::CameraDetectCurrentEffects,
    camera_diagnostic_dispatch::CameraDiagnosticDispatchInput,
    camera_diagnostic_document_mutation::CameraDiagnosticDocumentMutationEffects,
    camera_diagnostic_document_mutation_wire::CameraDiagnosticDocumentMutationRouteError,
    camera_diagnostic_read_wire::CameraDiagnosticRouteError,
    camera_diagnostic_reads::{CameraDiagnosticReadEffects, DevelopmentCameraDiagnostics},
    ordinary_admin_ads_mutation_composition_application::OrdinaryAdminAdsMutationPorts,
    ordinary_admin_business_mutation_composition_application::OrdinaryAdminBusinessMutationPorts,
    ordinary_admin_camera_mutation_composition_application::OrdinaryAdminCameraMutationPorts,
    ordinary_admin_read_composition_application::{
        OrdinaryAdminReadCompositionInput, OrdinaryAdminReadCompositionPorts,
        execute_ordinary_admin_read_composition_terminal,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment,
    },
    ordinary_application_dispatch::{
        OrdinaryApplicationFamily, OrdinaryApplicationSelection, select_ordinary_application,
    },
    ordinary_camera_diagnostic_read_application::{
        OrdinaryCameraDiagnosticReadPorts, execute_ordinary_camera_diagnostic_read_terminal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_nonadmin_root_application::BoundOwnerAdminOrdinary,
    ordinary_owner_admin_mutation_composition_application::OrdinaryOwnerAdminMutationPorts,
    ordinary_root_admin_mutation_application::{
        OrdinaryRootAdminMutationHandoff, OrdinaryRootAdminMutationInput,
        OrdinaryRootAdminMutationPorts, execute_ordinary_root_admin_mutation_terminal,
        select_root_admin_mutation_family,
    },
    public_feature_read::PublicFeatureReadEffects,
};

use crate::{
    http::admin_typed_confirmation::AdminConfirmationComparison,
    persistence::admin_user_support_sql::{
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport,
    },
};

/// The three existing source-owned groups connected by this root.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminRootFamily {
    Read,
    CameraRead,
    Mutation,
}

/// Keep one nonterminal leaf value inseparable from the environment fixed by ordinary intake.
pub struct OrdinaryAdminRootLeafHandoff<H> {
    handoff: H,
    environment: OrdinaryRuntimeEnvironment,
}

impl<H> OrdinaryAdminRootLeafHandoff<H> {
    /// Inspect the immutable environment retained from the original owner-admin proof.
    pub const fn environment(&self) -> OrdinaryRuntimeEnvironment {
        self.environment
    }

    /// Inspect the exact typed leaf value without releasing its environment custody.
    pub const fn handoff(&self) -> &H {
        &self.handoff
    }
}

/// Bind every concrete nonterminal leaf value to the environment used for its execution.
fn retain_leaf_handoff_environment<H>(
    handoff: Option<H>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<OrdinaryAdminRootLeafHandoff<H>> {
    handoff.map(|handoff| OrdinaryAdminRootLeafHandoff {
        handoff,
        environment,
    })
}

/// Preserve either the selected leaf result or the exact unopened request-local factory.
#[expect(
    clippy::large_enum_variant,
    reason = "an unselected linear parser and factory remain together without allocation"
)]
pub enum OrdinaryAdminRootOutcome<'request, T, C, F> {
    Completed(C),
    Other {
        selected: BoundOwnerAdminOrdinary<'request, T>,
        make_bundle: F,
    },
}

/// Keep request-local intake failures beside their admitted parser and leaf errors fully typed.
#[expect(
    clippy::large_enum_variant,
    reason = "intake failure retains the original admitted parser owner inline"
)]
pub enum OrdinaryAdminRootError<'request, T, I, E> {
    Intake {
        selected: BoundOwnerAdminOrdinary<'request, T>,
        error: I,
    },
    Terminal(E),
}

impl<T, I: std::fmt::Debug, E: std::fmt::Debug> std::fmt::Debug
    for OrdinaryAdminRootError<'_, T, I, E>
{
    /// Format only the typed cause while retaining private request metadata.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Intake { error, .. } => formatter.debug_tuple("Intake").field(error).finish(),
            Self::Terminal(error) => formatter.debug_tuple("Terminal").field(error).finish(),
        }
    }
}

// only the three concrete existing group adapters below may enter selected execution
mod sealed {
    pub trait Bundle {}
}

/// A proof constructible only after this root fixes the canonical admin group.
pub struct OrdinaryAdminRootSelectionProof(());

/// Invoke one statically typed existing admin group after exact root selection.
pub trait OrdinaryAdminRootBundle<'request, T, O>: sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily;
    type Completion;
    type Error;

    /// Delegate to the selected existing group without changing its typed result.
    fn run_selected(
        self,
        proof: OrdinaryAdminRootSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>>;
}

/// Resolve one exact existing owner-admin group without opening its request-local factory.
pub fn select_ordinary_admin_root_family<T>(
    selected: &BoundOwnerAdminOrdinary<'_, T>,
) -> Option<OrdinaryAdminRootFamily> {
    // only ordinary intake can construct this proof from an admitted owner-admin request
    let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
        return None;
    };
    let environment = selected.environment();
    let resolution = request.resolution(environment);
    // reuse the exhaustive mutation selector before considering the bodyless read composition
    if select_root_admin_mutation_family(&resolution).is_some() {
        return Some(OrdinaryAdminRootFamily::Mutation);
    }
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return None;
    };
    // retain the physical P2/P3 authentication gate and admit only registered read methods
    if operation.auth != "bearer-owner-admin"
        || !matches!(resolution.ingress().request().method, "GET" | "HEAD")
    {
        return None;
    }
    let OrdinaryApplicationSelection::Route(application) = select_ordinary_application(&resolution)
    else {
        return None;
    };
    // preserve the exact existing group selected by the canonical application family
    match application.family() {
        OrdinaryApplicationFamily::OwnerAdmin
        | OrdinaryApplicationFamily::AdminBusiness
        | OrdinaryApplicationFamily::Ads => Some(OrdinaryAdminRootFamily::Read),
        OrdinaryApplicationFamily::CameraDiagnostic => Some(OrdinaryAdminRootFamily::CameraRead),
        _ => None,
    }
}

/// Open and run one request-local admin group only after exact canonical selection.
pub async fn execute_ordinary_admin_root_terminal<'request, T, B, F, I, O>(
    selected: BoundOwnerAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryAdminRootOutcome<'request, T, B::Completion, F>,
    OrdinaryAdminRootError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryAdminRootBundle<'request, T, O>,
    F: AsyncFnOnce(&BoundOrdinaryApplicationRequest<'request, T>) -> Result<B, I>,
{
    // a different selected admin group retains the same bound proof and unopened factory
    if select_ordinary_admin_root_family(&selected) != Some(B::FAMILY) {
        return Ok(OrdinaryAdminRootOutcome::Other {
            selected,
            make_bundle,
        });
    }
    // successful family selection is possible only for the admitted intake proof
    let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
        return Ok(OrdinaryAdminRootOutcome::Other {
            selected,
            make_bundle,
        });
    };
    let bundle = match make_bundle(request).await {
        Ok(bundle) => bundle,
        Err(error) => return Err(OrdinaryAdminRootError::Intake { selected, error }),
    };
    let (dispatch, environment) = selected.into_parts();
    bundle
        .run_selected(
            OrdinaryAdminRootSelectionProof(()),
            dispatch,
            environment,
            freshness,
            output,
        )
        .await
        .map(OrdinaryAdminRootOutcome::Completed)
        .map_err(OrdinaryAdminRootError::Terminal)
}

/// Existing complete admin-read composition beside its independently decoded sidecars.
#[expect(
    clippy::type_complexity,
    reason = "the existing read composition keeps every concrete effect owner statically typed"
)]
pub struct OrdinaryAdminReadRootTerminal<
    'ports,
    'user,
    'input,
    F,
    L,
    E,
    OS,
    I,
    P,
    TS,
    D,
    U,
    Q,
    C,
    N,
    B,
    A,
    AC,
    CR,
    AR,
    S,
> {
    pub input: OrdinaryAdminReadCompositionInput<'input>,
    pub ports: OrdinaryAdminReadCompositionPorts<
        'ports,
        'user,
        F,
        L,
        E,
        OS,
        I,
        P,
        TS,
        D,
        U,
        Q,
        C,
        N,
        B,
        A,
        AC,
        CR,
        AR,
        S,
    >,
}

impl<F, L, E, OS, I, P, TS, D, U, Q, C, N, B, A, AC, CR, AR, S> sealed::Bundle
    for OrdinaryAdminReadRootTerminal<
        '_,
        '_,
        '_,
        F,
        L,
        E,
        OS,
        I,
        P,
        TS,
        D,
        U,
        Q,
        C,
        N,
        B,
        A,
        AC,
        CR,
        AR,
        S,
    >
{
}

impl<
    'request,
    'ports,
    'user,
    'input,
    T,
    F,
    L,
    E,
    OS,
    I,
    P,
    TS,
    D,
    U,
    Q,
    C,
    N,
    B,
    A,
    AC,
    CR,
    AR,
    S,
    O,
> OrdinaryAdminRootBundle<'request, T, O>
    for OrdinaryAdminReadRootTerminal<
        'ports,
        'user,
        'input,
        F,
        L,
        E,
        OS,
        I,
        P,
        TS,
        D,
        U,
        Q,
        C,
        N,
        B,
        A,
        AC,
        CR,
        AR,
        S,
    >
where
    'user: 'ports,
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    E: AdminOperationsEffects,
    OS: AdminOperationsRouteStatusPort,
    I: OwnerIdentityEffects,
    P: PublicFeatureReadEffects,
    TS: AdminTicketSettingsEffects,
    D: AdminUsersListEffects,
    U: AdminUserSupportIdentityEffects,
    Q: AdminUserSupportSqlTaskOwner,
    <Q::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
    C: AdminContentPolicyEffects,
    N: AdminNotificationPolicyEffects,
    B: AdminLeaderboardModerationEffects,
    A: AdminOpenaiCameraEffects,
    AC: AdminAdConfigurationEffects,
    CR: AdminAdCampaignRoutesEffects,
    AR: AdminAdInventoryEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::Read;
    type Completion = Option<OrdinaryAdminRootLeafHandoff<OrdinaryParsedDispatch<'request, T>>>;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Delegate directly to the complete existing admin-read composition.
    async fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        let handoff = execute_ordinary_admin_read_composition_terminal(
            dispatch,
            environment,
            self.input,
            self.ports,
            freshness,
            output,
        )
        .await?;
        Ok(retain_leaf_handoff_environment(handoff, environment))
    }
}

/// Existing owner camera-read terminal beside its development proof and decoded query sidecars.
pub struct OrdinaryAdminCameraReadRootTerminal<'ports, 'identity, 'rate, 'input, E, S> {
    pub diagnostics: DevelopmentCameraDiagnostics,
    pub input: CameraDiagnosticDispatchInput<'input>,
    pub ports: OrdinaryCameraDiagnosticReadPorts<'ports, 'identity, 'rate, E, S>,
}

impl<E, S> sealed::Bundle for OrdinaryAdminCameraReadRootTerminal<'_, '_, '_, '_, E, S> {}

impl<'request, 'ports, 'identity, 'rate, 'input, T, E, S, O> OrdinaryAdminRootBundle<'request, T, O>
    for OrdinaryAdminCameraReadRootTerminal<'ports, 'identity, 'rate, 'input, E, S>
where
    'identity: 'ports,
    E: CameraAiReadEffects + CameraDiagnosticReadEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::CameraRead;
    type Completion = Option<OrdinaryAdminRootLeafHandoff<OrdinaryParsedDispatch<'request, T>>>;
    type Error = OrdinaryTerminalError<
        O::Error,
        CameraDiagnosticRouteError<<E as CameraDiagnosticReadEffects>::Error>,
    >;

    /// Delegate directly to the existing owner camera diagnostic and AI read terminal.
    async fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        let handoff = execute_ordinary_camera_diagnostic_read_terminal(
            dispatch,
            environment,
            self.diagnostics,
            self.input,
            self.ports,
            freshness,
            output,
        )
        .await?;
        Ok(retain_leaf_handoff_environment(handoff, environment))
    }
}

/// Existing exhaustive admin-mutation root beside its one selected decoder and port bundle.
#[expect(
    clippy::type_complexity,
    reason = "the existing mutation root keeps each selected effect owner statically typed"
)]
pub struct OrdinaryAdminMutationRootTerminal<
    'ports,
    'identity,
    'rate,
    'input,
    F,
    L,
    I,
    P,
    TS,
    C,
    D,
    B,
    A,
    U,
    E,
    OS,
    BC,
    BN,
    BD,
    BL,
    AC,
    AR,
    CA,
    CD,
    CC,
    CE,
    S,
> {
    pub input: OrdinaryRootAdminMutationInput<'input>,
    pub ports: OrdinaryRootAdminMutationPorts<
        OrdinaryOwnerAdminMutationPorts<'ports, 'identity, F, L, I, P, TS, C, D, B, A, U, E, OS, S>,
        OrdinaryAdminBusinessMutationPorts<'ports, 'identity, BC, BN, BD, BL, S>,
        OrdinaryAdminAdsMutationPorts<'ports, 'identity, AC, AR, S>,
        OrdinaryAdminCameraMutationPorts<'ports, 'identity, 'rate, CA, CD, CC, CE, S>,
    >,
}

impl<F, L, I, P, TS, C, D, B, A, U, E, OS, BC, BN, BD, BL, AC, AR, CA, CD, CC, CE, S> sealed::Bundle
    for OrdinaryAdminMutationRootTerminal<
        '_,
        '_,
        '_,
        '_,
        F,
        L,
        I,
        P,
        TS,
        C,
        D,
        B,
        A,
        U,
        E,
        OS,
        BC,
        BN,
        BD,
        BL,
        AC,
        AR,
        CA,
        CD,
        CC,
        CE,
        S,
    >
{
}

impl<
    'request,
    'ports,
    'identity,
    'rate,
    'input,
    T,
    F,
    L,
    I,
    P,
    TS,
    C,
    D,
    B,
    A,
    U,
    E,
    OS,
    BC,
    BN,
    BD,
    BL,
    AC,
    AR,
    CA,
    CD,
    CC,
    CE,
    S,
    O,
> OrdinaryAdminRootBundle<'request, T, O>
    for OrdinaryAdminMutationRootTerminal<
        'ports,
        'identity,
        'rate,
        'input,
        F,
        L,
        I,
        P,
        TS,
        C,
        D,
        B,
        A,
        U,
        E,
        OS,
        BC,
        BN,
        BD,
        BL,
        AC,
        AR,
        CA,
        CD,
        CC,
        CE,
        S,
    >
where
    'identity: 'ports,
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    I: OwnerIdentityEffects,
    P: PublicFeatureReadEffects,
    TS: AdminTicketSettingsEffects,
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
    B: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    U: AdminForceSignOutStatusPort,
    E: AdminOperationsEffects,
    OS: AdminOperationsRouteStatusPort,
    BC: AdminContentPolicyEffects,
    BN: AdminNotificationPolicyEffects,
    BD: AdminNotificationSendEffects,
    BL: AdminLeaderboardModerationEffects,
    AC: AdminAdConfigurationEffects,
    AR: AdminAdCampaignRoutesEffects,
    CA: CameraAiMutationEffects,
    CD: CameraDiagnosticDocumentMutationEffects,
    CC: CameraCaptureMutationEffects,
    CE: CameraDetectCurrentEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::Mutation;
    type Completion =
        Option<OrdinaryAdminRootLeafHandoff<OrdinaryRootAdminMutationHandoff<'request, 'input, T>>>;
    type Error = OrdinaryTerminalError<
        O::Error,
        CameraDiagnosticDocumentMutationRouteError<CD::MutationError>,
    >;

    /// Delegate directly to the exhaustive existing admin-mutation root.
    async fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        let handoff = execute_ordinary_root_admin_mutation_terminal(
            dispatch,
            environment,
            self.input,
            self.ports,
            freshness,
            output,
        )
        .await?;
        Ok(retain_leaf_handoff_environment(handoff, environment))
    }
}

#[cfg(test)]
#[path = "ordinary_admin_root_application_tests.rs"]
mod tests;
