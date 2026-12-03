//! Own the admitted Today source and serialization path before the Node renderer.

use super::{
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    render_request::RenderOrigin,
    snapshot_home::HomeNotices,
    snapshot_schedule_projection::{ScheduleResponseProjectionInput, project_schedule_response},
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, TerminalProjectionError, TerminalProjectionOutcome,
        TerminalProjectionSource, project_terminal_source,
    },
    snapshot_today::{
        REVIEWED_PACIFIC_END_MILLIS, REVIEWED_PACIFIC_START_MILLIS, TodayScheduleRequest,
        TodaySnapshotPlanError, TodayTerminalIdentity, TodayWsfStatus, plan_today_load,
        validate_today_profile,
    },
    snapshot_today_document::{
        TodayDocumentError, TodayDocumentSources, TodayScheduleData, produce_today_document,
    },
};

/// A public schedule result transported from the selected source, not fabricated data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TodayScheduleRead<'a> {
    Available(Result<ScheduleResponseProjectionInput<'a>, TodayScheduleMalformedAvailable>),
    NotFound,
    Refreshing,
    Warming,
}

/// Name one required schedule field that cannot cross the typed public shape.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayScheduleMalformedField {
    CrossingDriveUpCapacity,
    CrossingHasDriveUp,
    CrossingHasReservations,
    CrossingIsCancelled,
    CrossingTotalCapacity,
    VesselVehicleCapacity,
}

/// Preserve whether the actual required field was absent or explicitly null.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayScheduleMalformedState {
    Missing,
    Null,
}

/// Retain exact malformed available evidence until its source is projected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayScheduleMalformedAvailable {
    pub field: TodayScheduleMalformedField,
    pub slot_index: usize,
    pub state: TodayScheduleMalformedState,
}

/// Public values settled together by the current and next schedule/WSF/notices group.
pub struct TodayGroupView<'a> {
    pub current: TodayScheduleRead<'a>,
    pub next: TodayScheduleRead<'a>,
    pub notices: HomeNotices<'a>,
    pub wsf: TodayWsfStatus,
}

/// Borrow an owned group from its adapter without copying any schedule collections.
pub trait TodayGroupRead {
    /// Borrow all resolved or explicitly absent public values.
    fn with_values<T>(&self, use_values: impl FnOnce(TodayGroupView<'_>) -> T) -> T;
}

/// Borrow the exact raw identities selected from one terminal-directory read.
#[derive(Clone, Copy, Debug)]
pub struct TodayTerminalSelectionIdentity<'a> {
    pub mate_id: &'a str,
    pub mate_ids: &'a [&'a str],
    pub terminal_id: &'a str,
}

/// Borrow both selected terminal projection sources after the source group settles.
#[derive(Clone, Copy, Debug)]
pub struct TodayTerminalProjectionView<'a> {
    pub mate: TerminalProjectionSource<'a>,
    pub terminal: TerminalProjectionSource<'a>,
}

/// Keep terminal source loss distinct from malformed retained source state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayTerminalReadFailure {
    SourceUnavailable,
    Integrity,
}

