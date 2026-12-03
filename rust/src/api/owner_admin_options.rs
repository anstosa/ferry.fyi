//! Verify the owner before answering OPTIONS on the installed admin routers.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
        buffered_response::{BufferedPlan, ContentLengthPlan},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseHeaders, BufferedResponseSink,
            write_buffered_response,
        },
        camera_diagnostic_rate::{CameraDiagnosticRateLimits, CameraDiagnosticRatePath},
        framed_request_body::DrainedBodyOutput,
        ordinary_ingress_policy::OrdinaryApiRateInput,
        ordinary_request_body::BoundOrdinaryApplicationRequest,
        rate_limit::Draft8Headers,
        router_options::{
            RouterOptionsPrivacy, write_router_options, write_router_options_with_rates,
        },
    },
};

use super::{
    operation_match::{request_path, route_path_matches},
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryChildOptionsMatch, OrdinaryRuntimeEnvironment,
        match_ordinary_child_options, match_ordinary_child_options_filtered,
        probe_ordinary_child_options_filtered,
    },
    ordinary_ingress_policy_wire::{
        finalize_ordinary_options_child_fallback, finalize_ordinary_options_owner_refusal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_options_auth::{BoundOrdinaryOptionsChild, OrdinaryOptionsAuthMount},
    ordinary_options_child::ordinary_options_local_path,
};

const ROOT: &str = "/api/admin";
const FEATURES: &str = "/api/admin/features";
const CAMERA: &str = "/api/admin/camera-detection";
const TEST_CONFIRMATION: &str = "/api/admin/__test";
const CHILD_MOUNTS: [&str; 10] = [
    "/api/admin/users",
    "/api/admin/ads",
    "/api/admin/leaderboards",
    "/api/admin/operations",
    "/api/admin/openai-cameras",
    "/api/admin/notifications",
    "/api/admin/content",
    "/api/admin/tickets",
    "/api/admin/terminal-locations",
    FEATURES,
];

/// The ordinary application auth permits entry into this separate owner check.
pub struct BoundOwnerAdminOptions<'request, T>(BoundOrdinaryOptionsChild<'request, T>);

/// An unassembled admin router retains an explicit owner-authorized continuation.
pub struct VerifiedOwnerAdminOptions<'request, T>(BoundOrdinaryOptionsChild<'request, T>);

impl<'request, T> VerifiedOwnerAdminOptions<'request, T> {
    /// Release the exact request and verified identity only after the owner gate.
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
            user.expect("owner continuation retains application identity"),
            environment,
        )
    }

    /// Settle only the two same-prefix routers installed for development owners.
    pub fn settle_camera<O: BufferedResponseSink>(
        self,
        _drained: DrainedBodyOutput,
        limits: &CameraDiagnosticRateLimits,
        input: OrdinaryApiRateInput,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut O,
    ) -> Result<Option<Self>, OrdinaryTerminalError<O::Error>> {
        use OrdinaryChildOptionsMatch as Match;
        use OrdinaryTerminalError as Error;
        let child = &self.0;
        let request = child.request();
        let ingress = request.ingress();
        // verified owners of any other unresolved shape keep their exact request
        if child.environment() != OrdinaryRuntimeEnvironment::Development {
            return Ok(Some(self));
        }
        let Some(local) = ordinary_options_local_path(ingress.request().target, CAMERA) else {
            return Ok(Some(self));
        };
        let (path, probe) = probe_camera_options(local);
        // preserve unsupported topology before opening local rate accounting
        if matches!(probe, Match::Held) {
            return Ok(Some(self));
        }
        let rate = limits.admit(path, input.partition, input.now_ms, input.partition_digest);
        // neither the second router nor ordinary error normalization can replace a rate refusal
        if let Some(body) = rate.refusal() {
            write_camera_rate_refusal(request, &rate.headers, body, output)
                .map_err(Error::Output)?;
            return Ok(None);
        }
        let matched = match probe {
            // decode captures only once the applicable routers' limiters have admitted
            Match::Matched(_) => match_ordinary_child_options_filtered(
                CAMERA,
                local,
                child.environment(),
                camera_source_filter(path),
            ),
            other => other,
        };
        // retain both limiter observations even when the later camera router misses
        match matched {
            Match::Matched(methods) => write_router_options_with_rates(
                ingress,
                methods,
                request.rate_headers.as_ref(),
                &rate.headers,
                RouterOptionsPrivacy::NoStore,
                output,
            )
            .map_err(Error::Output)?,
            Match::Held => unreachable!("an unchanged router probe cannot become unsupported"),
            fallback @ (Match::Unmatched | Match::InvalidParameter) => {
                let hsts = ingress.selection().strict_transport_security;
                let (_, request, _) = self.0.into_parts();
                let response = finalize_ordinary_options_child_fallback(
                    request,
                    matches!(fallback, Match::InvalidParameter),
                    wsf_status,
                )
                .map_err(Error::Wire)?;
                response
                    .write_with_nested_rates(hsts, &rate.headers, output)
                    .map_err(Error::Output)?;
            }
        }
        Ok(None)
    }
}

