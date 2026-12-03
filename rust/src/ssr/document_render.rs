//! Route admitted public documents through the existing validated IPC seam.

use super::{
    admission::{AdmissionError, IsolatedRenderer, validate_snapshot_for_match},
    document_admission::{NotFoundDocumentPlan, PublicDocumentPlan},
    render_request::{CanonicalRenderTarget, RenderEnvelopeError, RenderEnvironment},
    route_match::{PublicRouteMatch, PublicSsrSourceKey},
    snapshot_identity::{RouteKind, SnapshotIdentityError, validate_loader_route_identity},
    snapshot_json::{
        AdCampaignCreative, OwnedValidatedSnapshot, ValidatedSnapshotIdentity,
        validate_snapshot_json,
    },
    supervisor::RenderReply,
};

/// A private or disabled marker cannot be a snapshot load.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentLoad<'a> {
    NotFound(&'a NotFoundDocumentPlan),
    Public(&'a PublicDocumentPlan),
}

/// Retain response classification separately from the renderer result bytes.
#[derive(Debug, Eq, PartialEq)]
pub enum SelectedDocumentRender {
    NotFound(RenderReply),
    Public(RenderReply),
}

/// Couple renderer bytes to the cache decision derived from their validated snapshot.
#[derive(Debug, Eq, PartialEq)]
pub struct ValidatedDocumentRender {
    reply: SelectedDocumentRender,
    cacheable: bool,
}

impl ValidatedDocumentRender {
    /// Borrow the selected reply without changing its source classification.
    pub fn reply(&self) -> &SelectedDocumentRender {
        &self.reply
    }

    /// Use only the checked snapshot; the loader cannot override retention policy.
    pub fn is_cacheable(&self) -> bool {
        self.cacheable
    }
}

/// Send only already-normalized route identity and the fixed attempt clock to the loader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapshotLoad<'a> {
    pub selected: DocumentLoad<'a>,
    pub canonical_url: &'a str,
    pub rendered_at_ms: u64,
}

/// The loader owns its snapshot but cannot supply an outer renderer request.
#[derive(Debug, PartialEq)]
pub struct LoadedPublicSnapshot {
    loaded_match: PublicRouteMatch,
    snapshot_json: Vec<u8>,
    validation: Option<ValidatedSnapshotIdentity>,
}

impl LoadedPublicSnapshot {
    /// Carry bytes from an untrusted loader until structural validation.
    pub fn from_json(loaded_match: PublicRouteMatch, snapshot_json: Vec<u8>) -> Self {
        Self {
            loaded_match,
            snapshot_json,
            validation: None,
        }
    }

    /// Reuse structural validation only when the scanner owns the same immutable bytes.
    pub fn from_validated(
        loaded_match: PublicRouteMatch,
        snapshot: OwnedValidatedSnapshot,
    ) -> Self {
        let (snapshot_json, identity) = snapshot.into_parts();
        Self {
            loaded_match,
            snapshot_json,
            validation: Some(identity),
        }
    }
}

/// The already chosen serving state, not derived from loader output.
#[derive(Clone, Copy, Debug)]
pub struct ExpectedPublicAd<'a> {
    pub placement_key: &'a str,
    pub creative: Option<&'a AdCampaignCreative>,
}

/// Retain the real loader-versus-integrity distinction without an error payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotLoadFailure {
    Unavailable,
    Integrity,
}

/// Distinguish unsafe render environment inputs from existing snapshot failures.
#[derive(Debug, Eq, PartialEq)]
pub enum DocumentRenderError {
    Admission(AdmissionError),
    Envelope(RenderEnvelopeError),
    SnapshotLoad(SnapshotLoadFailure),
}

impl From<AdmissionError> for DocumentRenderError {
    /// Preserve the already-sanitized admission error class.
    fn from(error: AdmissionError) -> Self {
        Self::Admission(error)
    }
}

