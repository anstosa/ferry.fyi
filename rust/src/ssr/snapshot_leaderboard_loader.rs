//! Load one admitted leaderboard route from exact public read ports.

use crate::contract::{Leaderboard, LeaderboardPeriod};

use super::{
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    render_request::RenderOrigin,
    route_match::{CanonicalResolution, ParsedPublicUrl, classify_public_route_pure},
    snapshot_leaderboard_document::{LeaderboardDocumentInput, produce_leaderboard_document},
    snapshot_leaderboard_sources::{
        HeldLeaderboardSources, LeaderboardEntityKind, LeaderboardPublicContent,
        LeaderboardTerminalSummary, LeaderboardVesselSummary, SelectedLeaderboardEntity,
    },
    snapshot_scalars::MAX_JAVASCRIPT_DATE_MILLIS,
};

/// Borrow one adapter-owned public content result without extending its lifetime.
pub trait LeaderboardContentRead {
    /// Use the exact content fields retained by the source adapter.
    fn with_public_value<T>(&self, use_value: impl FnOnce(LeaderboardPublicContent<'_>) -> T) -> T;
}

/// Borrow one adapter-owned terminal directory in its original object order.
pub trait LeaderboardTerminalsRead {
    /// Use terminal records with their original JavaScript property keys.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardTerminalSummary<'_>]) -> T,
    ) -> T;
}

/// Borrow one adapter-owned vessel directory in its original object order.
pub trait LeaderboardVesselsRead {
    /// Use vessel records with their original JavaScript property keys.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardVesselSummary<'_>]) -> T,
    ) -> T;
}

/// Borrow one privacy-filtered leaderboard returned for the exact request.
pub trait LeaderboardResultRead {
    /// Use the adapter-owned leaderboard without cloning its rank collection.
    fn with_public_value<T>(&self, use_value: impl FnOnce(&Leaderboard) -> T) -> T;
}

/// Exact detail query issued only after the requested entity record exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardReadRequest<'a> {
    pub entity_id: &'a str,
    pub kind: LeaderboardEntityKind,
    pub period: LeaderboardPeriod,
}

/// Hide transient public-source diagnostics from the snapshot boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardSourceUnavailable;

/// Public leaderboard ports in their exact source invocation sequence.
pub trait LeaderboardSnapshotServices {
    type Content: LeaderboardContentRead;
    type Terminals: LeaderboardTerminalsRead;
    type Vessels: LeaderboardVesselsRead;
    type Leaderboard: LeaderboardResultRead;

    /// Read anonymous feature consent before any other leaderboard source.
    fn read_leaderboards_enabled(&self) -> Result<bool, LeaderboardSourceUnavailable>;

    /// Read public notices and indexing consent after the feature is enabled.
    fn read_content(&self) -> Result<Self::Content, LeaderboardSourceUnavailable>;

    /// Read the terminal object only when the selected route requires it.
    fn read_terminals(&self) -> Result<Self::Terminals, LeaderboardSourceUnavailable>;

    /// Read the vessel object only when the selected route requires it.
    fn read_vessels(&self) -> Result<Self::Vessels, LeaderboardSourceUnavailable>;

    /// Read one all-time privacy-filtered detail after entity selection.
    fn read_leaderboard(
        &self,
        request: LeaderboardReadRequest<'_>,
    ) -> Result<Self::Leaderboard, LeaderboardSourceUnavailable>;
}

/// Closed leaderboard route selected before the first source effect.
#[derive(Clone, Copy)]
enum AdmittedLeaderboardRoute<'a> {
    Index,
    Terminal(&'a str),
    Vessel(&'a str),
}

/// Immutable admission retained across the sequential source reads.
#[derive(Clone, Copy)]
struct AdmittedLeaderboard<'a> {
    fixed_clock_millis: i64,
    plan: &'a PublicDocumentPlan,
    route: AdmittedLeaderboardRoute<'a>,
}

/// Load one exact leaderboard snapshot without ads, renderer work or runtime I/O.
pub fn load_leaderboard_snapshot<S: LeaderboardSnapshotServices>(
    request: SnapshotLoad<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_leaderboard(request)?;
    let enabled = services
        .read_leaderboards_enabled()
        .map_err(source_unavailable)?;
    // the disabled branch publishes canonical empty data without any other read
    if !enabled {
        return finish_document(&admitted, HeldLeaderboardSources::Disabled);
    }
    let content = services.read_content().map_err(source_unavailable)?;
    content.with_public_value(|content| {
        // each route family owns a distinct ordered read sequence
        match admitted.route {
            AdmittedLeaderboardRoute::Index => load_index(&admitted, content, services),
            AdmittedLeaderboardRoute::Terminal(entity_id) => {
                load_terminal_detail(&admitted, content, entity_id, services)
            }
            AdmittedLeaderboardRoute::Vessel(entity_id) => {
                load_vessel_detail(&admitted, content, entity_id, services)
            }
        }
    })
}

