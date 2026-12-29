use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::Future,
    rc::Rc,
    task::Poll,
};

use super::*;

type Trace = Rc<RefCell<Vec<String>>>;

/// Retry the same source generation after a tentative cursor is discarded.
#[test]
fn discarded_terminal_receipt_leaves_same_flush_repeatable() {
    let trace = Trace::default();
    let mut state = WsfTerminalRefreshState::new();
    let fresh = state.freshness_view();
    let mut effects = AsyncEffects::new(trace.clone(), Some(vec![terminal(7, vec![bulletin("one")])]));
    let mut cache = Cache::new(trace.clone());
    let (first, _unacknowledged) =
        block_on_ready(stage_wsf_terminals_async(&state, false, &mut effects, &mut cache)).unwrap();
    assert!(matches!(first, WsfTerminalRefreshResult::Refreshed { .. }));
    assert_eq!(state.last_flush_date(), None);
    assert_eq!(fresh.bulletin_source_updated_at(), None);

    let mut effects = AsyncEffects::new(trace.clone(), Some(vec![terminal(7, vec![bulletin("one")])]));
    let mut cache = Cache::new(trace);
    let (second, admitted) =
        block_on_ready(stage_wsf_terminals_async(&state, false, &mut effects, &mut cache)).unwrap();
    assert_eq!(first, second);
    admitted.unwrap().commit(&mut state);
    assert_eq!(state.last_flush_date(), Some(100.0));
    assert_eq!(fresh.bulletin_source_updated_at(), Some(2345.678));
}

/// Drive a fixture future until it settles without an async runtime dependency.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    // ready and self-waking fixture futures make progress on every poll
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

/// Construct one verbose terminal with the accepted projection fields.
fn terminal(terminal_id: i64, bulletins: Vec<WsfTerminalBulletin>) -> WsfVerboseTerminal {
    WsfVerboseTerminal {
        abbreviation: format!("T{terminal_id}"),
        ada_info: WsfTerminalTextPresence::Absent,
        address_city: WsfTerminalTextPresence::Absent,
        address_line_one: WsfTerminalTextPresence::Absent,
        address_line_two: WsfTerminalTextPresence::Absent,
        address_state: WsfTerminalTextPresence::Absent,
        address_zip: WsfTerminalTextPresence::Absent,
        airport_info: WsfTerminalTextPresence::Absent,
        airport_shuttle_info: WsfTerminalTextPresence::Absent,
        bicycle_info: WsfTerminalTextPresence::Absent,
        bulletins,
        construction_info: WsfTerminalTextPresence::Absent,
        elevator: false,
        food_service: false,
        food_service_info: WsfTerminalTextPresence::Absent,
        latitude: WsfTerminalCoordinatePresence::Absent,
        longitude: WsfTerminalCoordinatePresence::Absent,
        lost_and_found_info: WsfTerminalTextPresence::Absent,
        map_link: WsfTerminalTextPresence::Absent,
        motorcycle_info: WsfTerminalTextPresence::Absent,
        overhead_passenger_loading: false,
        parking_info: WsfTerminalTextPresence::Absent,
        parking_shuttle_info: WsfTerminalTextPresence::Absent,
        restroom: false,
        security_info: WsfTerminalTextPresence::Absent,
        terminal_id,
        terminal_name: format!("Terminal {terminal_id}"),
        train_info: WsfTerminalTextPresence::Absent,
        truck_info: WsfTerminalTextPresence::Absent,
        wait_times: Vec::new(),
        waiting_room: false,
    }
}

/// Construct one bulletin whose title is its stable fixture identity.
fn bulletin(id: &str) -> WsfTerminalBulletin {
    WsfTerminalBulletin {
        body_html: format!("<p>{id}</p>"),
        source_updated_at_seconds: 100.0,
        title: id.to_owned(),
    }
}

/// Own one cache bulletin handle independently of persistence effects.
#[derive(Clone)]
struct Bulletin {
    id: String,
}

/// Own one cached terminal handle across both source passes.
struct Terminal {
    id: String,
}

/// Retain synchronous cache calls and deterministic failures.
struct Cache {
    trace: Trace,
    clocks: VecDeque<i64>,
    existing_ids: Vec<String>,
    route_failure: Option<String>,
    cached_count: usize,
}

