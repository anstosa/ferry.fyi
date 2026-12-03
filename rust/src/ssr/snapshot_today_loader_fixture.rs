//! Exercise the real typed Today loader and validated renderer handoff without a process.

use std::cell::RefCell;

use super::{
    Scenario,
    admission::IsolatedRenderer,
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure, render_selected_document},
    render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin},
    route_match::{ParsedPublicUrl, match_public_ssr_route},
    scenario,
    snapshot_home::{HomeAnnouncement, HomeNotices},
    snapshot_schedule_projection::{
        OptionalNumber, PublicScheduleProjectionInput, ScheduleResponseProjectionInput,
    },
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, TerminalIdentity, TerminalProjectionSource,
    },
    snapshot_today::{
        TodayScheduleRequest, TodayScheduleStatus, TodayTerminalIdentity, TodayWsfStatus,
    },
    snapshot_today_loader::{
        TodayGroupRead, TodayGroupView, TodayPendingReads, TodayScheduleRead, TodaySettlement,
        TodaySnapshotServices, TodaySourceUnavailable, TodayTerminalProjectionView,
        TodayTerminalRead, TodayTerminalReadFailure, TodayTerminalSelectionIdentity,
        load_today_route_snapshot,
    },
    supervisor::{RenderReply, SupervisorError},
    terminal_input, terminals,
};

struct TerminalFixture<'a> {
    records: [TodayTerminalIdentity<'static>; 4],
    mates: Vec<TerminalIdentity<'static>>,
    trace: &'a RefCell<Vec<String>>,
    missing_mate: bool,
}

impl TodayTerminalRead for TerminalFixture<'_> {
    /// Select terminal five and the exact preferred top-level mate before source starts.
    fn with_identity<T>(
        &self,
        use_identity: impl FnOnce(TodayTerminalSelectionIdentity<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        self.trace.borrow_mut().push("terminal:5".into());
        let Some(terminal) = self.records.iter().find(|row| row.id == "5") else {
            return Ok(None);
        };
        let Some(mate_id) = terminal
            .mate_ids
            .iter()
            .copied()
            .find(|id| *id == "10" || *id == "246")
            .or_else(|| terminal.mate_ids.first().copied())
        else {
            return Ok(None);
        };
        self.trace.borrow_mut().push(format!("terminal:{mate_id}"));
        // a disappearing mate must stop before the group adapter
        if self.missing_mate || !self.records.iter().any(|row| row.id == mate_id) {
            return Ok(None);
        }
        Ok(Some(use_identity(TodayTerminalSelectionIdentity {
            mate_id,
            mate_ids: terminal.mate_ids,
            terminal_id: terminal.id,
        })))
    }

    /// Build mate then terminal only after the group adapter has settled.
    fn with_projected<T>(
        &self,
        use_values: impl FnOnce(TodayTerminalProjectionView<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        let Some(terminal) = self.records.iter().find(|row| row.id == "5") else {
            return Ok(None);
        };
        let Some(mate_id) = terminal
            .mate_ids
            .iter()
            .copied()
            .find(|id| *id == "10" || *id == "246")
            .or_else(|| terminal.mate_ids.first().copied())
        else {
            return Ok(None);
        };
        // projection cannot revive a mate that disappeared after identity selection
        if self.missing_mate || !self.records.iter().any(|row| row.id == mate_id) {
            return Ok(None);
        }
        Ok(Some(use_values(TodayTerminalProjectionView {
            mate: TerminalProjectionSource::Complete(terminal_input(mate_id, &[])),
            terminal: TerminalProjectionSource::Complete(terminal_input(
                terminal.id,
                self.mates.as_slice(),
            )),
        })))
    }
}

struct ScheduleFixture {
    date: String,
    key: String,
    mate: String,
    terminal: String,
}

impl ScheduleFixture {
    /// Keep the exact source arguments needed after the fixture group settles.
    fn from_request(request: TodayScheduleRequest<'_>) -> Self {
        Self {
            date: request.date.to_owned(),
            key: format!(
                "{}-{}-{}",
                request.departing_id, request.arriving_id, request.date
            ),
            mate: request.arriving_id.to_owned(),
            terminal: request.departing_id.to_owned(),
        }
    }

    /// Supply typed available data or an existing status, never an invented schedule.
    fn outcome(
        &self,
        status: TodayScheduleStatus,
        seconds: f64,
        updated: f64,
    ) -> TodayScheduleRead<'_> {
        match status {
            TodayScheduleStatus::Available => {
                TodayScheduleRead::Available(Ok(ScheduleResponseProjectionInput {
                    schedule: PublicScheduleProjectionInput {
                        date: &self.date,
                        key: &self.key,
                        mate_id: &self.mate,
                        slots: &[],
                        source_updated_at: OptionalNumber::Number(updated),
                        terminal_id: &self.terminal,
                        valid_range: None,
                    },
                    timestamp: seconds,
                }))
            }
            TodayScheduleStatus::NotFound => TodayScheduleRead::NotFound,
            TodayScheduleStatus::Refreshing => TodayScheduleRead::Refreshing,
            TodayScheduleStatus::Warming => TodayScheduleRead::Warming,
        }
    }
}

