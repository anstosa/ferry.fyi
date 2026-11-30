//! join the reviewed pending snapshot dispatcher to the validated renderer boundary

use super::{
    admission::IsolatedRenderer,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{
        DocumentLoad, DocumentRenderError, ExpectedPublicAd, SnapshotLoadFailure,
        ValidatedDocumentRender, render_selected_document,
    },
    render_request::RenderEnvironment,
    snapshot_fixed_routes::FixedEditorial,
    snapshot_json::AdCampaignCreative,
    snapshot_pending_public_dispatch::{
        PendingPublicSnapshotDispatchError, PendingPublicSnapshotLoaders,
        load_pending_public_snapshot,
    },
};

/// preserve dispatcher and renderer failures
#[derive(Debug, Eq, PartialEq)]
pub enum PendingPublicSnapshotRenderError {
    Dispatch(PendingPublicSnapshotDispatchError),
    Render(DocumentRenderError),
}

/// render one reviewed pending snapshot
pub fn render_pending_public_snapshot<L, R>(
    selected: DocumentLoad<'_>,
    environment: RenderEnvironment<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    editorial: FixedEditorial<'_>,
    correlation_id: &str,
    loaders: &L,
    renderer: &mut R,
) -> Result<ValidatedDocumentRender, PendingPublicSnapshotRenderError>
where
    L: PendingPublicSnapshotLoaders,
    R: IsolatedRenderer,
{
    let expected_ad = selected_ad.as_ref().map(|binding| ExpectedPublicAd {
        placement_key: binding.canonical.placement_key.as_str(),
        creative: binding.creative,
    });
    let mut dispatch_error = None;
    let rendered = render_selected_document(
        selected,
        environment,
        expected_ad,
        correlation_id,
        |request| {
            load_pending_public_snapshot(request, selected_ad, editorial, loaders).map_err(
                |error| {
                    dispatch_error = Some(error);
                    render_failure_for_dispatch(error)
                },
            )
        },
        renderer,
    );
    // preserve owner diagnostics through the existing two-class render seam
    if let Some(error) = dispatch_error {
        return Err(PendingPublicSnapshotRenderError::Dispatch(error));
    }
    rendered.map_err(PendingPublicSnapshotRenderError::Render)
}

/// preserve the owner failure class
fn render_failure_for_dispatch(error: PendingPublicSnapshotDispatchError) -> SnapshotLoadFailure {
    match error {
        PendingPublicSnapshotDispatchError::Owner { failure, .. } => failure,
        PendingPublicSnapshotDispatchError::AdBinding
        | PendingPublicSnapshotDispatchError::MalformedAdmission
        | PendingPublicSnapshotDispatchError::Unsupported(_) => SnapshotLoadFailure::Integrity,
    }
}