impl Cache {
    /// Construct one cache around the shared trace.
    fn new(trace: Trace) -> Self {
        Self {
            trace,
            clocks: VecDeque::from([1_234_567, 2_345_678]),
            existing_ids: Vec::new(),
            route_failure: None,
            cached_count: 0,
        }
    }

    /// Append one observable cache event.
    fn push(&self, event: impl Into<String>) {
        self.trace.borrow_mut().push(event.into());
    }
}

impl WsfTerminalRefreshCacheEffects for Cache {
    type Bulletin = Bulletin;
    type Camera = String;
    type Error = &'static str;
    type Mates = String;
    type Routes = String;
    type Terminal = Terminal;

    /// Record the global removed-data purge.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.push("purge");
        Ok(())
    }

    /// Return the one seen-at or final publication clock sample.
    fn now_ms(&mut self) -> i64 {
        let value = self.clocks.pop_front().expect("queued clock");
        self.push(if self.clocks.len() == 1 {
            "clock-seen"
        } else {
            "clock-publish"
        });
        value
    }

    /// Resolve one fixture slug.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        self.push(format!("slug:{terminal_id}"));
        Some(format!("terminal-{terminal_id}"))
    }

    /// Return the fixture public origin.
    fn base_url(&self) -> &str {
        "https://ferry.test"
    }

    /// Create one cache bulletin before persistence.
    fn get_or_update_bulletin(
        &mut self,
        data: &TerminalBulletinRecord,
    ) -> Result<Self::Bulletin, Self::Error> {
        self.push(format!("bulletin-cache:{}", data.title));
        Ok(Bulletin {
            id: data.title.clone(),
        })
    }

    /// Return the stable fixture bulletin identity.
    fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String {
        bulletin.id.clone()
    }

    /// Preserve input order as the fixture's already-stable ordering.
    fn sort_bulletins(&mut self, bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin> {
        self.push(format!(
            "sort:{}",
            bulletins
                .iter()
                .map(|bulletin| bulletin.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ));
        bulletins
    }

    /// Return no fixture cameras.
    fn sorted_cameras(&mut self, terminal_id: &str) -> Result<Vec<Self::Camera>, Self::Error> {
        self.push(format!("cameras:{terminal_id}"));
        Ok(Vec::new())
    }

    /// Find only configured existing terminal IDs.
    fn find_terminal(&mut self, terminal_id: &str) -> Result<Option<Self::Terminal>, Self::Error> {
        self.push(format!("find:{terminal_id}"));
        Ok(self
            .existing_ids
            .contains(&terminal_id.to_owned())
            .then(|| Terminal {
                id: terminal_id.to_owned(),
            }))
    }

    /// Construct one new terminal from its projected record.
    fn construct_terminal(
        &mut self,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<Self::Terminal, Self::Error> {
        self.push(format!("construct:{}", data.id));
        self.cached_count += 1;
        Ok(Terminal { id: data.id })
    }

    /// Update one existing terminal during the first pass.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        _data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<(), Self::Error> {
        self.push(format!("update:{}", terminal.id));
        self.cached_count += 1;
        Ok(())
    }

    /// Record one synchronous cache save.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
        self.push(format!("save:{}", terminal.id));
        Ok(())
    }

    /// Borrow the terminal ID used by the second pass.
    fn terminal_id<'a>(&self, terminal: &'a Self::Terminal) -> &'a str {
        &terminal.id
    }

    /// Resolve mates before routes for one terminal.
    fn route_mates(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error> {
        self.push(format!("mates:{terminal_id}"));
        Ok(format!("mates:{terminal_id}"))
    }

    /// Resolve routes with one optional second-pass failure.
    fn routes(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
        self.push(format!("routes:{terminal_id}"));
        // retain partial first-pass cache state when the selected route lookup fails
        if self.route_failure.as_deref() == Some(terminal_id) {
            return Err("route failure");
        }
        Ok(format!("routes:{terminal_id}"))
    }

    /// Apply both resolved link collections.
    fn link_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        _mates: Self::Mates,
        _routes: Self::Routes,
    ) -> Result<(), Self::Error> {
        self.push(format!("link:{}", terminal.id));
        Ok(())
    }

    /// Return the number of first-pass terminal projections.
    fn cached_terminal_count(&mut self) -> usize {
        self.push("cached-count");
        self.cached_count
    }
}