struct GroupFixture {
    scenario: Scenario,
    current: ScheduleFixture,
    next: ScheduleFixture,
    notices: HomeNotices<'static>,
    wsf: TodayWsfStatus,
}

impl TodayGroupRead for GroupFixture {
    /// Expose only the sterile group result after all synthetic reads settled.
    fn with_values<T>(&self, use_values: impl FnOnce(TodayGroupView<'_>) -> T) -> T {
        let fixture = self.scenario;
        let seconds = fixture.clock.div_euclid(1000) as f64;
        // retain reviewed freshness extremes only for the edge fixture
        let (current_updated, next_updated) = if fixture.freshness_edges {
            (-8_640_000_000_000.0, 8_640_000_000_000.0)
        } else {
            (seconds, seconds)
        };
        use_values(TodayGroupView {
            current: self
                .current
                .outcome(fixture.current, seconds, current_updated),
            next: self.next.outcome(fixture.next, seconds, next_updated),
            notices: self.notices,
            wsf: self.wsf,
        })
    }
}

struct ServicesFixture<'a> {
    scenario: Scenario,
    trace: &'a RefCell<Vec<String>>,
    fault: FixtureFault,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FixtureFault {
    None,
    MissingMate,
    GroupUnavailable,
}

impl<'a> TodaySnapshotServices for ServicesFixture<'a> {
    type Terminals = TerminalFixture<'a>;
    type Group = GroupFixture;
    type ScheduleRead = Result<ScheduleFixture, TodaySourceUnavailable>;
    type WsfRead = TodayWsfStatus;
    type NoticesRead = HomeNotices<'static>;
    type FailedDrain = TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>;

    /// Read the terminal collection only after admission passes.
    fn read_terminals(&self) -> Result<Self::Terminals, TodaySourceUnavailable> {
        self.trace.borrow_mut().push("terminals".into());
        let ids = self.scenario.mate_ids;
        let mates = ids
            .iter()
            .map(|id| TerminalIdentity {
                abbreviation: id,
                id,
                name: id,
            })
            .collect();
        Ok(TerminalFixture {
            records: terminals(ids),
            mates,
            trace: self.trace,
            missing_mate: self.fault == FixtureFault::MissingMate,
        })
    }

    /// Confirm each schedule is independently started before the other source types.
    fn start_schedule(&self, request: TodayScheduleRequest<'_>) -> Self::ScheduleRead {
        let mut trace = self.trace.borrow_mut();
        let first = trace.len() == 3;
        // distinguish identical schedule starts by invocation order
        trace.push(if first { "start-current" } else { "start-next" }.into());
        // surface a startup error as a handle so all other starts are still independently observed
        if first && self.fault == FixtureFault::GroupUnavailable {
            return Err(TodaySourceUnavailable);
        }
        Ok(ScheduleFixture::from_request(request))
    }

    /// Record WSF started before settlement.
    fn start_wsf(&self) -> Self::WsfRead {
        self.trace.borrow_mut().push("start-wsf".into());
        self.scenario.wsf
    }