/// Validate route, origin, clock and source ownership before the feature read.
fn admit_leaderboard(
    request: SnapshotLoad<'_>,
) -> Result<AdmittedLeaderboard<'_>, SnapshotLoadFailure> {
    // adjacent loaders and neutral not-found documents own no leaderboard effects
    let DocumentLoad::Public(plan) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &plan.matched;
    // unsupported public routes dispatch elsewhere without sampling the feature
    let route = match matched.route.id {
        "leaderboards" => AdmittedLeaderboardRoute::Index,
        "leaderboards-terminal" => AdmittedLeaderboardRoute::Terminal(
            matched
                .params
                .terminal_id
                .as_deref()
                .ok_or(SnapshotLoadFailure::Integrity)?,
        ),
        "leaderboards-vessel" => AdmittedLeaderboardRoute::Vessel(
            matched
                .params
                .vessel_id
                .as_deref()
                .ok_or(SnapshotLoadFailure::Integrity)?,
        ),
        _ => return Err(SnapshotLoadFailure::Unavailable),
    };
    let resolution = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.route_path,
            raw_search: "",
        },
        None,
    );
    // only the exact canonical eligible route can authorize source effects
    let expected = match resolution {
        CanonicalResolution::Eligible(expected) => Some(expected),
        CanonicalResolution::Private(_)
        | CanonicalResolution::Redirect { .. }
        | CanonicalResolution::Unknown => None,
    };
    let origin = request
        .canonical_url
        .strip_suffix(&matched.canonical_path)
        .and_then(|value| RenderOrigin::from_normalized(value).ok())
        .map(RenderOrigin::host_profile);
    // all detached admission state must fail before the feature read
    if plan.host != HostProfile::FerryFyi
        || plan.ad_placement_binding.is_some()
        || expected.as_ref() != Some(matched)
        || !matched.query.query_key().0.is_empty()
        || origin != Some(plan.host)
        || request.rendered_at_ms > MAX_JAVASCRIPT_DATE_MILLIS as u64
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    Ok(AdmittedLeaderboard {
        fixed_clock_millis,
        plan,
        route,
    })
}

/// Read the index terminal directory before its independent vessel directory.
fn load_index<S: LeaderboardSnapshotServices>(
    admitted: &AdmittedLeaderboard<'_>,
    content: LeaderboardPublicContent<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals.with_public_values(|terminals| {
        let vessels = services.read_vessels().map_err(source_unavailable)?;
        vessels.with_public_values(|vessels| {
            finish_document(
                admitted,
                HeldLeaderboardSources::Index {
                    content,
                    terminals,
                    vessels,
                },
            )
        })
    })
}

/// Select one exact terminal property before issuing its all-time query.
fn load_terminal_detail<S: LeaderboardSnapshotServices>(
    admitted: &AdmittedLeaderboard<'_>,
    content: LeaderboardPublicContent<'_>,
    entity_id: &str,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let directory = services.read_terminals().map_err(source_unavailable)?;
    directory.with_public_values(|records| {
        let entity = terminal_by_key(records, entity_id)?;
        load_detail(
            admitted,
            content,
            SelectedLeaderboardEntity {
                id: entity_id,
                kind: LeaderboardEntityKind::Terminal,
                label: entity.name,
            },
            services,
        )
    })
}

/// Select one exact vessel property before issuing its all-time query.
fn load_vessel_detail<S: LeaderboardSnapshotServices>(
    admitted: &AdmittedLeaderboard<'_>,
    content: LeaderboardPublicContent<'_>,
    entity_id: &str,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let directory = services.read_vessels().map_err(source_unavailable)?;
    directory.with_public_values(|records| {
        let entity = vessel_by_key(records, entity_id)?;
        load_detail(
            admitted,
            content,
            SelectedLeaderboardEntity {
                id: entity_id,
                kind: LeaderboardEntityKind::Vessel,
                label: entity.name,
            },
            services,
        )
    })
}

/// Hold the selected directory label while the exact leaderboard result settles.
fn load_detail<S: LeaderboardSnapshotServices>(
    admitted: &AdmittedLeaderboard<'_>,
    content: LeaderboardPublicContent<'_>,
    entity: SelectedLeaderboardEntity<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let leaderboard = services
        .read_leaderboard(LeaderboardReadRequest {
            entity_id: entity.id,
            kind: entity.kind,
            period: LeaderboardPeriod::All,
        })
        .map_err(source_unavailable)?;
    leaderboard.with_public_value(|leaderboard| {
        finish_document(
            admitted,
            HeldLeaderboardSources::Detail {
                content,
                entity,
                leaderboard,
            },
        )
    })
}

/// Require one unambiguous terminal object property with the requested key.
fn terminal_by_key<'a>(
    records: &'a [LeaderboardTerminalSummary<'a>],
    entity_id: &str,
) -> Result<&'a LeaderboardTerminalSummary<'a>, SnapshotLoadFailure> {
    let mut candidates = records
        .iter()
        .filter(|record| record.source_key == entity_id);
    let selected = candidates.next().ok_or(SnapshotLoadFailure::Unavailable)?;
    // duplicate keys cannot exist in the source JavaScript object
    if candidates.next().is_some() {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(selected)
}

/// Require one unambiguous vessel object property with the requested key.
fn vessel_by_key<'a>(
    records: &'a [LeaderboardVesselSummary<'a>],
    entity_id: &str,
) -> Result<&'a LeaderboardVesselSummary<'a>, SnapshotLoadFailure> {
    let mut candidates = records
        .iter()
        .filter(|record| record.source_key == entity_id);
    let selected = candidates.next().ok_or(SnapshotLoadFailure::Unavailable)?;
    // duplicate keys cannot exist in the source JavaScript object
    if candidates.next().is_some() {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(selected)
}

/// Compose held typed values through the accepted one-pass whole producer.
fn finish_document(
    admitted: &AdmittedLeaderboard<'_>,
    held: HeldLeaderboardSources<'_>,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    produce_leaderboard_document(LeaderboardDocumentInput {
        held,
        plan: admitted.plan,
        rendered_at_millis: admitted.fixed_clock_millis,
    })
    .map(|document| document.into_loaded_snapshot())
    .map_err(|_| SnapshotLoadFailure::Integrity)
}

/// Map one missing public source without manufacturing empty or stale data.
fn source_unavailable(_: LeaderboardSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}