/// Settle one bulletin persistence call only after its explicit gate opens.
struct PersistFuture {
    trace: Trace,
    id: String,
    gate: Rc<Cell<bool>>,
    result: Option<Result<(), &'static str>>,
    pending_recorded: bool,
}

impl Future for PersistFuture {
    type Output = Result<(), &'static str>;

    /// Preserve pending custody without starting later bulletin or terminal effects.
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> Poll<Self::Output> {
        // one closed gate retains the current persistence future
        if !self.gate.get() {
            if !self.pending_recorded {
                self.trace
                    .borrow_mut()
                    .push(format!("persist-pending:{}", self.id));
                self.pending_recorded = true;
            }
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let result = self.result.take().expect("one persistence result");
        self.trace.borrow_mut().push(format!(
            "persist-{}:{}",
            if result.is_ok() { "complete" } else { "failed" },
            self.id
        ));
        Poll::Ready(result)
    }
}

/// Settle the cache-flush provider request only after its explicit gate opens.
struct FlushFuture {
    trace: Trace,
    gate: Option<Rc<Cell<bool>>>,
    result: Option<Result<f64, &'static str>>,
    pending_recorded: bool,
}

impl Future for FlushFuture {
    type Output = Result<f64, &'static str>;

    /// Preserve pending provider custody without advancing terminal effects.
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> Poll<Self::Output> {
        // a configured closed gate retains the provider future
        if self.gate.as_ref().is_some_and(|gate| !gate.get()) {
            // record only the first pending observation
            if !self.pending_recorded {
                self.trace
                    .borrow_mut()
                    .push("fetch-flush-pending".to_owned());
                self.pending_recorded = true;
            }
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(self.result.take().expect("one cache-flush result"))
    }
}

/// Supply ordered provider responses and awaited persistence outcomes.
struct AsyncEffects {
    trace: Trace,
    flush: Result<f64, &'static str>,
    flush_gate: Option<Rc<Cell<bool>>>,
    terminals: Option<Result<Option<Vec<WsfVerboseTerminal>>, &'static str>>,
    persist_results: VecDeque<Result<(), &'static str>>,
    persist_gates: VecDeque<Rc<Cell<bool>>>,
    mark_results: VecDeque<Result<(), &'static str>>,
}

impl AsyncEffects {
    /// Construct successful provider and persistence effects.
    fn new(trace: Trace, terminals: Option<Vec<WsfVerboseTerminal>>) -> Self {
        Self {
            trace,
            flush: Ok(100.0),
            flush_gate: None,
            terminals: Some(Ok(terminals)),
            persist_results: VecDeque::new(),
            persist_gates: VecDeque::new(),
            mark_results: VecDeque::new(),
        }
    }

    /// Append one provider or persistence event.
    fn push(&self, event: impl Into<String>) {
        self.trace.borrow_mut().push(event.into());
    }
}

impl WsfTerminalRefreshAsyncEffects<Bulletin> for AsyncEffects {
    type ProviderError = &'static str;
    type PersistenceError = &'static str;

    /// Return the configured cache-flush result first.
    fn fetch_cache_flush(&mut self) -> impl Future<Output = Result<f64, Self::ProviderError>> + '_ {
        self.push("fetch-flush");
        FlushFuture {
            trace: self.trace.clone(),
            gate: self.flush_gate.clone(),
            result: Some(self.flush),
            pending_recorded: false,
        }
    }

    /// Return the configured terminal collection second.
    fn fetch_verbose_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Option<Vec<WsfVerboseTerminal>>, Self::ProviderError>> + '_
    {
        self.push("fetch-terminals");
        std::future::ready(self.terminals.take().expect("one terminal response"))
    }

    /// Start one persistence future with its queued gate and result.
    fn persist_active_bulletin<'a>(
        &'a mut self,
        bulletin: &'a mut Bulletin,
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::PersistenceError>> + 'a {
        self.push(format!("persist-start:{}:{seen_at_seconds}", bulletin.id));
        PersistFuture {
            trace: self.trace.clone(),
            id: bulletin.id.clone(),
            gate: self
                .persist_gates
                .pop_front()
                .unwrap_or_else(|| Rc::new(Cell::new(true))),
            result: Some(self.persist_results.pop_front().unwrap_or(Ok(()))),
            pending_recorded: false,
        }
    }