/// Keep the selected actual handles private while separating lookup from projection.
pub trait TodayTerminalRead {
    /// Borrow the stable terminal-five selection before any companion source starts.
    fn with_identity<T>(
        &self,
        use_identity: impl FnOnce(TodayTerminalSelectionIdentity<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure>;

    /// Project mate then terminal only after all four companion reads settle.
    fn with_projected<T>(
        &self,
        use_values: impl FnOnce(TodayTerminalProjectionView<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure>;
}

/// Hide unavailable store and converter diagnostics from the public error boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodaySourceUnavailable;

/// Named read handles minted before the source group is permitted to settle.
pub struct TodayPendingReads<S, W, N> {
    pub current: S,
    pub next: S,
    pub wsf: W,
    pub notices: N,
}

/// Separate a complete group from the survivor custody of a rejected group.
pub enum TodaySettlement<G, D> {
    Complete(G),
    Failed(D),
}

/// Exact Today source adapter: independently start every source before joining.
pub trait TodaySnapshotServices {
    type Terminals: TodayTerminalRead;
    type Group: TodayGroupRead;
    type ScheduleRead;
    type WsfRead;
    type NoticesRead;
    type FailedDrain;

    /// Resolve the real public terminal collection before schedule arguments exist.
    fn read_terminals(&self) -> Result<Self::Terminals, TodaySourceUnavailable>;

    /// Start one schedule now and retain startup failures in the returned handle.
    fn start_schedule(&self, request: TodayScheduleRequest<'_>) -> Self::ScheduleRead;

    /// Start the public WSF read without awaiting any schedule handle.
    fn start_wsf(&self) -> Self::WsfRead;

    /// Start the public notices read without awaiting any other handle.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Join the already-started effects; the adapter owns first-rejection timing.
    fn settle_today_group(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<Self::Group, Self::FailedDrain>;

    /// Retain surviving started handlers after first rejection without waiting or cancellation.
    fn retain_failed_today_group(&self, drain: Self::FailedDrain);

    /// Return the original source process's default-zone offset for a near-clip epoch.
    fn schedule_source_offset_minutes(
        &self,
        epoch_millis: i64,
    ) -> Result<i32, TodaySourceUnavailable>;

    /// Convert only the reviewed public terminal text fields using original options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, TodaySourceUnavailable>;
}

/// Load the exact admitted route with no Node-side source composition or ad lookup.
pub fn load_today_route_snapshot<S: TodaySnapshotServices>(
    request: SnapshotLoad<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let DocumentLoad::Public(document) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &document.matched;
    // adjacent modes must never sample the Today sources
    if matched.route.id != "today" {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let profile = validate_today_profile(matched.route, document.host)
        .map_err(|_| SnapshotLoadFailure::Integrity)?;
    let clock =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    // fail closed on any detached or unsupported admission before store effects
    if !(REVIEWED_PACIFIC_START_MILLIS..REVIEWED_PACIFIC_END_MILLIS).contains(&clock)
        || document.ad_placement_binding.is_some()
        || matched.canonical_path != profile.canonical_path
        || matched.route_path != "/today"
        || !matched.query.query_key().0.is_empty()
        || matched.params != Default::default()
        || matched.params_json != "{}"
        || request
            .canonical_url
            .strip_suffix(profile.canonical_path)
            .and_then(|origin| RenderOrigin::from_normalized(origin).ok())
            .map(RenderOrigin::host_profile)
            != Some(document.host)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals
        .with_identity(|identity| {
            load_selected_today(document, clock, identity, &terminals, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Start and settle every companion read before projecting the selected terminal pair.
fn load_selected_today<S: TodaySnapshotServices>(
    document: &super::document_admission::PublicDocumentPlan,
    clock: i64,
    identity: TodayTerminalSelectionIdentity<'_>,
    terminals: &S::Terminals,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let empty_mates = [];
    let identities = [
        TodayTerminalIdentity {
            id: identity.terminal_id,
            mate_ids: identity.mate_ids,
        },
        TodayTerminalIdentity {
            id: identity.mate_id,
            mate_ids: &empty_mates,
        },
    ];
    let plan = plan_today_load(document.matched.route, document.host, clock, &identities)
        .map_err(plan_failure)?;
    // the directory owner must retain the same preferred mate chosen by the pure plan.
    if plan.terminal_id != identity.terminal_id || plan.mate_id != identity.mate_id {
        return Err(SnapshotLoadFailure::Integrity);
    }
    // start all four operations in source invocation order even if one read already failed
    let current = services.start_schedule(plan.current_schedule_request());
    let next = services.start_schedule(plan.next_schedule_request());
    let wsf = services.start_wsf();
    let notices = services.start_notices();
    let settled = match services.settle_today_group(TodayPendingReads {
        current,
        next,
        wsf,
        notices,
    }) {
        TodaySettlement::Complete(group) => group,
        TodaySettlement::Failed(drain) => {
            // transfer survivor custody after all four starts without claiming cancellation
            services.retain_failed_today_group(drain);
            return Err(SnapshotLoadFailure::Unavailable);
        }
    };
    settled.with_values(|group| {
        terminals
            .with_projected(|selected| finish_today(document, &plan, selected, group, services))
            .map_err(terminal_read_failure)?
            .ok_or(SnapshotLoadFailure::Unavailable)?
    })
}

/// Project settled Today values in actual mate, terminal, schedule, and document order.
fn finish_today<S: TodaySnapshotServices>(
    document: &super::document_admission::PublicDocumentPlan,
    plan: &super::snapshot_today::TodayLoadPlan<'_>,
    selected: TodayTerminalProjectionView<'_>,
    group: TodayGroupView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    // selected handles must retain the same identities through settlement
    if selected.terminal.identity().id != plan.terminal_id
        || selected.mate.identity().id != plan.mate_id
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let current_preferred_mate = selected
        .terminal
        .mates()
        .and_then(|mates| {
            mates
                .iter()
                .find(|mate| mate.id == "10" || mate.id == "246")
                .or_else(|| mates.first())
        })
        .map(|mate| mate.id);
    // a changed live mate list cannot detach route projection from the settled requests
    if current_preferred_mate != Some(plan.mate_id) {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &plan.service_day, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &plan.service_day, convert)
        .map_err(terminal_failure)?;
    let current = project_schedule(group.current)?;
    let next = project_schedule(group.next)?;
    // malformed raw terminal shape settles only after all actual companion source work.
    let mate = require_complete_terminal(mate)?;
    let terminal = require_complete_terminal(terminal)?;
    let snapshot = produce_today_document(
        document.matched.route,
        plan,
        TodayDocumentSources {
            current,
            mate: &mate,
            next,
            notices: group.notices,
            terminal: &terminal,
            wsf: group.wsf,
        },
        |millis| {
            services
                .schedule_source_offset_minutes(millis)
                .map_err(|_| TodayDocumentError::SourceTimezoneUnavailable)
        },
    )
    .map_err(|error| match error {
        TodayDocumentError::SourceTimezoneUnavailable => SnapshotLoadFailure::Unavailable,
        _ => SnapshotLoadFailure::Integrity,
    })?;
    Ok(LoadedPublicSnapshot::from_validated(
        document.matched.clone(),
        snapshot,
    ))
}

/// Preserve exact available payloads, and never generate defaults for unavailable data.
fn project_schedule(
    input: TodayScheduleRead<'_>,
) -> Result<TodayScheduleData<'_>, SnapshotLoadFailure> {
    Ok(match input {
        TodayScheduleRead::Available(Ok(input)) => project_schedule_response(input)
            .map(TodayScheduleData::Available)
            .map_err(|_| SnapshotLoadFailure::Integrity)?,
        TodayScheduleRead::Available(Err(_)) => return Err(SnapshotLoadFailure::Integrity),
        TodayScheduleRead::NotFound => TodayScheduleData::NotFound,
        TodayScheduleRead::Refreshing => TodayScheduleData::Refreshing,
        TodayScheduleRead::Warming => TodayScheduleData::Warming,
    })
}

/// Materialize only complete terminal shape after every owned source has settled.
fn require_complete_terminal(
    outcome: TerminalProjectionOutcome<'_>,
) -> Result<super::snapshot_terminal_projection::ProjectedTerminal<'_>, SnapshotLoadFailure> {
    outcome
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)
}

/// Preserve actual terminal selection loss separately from malformed held structure.
fn terminal_read_failure(error: TodayTerminalReadFailure) -> SnapshotLoadFailure {
    match error {
        TodayTerminalReadFailure::SourceUnavailable => SnapshotLoadFailure::Unavailable,
        TodayTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Hide provider or group read failures without manufacturing a successful source.
fn source_unavailable(_: TodaySourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Distinguish missing source results from an inconsistent admitted route or record.
fn plan_failure(error: TodaySnapshotPlanError) -> SnapshotLoadFailure {
    match error {
        TodaySnapshotPlanError::MissingMate
        | TodaySnapshotPlanError::MissingMateIdentity
        | TodaySnapshotPlanError::MissingTerminal => SnapshotLoadFailure::Unavailable,
        _ => SnapshotLoadFailure::Integrity,
    }
}

/// Treat converter loss as a transient route failure and malformed record facts as integrity failures.
fn terminal_failure(error: TerminalProjectionError<TodaySourceUnavailable>) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        _ => SnapshotLoadFailure::Integrity,
    }
}
