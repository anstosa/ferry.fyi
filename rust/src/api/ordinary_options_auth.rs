//! Continue admitted ordinary OPTIONS through the installed top-level auth mounts.

use crate::{
    contract::WsfStatus,
    http::{
        api_policy::{ApiClass, ErrorHints},
        application_auth::{
            AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, AuthorizedUser, authorize,
        },
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        framed_request_body::DrainedBodyOutput,
        ingress_dispatch::{BoundIngress, IngressMount},
        ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
};

use super::{
    operation_match::request_path,
    ordinary_api_dispatch::{OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment},
    ordinary_ingress_policy_wire::{
        OrdinaryRequiredAuthRefusal, finalize_ordinary_required_auth_refusal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Identify the source mounts whose admitted OPTIONS reach application auth.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryOptionsAuthMount {
    Ads,
    Tickets,
    User,
    Supporter,
    IosMigration,
    Admin,
    Leaderboards,
}

impl OrdinaryOptionsAuthMount {
    /// Select the exact source middleware mode before looking at credentials.
    pub const fn mode(self) -> AuthMode {
        match self {
            Self::Ads | Self::Tickets => AuthMode::Optional,
            Self::User
            | Self::Supporter
            | Self::IosMigration
            | Self::Admin
            | Self::Leaderboards => AuthMode::Required,
        }
    }
}

/// Find the first auth middleware, not a registered post-auth endpoint.
pub(super) fn ordinary_options_auth_mount<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<OrdinaryOptionsAuthMount> {
    use OrdinaryOptionsAuthMount as Mount;
    // only options already delegated through parser, cors, origin and quota can enter
    if request.resolution(environment).kind() != OrdinaryApiResolutionKind::Preflight {
        return None;
    }
    let path = request_path(request.ingress().request().target)?;
    let (api, rest) = path.strip_prefix('/')?.split_once('/')?;
    // matches express's api mount and exact child segment, including descendants
    if !api.eq_ignore_ascii_case("api") {
        return None;
    }
    let group = rest.split('/').next()?;
    // public leaderboard routes precede auth and are handled by the outer cors owner
    if group.eq_ignore_ascii_case("leaderboards") {
        return matches!(
            request.ingress().selection().mount,
            IngressMount::OrdinaryApi(ApiClass::Authenticated)
        )
        .then_some(Mount::Leaderboards);
    }
    [
        ("ads", Mount::Ads),
        ("tickets", Mount::Tickets),
        ("user", Mount::User),
        ("supporter", Mount::Supporter),
        ("ios-migration", Mount::IosMigration),
        ("admin", Mount::Admin),
    ]
    .into_iter()
    .find_map(|(name, mount)| group.eq_ignore_ascii_case(name).then_some(mount))
}

/// Retain the selected mount and original parsed request until auth has settled.
pub struct BoundOrdinaryOptionsAuth<'request, T> {
    mount: OrdinaryOptionsAuthMount,
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
}

/// A transport auth projection cannot be used for a different raw request target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OrdinaryOptionsAuthInputMismatch;

/// Auth success does not replace any child middleware, including the admin owner gate.
pub struct BoundOrdinaryOptionsChild<'request, T> {
    mount: OrdinaryOptionsAuthMount,
    request: BoundOrdinaryApplicationRequest<'request, T>,
    user: Option<AuthorizedUser<'request>>,
    environment: OrdinaryRuntimeEnvironment,
}

impl<'request, T> BoundOrdinaryOptionsChild<'request, T> {
    /// Observe the next mount without consuming its authentication state.
    pub(super) const fn mount(&self) -> OrdinaryOptionsAuthMount {
        self.mount
    }

    /// Observe the original path and already-applied rate metadata.
    pub(super) const fn request(&self) -> &BoundOrdinaryApplicationRequest<'request, T> {
        &self.request
    }

    /// Use the same runtime environment that selected the parent mount.
    pub(super) const fn environment(&self) -> OrdinaryRuntimeEnvironment {
        self.environment
    }

    /// Lend the application identity to the next independent owner check.
    pub(super) const fn user(&self) -> Option<&AuthorizedUser<'request>> {
        self.user.as_ref()
    }

    /// Recover the precise next child and the application identity, not owner authority.
    pub fn into_parts(
        self,
    ) -> (
        OrdinaryOptionsAuthMount,
        BoundOrdinaryApplicationRequest<'request, T>,
        Option<AuthorizedUser<'request>>,
    ) {
        (self.mount, self.request, self.user)
    }
}