    /// Record notices start and retain the exact typed content in its handle.
    fn start_notices(&self) -> Self::NoticesRead {
        self.trace.borrow_mut().push("start-notices".into());
        const ANNOUNCEMENT: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
            body: "Open",
            id: "notice",
            title: "Update",
        }];
        let notices = self.scenario.notices;
        HomeNotices {
            // preserve exact empty versus populated announcement shape
            announcements: if notices.announcement_count == 0 {
                &[]
            } else {
                ANNOUNCEMENT
            },
            maintenance_enabled: notices.maintenance_enabled,
            // preserve exact empty versus populated maintenance text
            maintenance_message: if notices.maintenance_message_empty {
                ""
            } else {
                "Planned"
            },
        }
    }

    /// Borrow every result only after all four starts, including an already failed first read.
    fn settle_today_group(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<Self::Group, Self::FailedDrain> {
        self.trace.borrow_mut().push("settle".into());
        // first rejection retains every already-started sibling handle
        if pending.current.is_err() || pending.next.is_err() {
            return TodaySettlement::Failed(pending);
        }
        let current = pending.current.expect("checked current result");
        let next = pending.next.expect("checked next result");
        assert_eq!(
            (&current.terminal, &current.mate),
            (&next.terminal, &next.mate)
        );
        assert_ne!(current.date, next.date);
        TodaySettlement::Complete(GroupFixture {
            scenario: self.scenario,
            current,
            next,
            notices: pending.notices,
            wsf: pending.wsf,
        })
    }

    /// Record explicit survivor transfer rather than dropping sibling handles.
    fn retain_failed_today_group(&self, _: Self::FailedDrain) {
        self.trace.borrow_mut().push("retain-failed".into());
    }

    /// Pin the installed Los Angeles offsets only at the two tested Date limits.
    fn schedule_source_offset_minutes(&self, millis: i64) -> Result<i32, TodaySourceUnavailable> {
        assert!(self.scenario.freshness_edges);
        match millis {
            -8_640_000_000_000_000 => Ok(-472),
            8_640_000_000_000_000 => Ok(-420),
            _ => panic!("unexpected near-boundary offset lookup"),
        }
    }

    /// Stop if a fixture accidentally uses an unmodeled text conversion port.
    fn html_to_plain_text(
        &self,
        _: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, TodaySourceUnavailable> {
        panic!("no HTML in complete loader fixture")
    }
}

#[derive(Default)]
struct CapturingRenderer {
    snapshot: Option<Vec<u8>>,
}

impl IsolatedRenderer for CapturingRenderer {
    /// Capture the structurally validated exact snapshot passed to the IPC boundary.
    fn render_isolated(
        &mut self,
        correlation: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        assert_eq!(correlation, "today-fixture");
        assert!(self.snapshot.is_none());
        let start = br#","snapshot":"#;
        let end = br#","template":"#;
        let start = input
            .windows(start.len())
            .position(|field| field == start)
            .unwrap()
            + start.len();
        let end = input
            .windows(end.len())
            .rposition(|field| field == end)
            .unwrap();
        self.snapshot = Some(input[start..end].to_vec());
        Ok(RenderReply::ResultJson(
            br#"{"html":"fixture","mode":"snapshot"}"#.to_vec(),
        ))
    }
}

/// Verify exact admitted Today bytes and cacheability through the real renderer handoff.
pub(super) fn observe(name: &str) -> Vec<u8> {
    let fixture = scenario(name);
    let (host, path, origin) = match fixture.host {
        HostProfile::FerryFyi => ("ferry.fyi", "/today", "https://ferry.fyi"),
        HostProfile::HowManyBoatsToday => ("howmanyboats.today", "/", "https://howmanyboats.today"),
    };
    let document = PublicDocumentPlan {
        ad_placement_binding: None,
        host: fixture.host,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname: host,
                pathname: path,
                raw_search: "",
            },
            None,
        )
        .unwrap(),
    };
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        scenario: fixture,
        trace: &trace,
        fault: FixtureFault::None,
    };
    let selected = DocumentLoad::Public(&document);
    let clock = fixture.clock as u64;
    // the wrong origin must fail before any source invocation
    assert!(matches!(
        load_today_route_snapshot(
            SnapshotLoad {
                selected,
                canonical_url: "https://wrong.invalid/today",
                rendered_at_ms: clock
            },
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    ));
    assert!(trace.borrow().is_empty());
    let mut renderer = CapturingRenderer::default();
    let template = PreparedRenderTemplate::prepare("<main>fixture</main>").unwrap();
    let result = render_selected_document(
        selected,
        RenderEnvironment {
            origin: RenderOrigin::from_normalized(origin).unwrap(),
            rendered_at_ms: clock,
            template: &template,
        },
        None,
        "today-fixture",
        |request| load_today_route_snapshot(request, &services),
        &mut renderer,
    )
    .unwrap();
    let transient = |status| {
        matches!(
            status,
            TodayScheduleStatus::Refreshing | TodayScheduleStatus::Warming
        )
    };
    assert_eq!(
        result.is_cacheable(),
        !transient(fixture.current) && !transient(fixture.next)
    );
    let calls = trace.into_inner();
    assert_eq!(calls.len(), 8);
    assert_eq!(calls[0], "terminals");
    assert_eq!(calls[1], "terminal:5");
    assert_eq!(
        calls[3..],
        [
            "start-current",
            "start-next",
            "start-wsf",
            "start-notices",
            "settle"
        ]
    );
    verify_unavailable_sources(selected, fixture, origin, &template);
    renderer.snapshot.unwrap()
}

/// Reject missing terminals and failed source groups without sending any bytes to the renderer.
fn verify_unavailable_sources(
    selected: DocumentLoad<'_>,
    fixture: Scenario,
    origin: &str,
    template: &PreparedRenderTemplate,
) {
    // prove both distinct stops through the same renderer admission path
    for (fault, expected_calls) in [
        (FixtureFault::MissingMate, 3),
        (FixtureFault::GroupUnavailable, 9),
    ] {
        let trace = RefCell::new(Vec::new());
        let services = ServicesFixture {
            scenario: fixture,
            trace: &trace,
            fault,
        };
        let mut renderer = CapturingRenderer::default();
        let result = render_selected_document(
            selected,
            RenderEnvironment {
                origin: RenderOrigin::from_normalized(origin).unwrap(),
                rendered_at_ms: fixture.clock as u64,
                template,
            },
            None,
            "today-fixture",
            |request| load_today_route_snapshot(request, &services),
            &mut renderer,
        );
        assert!(matches!(
            result,
            Err(super::document_render::DocumentRenderError::SnapshotLoad(
                SnapshotLoadFailure::Unavailable
            ))
        ));
        let trace = trace.into_inner();
        assert_eq!(trace.len(), expected_calls);
        // first-start failure still permits the exact three later invocations before settlement
        if fault == FixtureFault::GroupUnavailable {
            assert_eq!(
                trace[3..],
                [
                    "start-current",
                    "start-next",
                    "start-wsf",
                    "start-notices",
                    "settle",
                    "retain-failed"
                ]
            );
        }
        assert!(renderer.snapshot.is_none());
    }
}