    /// Settle terminal inactivation only after every active persistence future.
    fn mark_inactive_bulletins<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::PersistenceError>> + 'a {
        self.push(format!(
            "mark:{terminal_id}:{}:{seen_at_seconds}",
            active_ids.join(",")
        ));
        std::future::ready(self.mark_results.pop_front().unwrap_or(Ok(())))
    }
}

/// Await provider and persistence in source order before two-pass publication.
#[test]
fn async_refresh_preserves_serial_persistence_and_two_pass_order() {
    let trace = Trace::default();
    let mut effects = AsyncEffects::new(
        trace.clone(),
        Some(vec![
            terminal(5, vec![bulletin("a"), bulletin("b")]),
            terminal(19, vec![bulletin("removed")]),
            terminal(14, Vec::new()),
        ]),
    );
    let mut cache = Cache::new(trace.clone());
    cache.existing_ids.push("14".to_owned());
    let mut state = WsfTerminalRefreshState::new();

    let result = block_on_ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut effects,
        &mut cache,
    ))
    .expect("async terminal refresh");

    assert_eq!(
        result,
        WsfTerminalRefreshResult::Refreshed {
            cached_terminals: 2,
            refreshed_terminals: 2,
        }
    );
    let trace = trace.borrow();
    assert_eq!(
        &trace[..13],
        [
            "fetch-flush",
            "fetch-terminals",
            "purge",
            "clock-seen",
            "slug:5",
            "bulletin-cache:a",
            "persist-start:a:1234",
            "persist-complete:a",
            "bulletin-cache:b",
            "persist-start:b:1234",
            "persist-complete:b",
            "mark:5:a,b:1234",
            "sort:a,b",
        ]
    );
    assert!(!trace.iter().any(|event| event.contains("removed")));
    let first_mates = trace
        .iter()
        .position(|event| event == "mates:5")
        .expect("second pass starts");
    let update_14 = trace
        .iter()
        .position(|event| event == "update:14")
        .expect("existing terminal first pass");
    let first_pass_save_14 = trace
        .iter()
        .position(|event| event == "save:14")
        .expect("terminal 14 first-pass save");
    assert!(first_mates > update_14);
    assert!(first_mates > first_pass_save_14);
    assert_eq!(
        trace
            .iter()
            .filter(|event| event.starts_with("clock-"))
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["clock-seen", "clock-publish"]
    );
    assert_eq!(state.last_flush_date(), Some(100.0));
    assert_eq!(state.bulletin_source_updated_at(), Some(2_345.678));
    println!(
        "TRACE [\"terminal-refresh-success\",[{:?},{},{}]]",
        trace.as_slice(),
        state.last_flush_date() == Some(100.0),
        state
            .bulletin_source_updated_at()
            .expect("published source marker")
    );
}

/// Preserve unchanged, forced, and missing-response guards on the awaited provider path.
#[test]
fn async_provider_guards_preserve_force_and_missing_semantics() {
    let unchanged_trace = Trace::default();
    let mut unchanged_effects = AsyncEffects::new(unchanged_trace.clone(), Some(Vec::new()));
    let mut unchanged_cache = Cache::new(unchanged_trace.clone());
    let mut state = WsfTerminalRefreshState {
        last_bulletin_source_updated_at: Rc::new(Cell::new(Some(1.0))),
        last_flush_date: Some(100.0),
    };
    assert_eq!(
        block_on_ready(refresh_wsf_terminals_async(
            &mut state,
            false,
            &mut unchanged_effects,
            &mut unchanged_cache,
        ))
        .expect("unchanged guard"),
        WsfTerminalRefreshResult::SkippedUnchanged
    );
    assert_eq!(unchanged_trace.borrow().as_slice(), ["fetch-flush"]);

    let missing_trace = Trace::default();
    let mut missing_effects = AsyncEffects::new(missing_trace.clone(), None);
    let mut missing_cache = Cache::new(missing_trace.clone());
    let mut missing_state = WsfTerminalRefreshState::new();
    assert_eq!(
        block_on_ready(refresh_wsf_terminals_async(
            &mut missing_state,
            false,
            &mut missing_effects,
            &mut missing_cache,
        ))
        .expect("missing response guard"),
        WsfTerminalRefreshResult::SkippedNoTerminals
    );
    assert_eq!(
        missing_trace.borrow().as_slice(),
        ["fetch-flush", "fetch-terminals"]
    );
    assert_eq!(missing_state, WsfTerminalRefreshState::new());

    let forced_trace = Trace::default();
    let mut forced_effects = AsyncEffects::new(forced_trace.clone(), Some(Vec::new()));
    let mut forced_cache = Cache::new(forced_trace.clone());
    let result = block_on_ready(refresh_wsf_terminals_async(
        &mut state,
        true,
        &mut forced_effects,
        &mut forced_cache,
    ))
    .expect("forced refresh");
    assert!(matches!(
        result,
        WsfTerminalRefreshResult::Refreshed {
            refreshed_terminals: 0,
            ..
        }
    ));
    assert!(forced_trace.borrow().iter().any(|event| event == "purge"));
    println!(
        "TRACE [\"terminal-refresh-guards\",[{:?},{:?},{:?}]]",
        unchanged_trace.borrow().as_slice(),
        missing_trace.borrow().as_slice(),
        forced_trace.borrow().as_slice()
    );
}