/// Select only the canonical endpoints contributed by one installed camera router.
fn camera_source_filter(path: CameraDiagnosticRatePath) -> impl Fn(OrdinaryApiEndpoint) -> bool {
    let source = match path {
        CameraDiagnosticRatePath::OwnerAi => {
            "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@"
        }
        CameraDiagnosticRatePath::OwnerDebugger | CameraDiagnosticRatePath::PublicDebugger => {
            "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@"
        }
    };
    move |endpoint| {
        matches!(endpoint, OrdinaryApiEndpoint::Registered(operation)
        if operation.source.starts_with(source))
    }
}

/// Separate the adjacent routers without decoding captures or combining their methods.
fn probe_camera_options(local: &str) -> (CameraDiagnosticRatePath, OrdinaryChildOptionsMatch) {
    use OrdinaryChildOptionsMatch as Match;
    use OrdinaryRuntimeEnvironment::Development;
    let ai_path = CameraDiagnosticRatePath::OwnerAi;
    let ai = probe_ordinary_child_options_filtered(
        CAMERA,
        local,
        Development,
        camera_source_filter(ai_path),
    );
    // only a miss in the first mounted router reaches the second limiter and router
    if matches!(ai, Match::Unmatched) {
        let path = CameraDiagnosticRatePath::OwnerDebugger;
        let matched = probe_ordinary_child_options_filtered(
            CAMERA,
            local,
            Development,
            camera_source_filter(path),
        );
        (path, matched)
    } else {
        (ai_path, ai)
    }
}

/// Preserve the camera limiter's direct JSON end rather than emitting an API envelope.
fn write_camera_rate_refusal<T, O: BufferedResponseSink>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    rate: &[Draft8Headers],
    body: &[u8],
    output: &mut O,
) -> Result<(), O::Error> {
    let selection = request.ingress().selection();
    let mut cache = selection.cache.headers();
    cache.cache_control = Some("no-store");
    write_buffered_response(
        output,
        BufferedResponseHeaders {
            cache,
            allow_origin: request.cors.origin,
            strict_transport_security: selection.strict_transport_security,
            vary_append: request.cors.vary.as_slice(),
            rate: request.rate_headers.as_ref().as_slice(),
            nested_rate: rate,
            retry_after: None,
            www_authenticate: None,
            robots: None,
            content_disposition: None,
            content_type: Some("application/json; charset=utf-8"),
            x_content_type_options: None,
            additional: &[],
        },
        BufferedPlan {
            status: 429,
            etag: None,
            content_length: ContentLengthPlan::Set(body.len()),
            strip_content_type: false,
            strip_transfer_encoding: false,
            body: Some(body),
        },
    )
}

/// Consume only an administrator child with a successful required JWT handoff.
#[expect(
    clippy::result_large_err,
    reason = "an unselected auth child stays intact without allocation"
)]
pub fn select_owner_admin_options<'request, T>(
    child: BoundOrdinaryOptionsChild<'request, T>,
) -> Result<BoundOwnerAdminOptions<'request, T>, BoundOrdinaryOptionsChild<'request, T>> {
    // neither a different mount nor an anonymous identity can reach the owner service
    if child.mount() != OrdinaryOptionsAuthMount::Admin || child.user().is_none() {
        return Err(child);
    }
    Ok(BoundOwnerAdminOptions(child))
}