impl From<RenderEnvelopeError> for DocumentRenderError {
    /// Preserve envelope diagnostics without retaining request data.
    fn from(error: RenderEnvelopeError) -> Self {
        Self::Envelope(error)
    }
}

/// Validate current route identity and snapshot bytes before invoking the renderer once.
pub fn render_selected_document<L, R>(
    selected: DocumentLoad<'_>,
    environment: RenderEnvironment<'_>,
    expected_ad: Option<ExpectedPublicAd<'_>>,
    correlation_id: &str,
    load: L,
    renderer: &mut R,
) -> Result<ValidatedDocumentRender, DocumentRenderError>
where
    L: FnOnce(SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>,
    R: IsolatedRenderer,
{
    let (host, matched, not_found) = match selected {
        DocumentLoad::NotFound(plan) if plan.matched.route.kind == RouteKind::NotFound => {
            (plan.host, &plan.matched, true)
        }
        DocumentLoad::Public(plan)
            if matches!(
                plan.matched.route.kind,
                RouteKind::Static | RouteKind::Dynamic
            ) =>
        {
            (plan.host, &plan.matched, false)
        }
        // don't let an internal type mismatch reach the loader or renderer
        _ => return Err(AdmissionError::Identity(SnapshotIdentityError::LoaderRoute).into()),
    };
    // neutral 404 loads and renders never retain the attempted URL or query
    let (path, query) = if not_found {
        (NotFoundDocumentPlan::LOAD_PATH, "")
    } else {
        (matched.canonical_path.as_str(), matched.query.query_key().0)
    };
    let selected_placement = match selected {
        DocumentLoad::Public(plan) => plan
            .ad_placement_binding
            .as_ref()
            .map(|binding| binding.placement_key.as_str()),
        DocumentLoad::NotFound(_) => None,
    };
    // require the authoritative selection when the route declares an ad source
    let requires_ad = matched
        .route
        .required_sources
        .contains(&PublicSsrSourceKey::Ad);
    if requires_ad != selected_placement.is_some()
        || expected_ad.map(|ad| ad.placement_key) != selected_placement
        || expected_ad.is_some_and(|ad| {
            ad.creative
                .is_some_and(|creative| creative.placement_key != ad.placement_key)
        })
    {
        return Err(AdmissionError::Identity(SnapshotIdentityError::AdServingBinding).into());
    }
    let target = CanonicalRenderTarget::prepare(environment, host, path, query, correlation_id)?;
    let loaded = load(SnapshotLoad {
        selected,
        canonical_url: target.request_url(),
        rendered_at_ms: environment.rendered_at_ms,
    })
    .map_err(DocumentRenderError::SnapshotLoad)?;
    validate_loader_route_identity(&matched.identity(), &loaded.loaded_match.identity())
        .map_err(AdmissionError::Identity)?;
    let identity = match loaded.validation {
        Some(identity) => identity,
        None => {
            validate_snapshot_json(&loaded.snapshot_json).map_err(AdmissionError::SnapshotJson)?
        }
    };
    validate_snapshot_for_match(host, matched, &identity)?;
    // loader-produced placement and full public creative must be that same selection
    let supplied = identity
        .ad()
        .map(|ad| (ad.placement_key.as_str(), ad.creative.as_ref()));
    let expected = expected_ad.map(|ad| (ad.placement_key, ad.creative));
    if supplied != expected {
        return Err(AdmissionError::Identity(SnapshotIdentityError::AdServingBinding).into());
    }
    let request = target.serialize(&loaded.snapshot_json)?;
    let reply = renderer
        .render_isolated(correlation_id, &request)
        .map_err(AdmissionError::Renderer)?;
    Ok(ValidatedDocumentRender {
        reply: if not_found {
            SelectedDocumentRender::NotFound(reply)
        } else {
            SelectedDocumentRender::Public(reply)
        },
        cacheable: identity.is_cacheable(),
    })
}