/// Keep a pending bulletin write in custody before inactivation or terminal cache mutation.
#[test]
fn pending_persistence_blocks_later_bulletins_and_terminal_effects() {
    let trace = Trace::default();
    let gate = Rc::new(Cell::new(false));
    let mut effects = AsyncEffects::new(
        trace.clone(),
        Some(vec![terminal(5, vec![bulletin("a"), bulletin("b")])]),
    );
    effects.persist_gates.push_back(gate.clone());
    let mut cache = Cache::new(trace.clone());
    let mut state = WsfTerminalRefreshState {
        last_bulletin_source_updated_at: Rc::new(Cell::new(Some(1.0))),
        last_flush_date: Some(50.0),
    };
    let freshness = state.freshness_view();
    let pending_trace;
    // scope the pinned future so its mutable state custody ends before inspection
    {
        let mut future = std::pin::pin!(refresh_wsf_terminals_async(
            &mut state,
            false,
            &mut effects,
            &mut cache,
        ));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());

        assert!(matches!(future.as_mut().poll(&mut context), Poll::Pending));
        assert_eq!(
            trace.borrow().as_slice(),
            [
                "fetch-flush",
                "fetch-terminals",
                "purge",
                "clock-seen",
                "slug:5",
                "bulletin-cache:a",
                "persist-start:a:1234",
                "persist-pending:a",
            ]
        );
        assert_eq!(freshness.bulletin_source_updated_at(), Some(1.0));
        pending_trace = trace.borrow().clone();
        gate.set(true);
        assert!(matches!(
            future.as_mut().poll(&mut context),
            Poll::Ready(Ok(WsfTerminalRefreshResult::Refreshed { .. }))
        ));
    }
    assert_eq!(state.last_flush_date(), Some(100.0));
    assert_eq!(freshness.bulletin_source_updated_at(), Some(2_345.678));
    println!(
        "TRACE [\"terminal-refresh-pending\",[{:?},{}]]",
        pending_trace,
        state
            .bulletin_source_updated_at()
            .expect("published source marker")
    );
}

/// Keep the published view readable when a pending provider refresh is abandoned.
#[test]
fn pending_provider_view_preserves_prior_marker_when_refresh_is_abandoned() {
    let trace = Trace::default();
    let gate = Rc::new(Cell::new(false));
    let mut effects = AsyncEffects::new(trace.clone(), Some(Vec::new()));
    effects.flush_gate = Some(gate);
    let mut cache = Cache::new(trace.clone());
    let mut state = WsfTerminalRefreshState {
        last_bulletin_source_updated_at: Rc::new(Cell::new(Some(1.0))),
        last_flush_date: Some(50.0),
    };
    let freshness = state.freshness_view();

    // scope the refresh so dropping it releases exclusive state custody
    {
        let mut future = std::pin::pin!(refresh_wsf_terminals_async(
            &mut state,
            false,
            &mut effects,
            &mut cache,
        ));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(matches!(future.as_mut().poll(&mut context), Poll::Pending));
        assert_eq!(freshness.bulletin_source_updated_at(), Some(1.0));
        assert_eq!(
            trace.borrow().as_slice(),
            ["fetch-flush", "fetch-flush-pending"]
        );
    }

    assert_eq!(state.last_flush_date(), Some(50.0));
    assert_eq!(state.bulletin_source_updated_at(), Some(1.0));
    assert_eq!(freshness.bulletin_source_updated_at(), Some(1.0));
}