impl<'request, T> BoundOwnerAdminOptions<'request, T> {
    /// Run the process-wide owner cache and backend, then settle only proven router results.
    pub async fn settle<E: OwnerIdentityEffects, O: BufferedResponseSink>(
        self,
        _drained: DrainedBodyOutput,
        authorizer: &OwnerAuthorizer,
        effects: &E,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut O,
    ) -> Result<Option<VerifiedOwnerAdminOptions<'request, T>>, OrdinaryTerminalError<O::Error>>
    {
        let Self(child) = self;
        // the second admin no-store middleware runs before checking owner identity
        output
            .set(
                BufferedHeaderName::CacheControl,
                BufferedHeaderValue::Text("no-store"),
            )
            .map_err(OrdinaryTerminalError::Output)?;
        let user = child
            .user()
            .expect("selected admin requires an authenticated user");
        let owner = authorize_owner(authorizer, user, effects).await;
        let request = child.request();
        let ingress = request.ingress();
        let hsts = ingress.selection().strict_transport_security;
        // owner refusals are direct sends, not normalized middleware exceptions
        if let OwnerRouteDecision::Respond(error) = owner {
            let (_, request, _) = child.into_parts();
            let response = finalize_ordinary_options_owner_refusal(request, error, wsf_status)
                .map_err(OrdinaryTerminalError::Wire)?;
            response
                .write(hsts, output)
                .map_err(OrdinaryTerminalError::Output)?;
            return Ok(None);
        }
        use OrdinaryChildOptionsMatch as Match;
        // no verb-specific admin method, confirmation, or data handler is entered here
        match match_admin_options(ingress.request().target, child.environment()) {
            Match::Held => return Ok(Some(VerifiedOwnerAdminOptions(child))),
            Match::Matched(methods) => write_router_options(
                ingress,
                methods,
                request.rate_headers.as_ref(),
                RouterOptionsPrivacy::NoStore,
                output,
            )
            .map_err(OrdinaryTerminalError::Output)?,
            fallback @ (Match::Unmatched | Match::InvalidParameter) => {
                let (_, request, _) = child.into_parts();
                let response = finalize_ordinary_options_child_fallback(
                    request,
                    matches!(fallback, Match::InvalidParameter),
                    wsf_status,
                )
                .map_err(OrdinaryTerminalError::Wire)?;
                response
                    .write(hsts, output)
                    .map_err(OrdinaryTerminalError::Output)?;
            }
        }
        Ok(None)
    }
}

/// Match mounted routers before the legacy parent-only feature routes.
fn match_admin_options(
    target: &str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryChildOptionsMatch {
    use OrdinaryChildOptionsMatch as Match;
    use OrdinaryRuntimeEnvironment as Environment;
    let Some(path) = request_path(target) else {
        return Match::Held;
    };
    let Some(prefix) = path.get(..ROOT.len()) else {
        return Match::Held;
    };
    // only the exact already-authenticated admin root is within this selector
    if !prefix.eq_ignore_ascii_case(ROOT) {
        return Match::Held;
    }
    let suffix = &path[ROOT.len()..];
    // there is no method registered at the admin mount root itself
    if suffix.is_empty() {
        return Match::Unmatched;
    }
    let Some(suffix) = suffix.strip_prefix('/') else {
        return Match::Held;
    };
    let group = suffix
        .split('/')
        .next()
        .expect("split includes empty segment");
    // the adjacent development routers need their process-owned local limiters
    if environment == Environment::Development && group.eq_ignore_ascii_case("camera-detection") {
        return Match::Held;
    }
    let local = &suffix[group.len()..];
    // an exact child mount presents the slash route to its router
    let local = if local.is_empty() { "/" } else { local };
    // confirmation is a POST-specific handler on the parent, never OPTIONS middleware
    if environment == Environment::Test && group.eq_ignore_ascii_case("__test") {
        return match_ordinary_child_options(TEST_CONFIRMATION, local, environment);
    }
    let Some(mount) = CHILD_MOUNTS
        .into_iter()
        .find(|mount| mount[ROOT.len() + 1..].eq_ignore_ascii_case(group))
    else {
        return Match::Unmatched;
    };
    // the features child registers only subpaths and cannot merge with parent's root
    if mount == FEATURES {
        let nested = match_ordinary_child_options_filtered(mount, local, environment, |endpoint| {
            endpoint.template() != FEATURES
        });
        // parent routes use one optional trailing slash, not the child's root alias
        if matches!(nested, Match::Unmatched) && route_path_matches(FEATURES, path) {
            return match_ordinary_child_options_filtered(mount, "/", environment, |endpoint| {
                endpoint.template() == FEATURES
            });
        }
        return nested;
    }
    match_ordinary_child_options(mount, local, environment)
}