impl<'request, T> BoundOrdinaryOptionsAuth<'request, T> {
    /// Bind only the exact mount already chosen by ordinary intake.
    pub(super) const fn new(
        mount: OrdinaryOptionsAuthMount,
        request: BoundOrdinaryApplicationRequest<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
    ) -> Self {
        Self {
            mount,
            request,
            environment,
        }
    }

    /// Identify this application's auth mount without admitting its child.
    pub const fn mount(&self) -> OrdinaryOptionsAuthMount {
        self.mount
    }

    /// Lend the original request and its existing quota observation.
    pub const fn request(&self) -> &BoundOrdinaryApplicationRequest<'request, T> {
        &self.request
    }

    /// Run the common auth owner after the transport has a writable drained response.
    ///
    /// The trusted adapter projects credentials and the validator's raw URL from this
    /// same ingress, including its approved forwarded-host handling. The sealed method
    /// is authoritative. The adapter projects error properties only, not response bytes.
    /// A written auth refusal returns no child continuation.
    pub async fn execute<E: AuthEffects, O: BufferedResponseSink>(
        mut self,
        _drained: DrainedBodyOutput,
        auth_input: impl FnOnce(&BoundIngress<'request>) -> AuthInput<'request>,
        effects: &mut E,
        project_error: impl for<'error> FnOnce(&'error E::Error) -> ErrorHints<'error>,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut O,
    ) -> Result<
        Option<BoundOrdinaryOptionsChild<'request, T>>,
        OrdinaryTerminalError<O::Error, OrdinaryOptionsAuthInputMismatch>,
    > {
        // the admin mount makes even a pending or rejected auth response private
        if self.mount == OrdinaryOptionsAuthMount::Admin {
            output
                .set(
                    BufferedHeaderName::CacheControl,
                    BufferedHeaderValue::Text("no-store"),
                )
                .map_err(OrdinaryTerminalError::Output)?;
        }
        let mut input = auth_input(self.request.ingress());
        let head = self.request.ingress().request();
        // accept the adapter's trusted effective host but never a different raw target
        let target = input
            .request_url
            .strip_prefix(head.transport.effective_protocol())
            .and_then(|rest| rest.strip_prefix("://"))
            .and_then(|rest| rest.find('/').map(|slash| &rest[slash..]));
        if target != Some(head.target) {
            return Err(OrdinaryTerminalError::Route(
                OrdinaryOptionsAuthInputMismatch,
            ));
        }
        input.method = head.method;
        let mode = self.mount.mode();
        let auth = authorize(mode, input, effects).await;
        // only the common revocation-checked identity can reach the child owner
        let refusal = match auth {
            Ok(AuthDecision::Anonymous) if mode == AuthMode::Optional => {
                return Ok(Some(self.child(None)));
            }
            Ok(AuthDecision::User(user)) => return Ok(Some(self.child(Some(user)))),
            Ok(AuthDecision::Anonymous | AuthDecision::Unauthorized) => {
                OrdinaryRequiredAuthRefusal::DirectUnauthorized
            }
            Err(AuthFailure::Validation(error) | AuthFailure::Revocation(error)) => {
                return self.write_refusal(
                    OrdinaryRequiredAuthRefusal::MiddlewareError(project_error(&error)),
                    wsf_status,
                    output,
                );
            }
        };
        self.write_refusal(refusal, wsf_status, output)
    }

    /// Preserve the parsed request, limit metadata and application identity for the child.
    fn child(
        self,
        user: Option<AuthorizedUser<'request>>,
    ) -> BoundOrdinaryOptionsChild<'request, T> {
        BoundOrdinaryOptionsChild {
            mount: self.mount,
            request: self.request,
            user,
            environment: self.environment,
        }
    }

    /// Write only the original source-owned auth refusal.
    fn write_refusal<O: BufferedResponseSink>(
        &mut self,
        refusal: OrdinaryRequiredAuthRefusal<'_>,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut O,
    ) -> Result<
        Option<BoundOrdinaryOptionsChild<'request, T>>,
        OrdinaryTerminalError<O::Error, OrdinaryOptionsAuthInputMismatch>,
    > {
        let response =
            finalize_ordinary_required_auth_refusal(&mut self.request, refusal, wsf_status)
                .map_err(OrdinaryTerminalError::Wire)?;
        response
            .write(
                self.request.ingress().selection().strict_transport_security,
                output,
            )
            .map_err(OrdinaryTerminalError::Output)?;
        Ok(None)
    }
}

#[cfg(test)]
#[path = "ordinary_options_auth_tests.rs"]
mod tests;