/// Stop at the failed persistence cursor without starting inactivation or either link pass.
#[test]
fn persistence_failure_reports_completed_first_pass_cursor() {
    let trace = Trace::default();
    let mut effects = AsyncEffects::new(
        trace.clone(),
        Some(vec![
            terminal(5, Vec::new()),
            terminal(14, vec![bulletin("failed")]),
        ]),
    );
    effects.persist_results.push_back(Err("persist failure"));
    let mut cache = Cache::new(trace.clone());
    let mut state = WsfTerminalRefreshState::new();
    let freshness = state.freshness_view();

    let error = block_on_ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut effects,
        &mut cache,
    ))
    .expect_err("persistence failure");

    assert_eq!(error.phase, WsfTerminalRefreshPhase::PersistActiveBulletin);
    assert_eq!(error.refreshed_terminals, 1);
    assert_eq!(error.linked_terminals, 0);
    assert_eq!(
        error.source,
        WsfTerminalRefreshAsyncSource::Persistence("persist failure")
    );
    let trace = trace.borrow();
    assert!(!trace.iter().any(|event| event.starts_with("mark:14")));
    assert!(!trace.iter().any(|event| event.starts_with("mates:")));
    assert!(!trace.iter().any(|event| event == "clock-publish"));
    assert_eq!(state, WsfTerminalRefreshState::new());
    assert_eq!(freshness.bulletin_source_updated_at(), None);
    println!(
        "TRACE [\"terminal-refresh-failure\",[{:?},null]]",
        trace.as_slice()
    );
}

/// Preserve an already-published view when a later persistence attempt fails.
#[test]
fn persistence_failure_preserves_prior_freshness_view() {
    let trace = Trace::default();
    let mut effects = AsyncEffects::new(
        trace.clone(),
        Some(vec![terminal(5, vec![bulletin("failed")])]),
    );
    effects.persist_results.push_back(Err("persist failure"));
    let mut cache = Cache::new(trace);
    let mut state = WsfTerminalRefreshState {
        last_bulletin_source_updated_at: Rc::new(Cell::new(Some(1.0))),
        last_flush_date: Some(50.0),
    };
    let freshness = state.freshness_view();

    let error = block_on_ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut effects,
        &mut cache,
    ))
    .expect_err("persistence failure");

    assert_eq!(error.phase, WsfTerminalRefreshPhase::PersistActiveBulletin);
    assert_eq!(state.last_flush_date(), Some(50.0));
    assert_eq!(state.bulletin_source_updated_at(), Some(1.0));
    assert_eq!(freshness.bulletin_source_updated_at(), Some(1.0));
}

/// Retain the linked-terminal cursor when a later second-pass route lookup fails.
#[test]
fn second_pass_failure_reports_link_cursor_and_keeps_markers_stale() {
    let trace = Trace::default();
    let mut effects = AsyncEffects::new(
        trace.clone(),
        Some(vec![terminal(5, Vec::new()), terminal(14, Vec::new())]),
    );
    let mut cache = Cache::new(trace.clone());
    cache.route_failure = Some("14".to_owned());
    let mut state = WsfTerminalRefreshState::new();

    let error = block_on_ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut effects,
        &mut cache,
    ))
    .expect_err("second-pass route failure");

    assert_eq!(error.phase, WsfTerminalRefreshPhase::Routes);
    assert_eq!(error.refreshed_terminals, 2);
    assert_eq!(error.linked_terminals, 1);
    assert_eq!(
        error.source,
        WsfTerminalRefreshAsyncSource::Cache("route failure")
    );
    let trace = trace.borrow();
    let first_mates = trace.iter().position(|event| event == "mates:5").unwrap();
    let last_first_pass_save = trace.iter().rposition(|event| event == "save:14").unwrap();
    assert!(first_mates > last_first_pass_save);
    assert!(!trace.iter().any(|event| event == "link:14"));
    assert!(!trace.iter().any(|event| event == "clock-publish"));
    assert_eq!(state, WsfTerminalRefreshState::new());
    println!(
        "TRACE [\"terminal-refresh-link-failure\",[{:?},null]]",
        trace.as_slice()
    );
}
