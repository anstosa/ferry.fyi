//! Shared validation and renderer contract for isolated SSR admission.

use super::document_cache::HostProfile;
use super::route_match::PublicRouteMatch;
use super::snapshot_identity::{
    SnapshotIdentityError, validate_not_found_snapshot_identity, validate_snapshot_identity,
};
use super::snapshot_json::{SnapshotJsonError, ValidatedSnapshotIdentity, validate_route_snapshot};
use super::supervisor::restart::{ProvisionalRestartingRenderer, SharedProvisionalRenderer};
use super::supervisor::{ProvisionalFixtureRendererSupervisor, RenderReply, SupervisorError};

/// Safe admission failures that never expose loader, snapshot, or renderer bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    Identity(SnapshotIdentityError),
    Load,
    SnapshotJson(SnapshotJsonError),
    Renderer(SupervisorError),
}

/// Minimal serial renderer seam implemented by the bounded fixture supervisor.
pub trait IsolatedRenderer {
    /// Sends one already prepared canonical render request.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError>;
}

impl IsolatedRenderer for ProvisionalFixtureRendererSupervisor {
    /// Delegates to the supervisor's bounded one-in-flight exchange.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.render(correlation_id, render_input_json)
    }
}

impl IsolatedRenderer for ProvisionalRestartingRenderer {
    /// Shares the existing fallback boundary without starting a process for a request.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.render(correlation_id, render_input_json)
    }
}

impl IsolatedRenderer for SharedProvisionalRenderer {
    /// Use the shared port without waiting for any other fixture exchange.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        SharedProvisionalRenderer::render(self, correlation_id, render_input_json)
    }
}

/// Check the separate neutral 404 and ordinary route identities before rendering.
pub(super) fn validate_snapshot_for_match(
    host: HostProfile,
    matched: &PublicRouteMatch,
    wire_identity: &ValidatedSnapshotIdentity,
) -> Result<(), AdmissionError> {
    // request-neutral 404 work uses its separate exact identity assertion
    if matched.route.kind == super::snapshot_identity::RouteKind::NotFound {
        validate_not_found_snapshot_identity(host, &wire_identity.as_not_found_identity())
            .map_err(AdmissionError::Identity)?;
    } else {
        validate_snapshot_identity(
            host,
            &matched.identity(),
            &wire_identity.as_snapshot_identity(),
        )
        .map_err(AdmissionError::Identity)?;
    }
    validate_route_snapshot(matched.route, wire_identity).map_err(AdmissionError::SnapshotJson)
}
