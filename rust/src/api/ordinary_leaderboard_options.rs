//! Resolve private leaderboard OPTIONS after the existing subject feature admissions.

use crate::{
    contract::WsfStatus,
    http::{
        api_policy::ErrorHints,
        application_auth::AuthorizedUser,
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        framed_request_body::DrainedBodyOutput,
        ordinary_request_body::BoundOrdinaryApplicationRequest,
        router_options::{RouterOptionsPrivacy, write_router_options},
    },
};

use super::{
    authenticated_enrollment_revoke_route::AuthenticatedEnrollmentAdmission,
    ordinary_api_dispatch::{
        OrdinaryChildOptionsMatch, OrdinaryRuntimeEnvironment, match_ordinary_child_options,
    },
    ordinary_ingress_policy_wire::{
        OrdinaryLeaderboardOptionsRefusal, finalize_ordinary_leaderboard_options_refusal,
        finalize_ordinary_options_child_fallback,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_options_auth::{BoundOrdinaryOptionsChild, OrdinaryOptionsAuthMount},
    ordinary_options_child::ordinary_options_local_path,
};

const ROOT: &str = "/api/leaderboards";

/// Required application auth permits entry into the independent subject middleware.
pub struct BoundLeaderboardOptions<'request, T> {
    child: BoundOrdinaryOptionsChild<'request, T>,
    local: &'request str,
}

/// An unknown router shape retains the original request after subject admission.
pub struct VerifiedLeaderboardOptions<'request, T>(BoundOrdinaryOptionsChild<'request, T>);

impl<'request, T> VerifiedLeaderboardOptions<'request, T> {
    /// Release the exact request without rerunning subject gates or authorizing a handler.
    pub fn into_parts(
        self,
    ) -> (
        BoundOrdinaryApplicationRequest<'request, T>,
        AuthorizedUser<'request>,
        OrdinaryRuntimeEnvironment,
    ) {
        let environment = self.0.environment();
        let (_, request, user) = self.0.into_parts();
        (
            request,
            user.expect("verified leaderboard options retain application identity"),
            environment,
        )
    }
}

/// Select only the private child with required authentication already settled.
#[expect(
    clippy::result_large_err,
    reason = "the original auth child remains linear without allocation"
)]
pub fn select_leaderboard_options<'request, T>(
    child: BoundOrdinaryOptionsChild<'request, T>,
) -> Result<BoundLeaderboardOptions<'request, T>, BoundOrdinaryOptionsChild<'request, T>> {
    // public options never enter the subject-aware owner
    if child.mount() != OrdinaryOptionsAuthMount::Leaderboards || child.user().is_none() {
        return Err(child);
    }
    // do not let another mount lend its admission to this scope
    let Some(local) = ordinary_options_local_path(child.request().ingress().request().target, ROOT)
    else {
        return Err(child);
    };
    Ok(BoundLeaderboardOptions { child, local })
}

impl<'request, T> BoundLeaderboardOptions<'request, T> {
    /// Run subject gates before automatic method collection, never endpoint handlers.
    pub async fn settle<A: AuthenticatedEnrollmentAdmission, O: BufferedResponseSink>(
        self,
        _drained: DrainedBodyOutput,
        effects: &mut A,
        project_error: impl for<'error> FnOnce(&'error A::Error) -> ErrorHints<'error>,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut O,
    ) -> Result<Option<VerifiedLeaderboardOptions<'request, T>>, OrdinaryTerminalError<O::Error>>
    {
        use OrdinaryChildOptionsMatch as Match;
        use OrdinaryLeaderboardOptionsRefusal as Refusal;
        use OrdinaryTerminalError as Error;
        let Self { child, local } = self;
        // the private no-store middleware runs only after application auth
        output
            .set(
                BufferedHeaderName::CacheControl,
                BufferedHeaderValue::Text("no-store"),
            )
            .map_err(Error::Output)?;
        let subject = child
            .user()
            .expect("selected leaderboard options require application identity")
            .subject();
        let gate = subject_gate(effects, local, subject).await;
        let request = child.request();
        let ingress = request.ingress();
        let hsts = ingress.selection().strict_transport_security;
        // a denied or failed subject guard stops before later layer matching
        let refusal = match gate {
            Ok(true) => None,
            Ok(false) => Some(Refusal::Disabled),
            Err(ref error) => Some(Refusal::MiddlewareError(project_error(error))),
        };
        // refusals retain the admitted head and skip the method lookup
        if let Some(refusal) = refusal {
            let (_, request, _) = child.into_parts();
            let response =
                finalize_ordinary_leaderboard_options_refusal(request, refusal, wsf_status)
                    .map_err(Error::Wire)?;
            response.write(hsts, output).map_err(Error::Output)?;
            return Ok(None);
        }
        // collect allowed methods or settle the exact router error after admission
        match match_ordinary_child_options(ROOT, local, child.environment()) {
            Match::Held => return Ok(Some(VerifiedLeaderboardOptions(child))),
            Match::Matched(methods) => write_router_options(
                ingress,
                methods,
                request.rate_headers.as_ref(),
                RouterOptionsPrivacy::NoStore,
                output,
            )
            .map_err(Error::Output)?,
            fallback @ (Match::Unmatched | Match::InvalidParameter) => {
                let (_, request, _) = child.into_parts();
                let response = finalize_ordinary_options_child_fallback(
                    request,
                    matches!(fallback, Match::InvalidParameter),
                    wsf_status,
                )
                .map_err(Error::Wire)?;
                response.write(hsts, output).map_err(Error::Output)?;
            }
        }
        Ok(None)
    }
}

/// Preserve the parent gate and the child automatic mount's prefix boundary.
async fn subject_gate<A: AuthenticatedEnrollmentAdmission>(
    effects: &mut A,
    local: &str,
    subject: &str,
) -> Result<bool, A::Error> {
    // route-local post cleanup is never invoked while collecting options
    let parent_enabled = effects.leaderboards_enabled(subject).await?;
    // the child gate applies only below its own segment boundary
    if parent_enabled && ordinary_options_local_path(local, "/automatic").is_some() {
        return effects.automatic_checkins_enabled(subject).await;
    }
    Ok(parent_enabled)
}
