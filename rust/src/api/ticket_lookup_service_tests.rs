//! Ticket lookup tests retain only synthetic identifiers and in-memory driver effects.

use super::*;
use crate::persistence::{
    admin_ticket_settings_sql::{
        AdminTicketSettingsCreateBind, AdminTicketSettingsUpdateBind, TICKET_LOOKUP_CONTROL_KEY,
        TicketLookupControlRow,
    },
    keyed_find_or_create::KeyedReadScope,
    user_ticket_cache_sql::{
        USER_TICKET_DELETE_SQL, USER_TICKET_READ_SQL, USER_TICKET_WRITE_SQL, UserTicketBind,
        UserTicketSqlRow,
    },
};
use std::{
    future::{poll_fn, ready},
    pin::pin,
};

const NOW: i64 = 1_795_608_000_456;
const SUBJECT: &str = "fixture-subject";
const A: &str = "fixture-a";
const B: &str = "fixture-b";

/// Construct only synthetic ticket data.
fn ticket(id: &str) -> Ticket {
    Ticket {
        description: "fixture".into(),
        expiration_date: None,
        id: id.into(),
        name: "fixture".into(),
        plu: String::new(),
        price: "0".into(),
        status: "fixture".into(),
        uses_remaining: 1.0,
        source_updated_at: None,
    }
}

/// Construct one synthetic persisted cache entry.
fn persisted(id: &str, source_millis: i64) -> UserTicketSqlRow {
    UserTicketSqlRow {
        subject: SUBJECT.into(),
        ticket_id: id.into(),
        ticket_data: ticket(id),
        source_updated_at_millis: source_millis,
    }
}

#[derive(Default)]
struct ManualSpawner(Mutex<VecDeque<Task>>);

impl TicketTaskSpawner for ManualSpawner {
    /// Retain fixture tasks until the test scheduler polls them.
    fn spawn_ticket_task(&self, task: Task) {
        self.0.lock().unwrap().push_back(task);
    }
}

impl ManualSpawner {
    /// Poll one queued runtime task outside the scheduler lock.
    fn tick(&self) {
        let mut task = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .expect("retained runtime task");
        // pending tasks retain independent custody
        if task
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
        {
            self.0.lock().unwrap().push_back(task);
        }
    }

    /// Settle one observer while driving the remaining owned tasks.
    fn settle(&self, future: impl Future<Output = TicketLookupOutcome>) -> TicketLookupOutcome {
        let mut future = pin!(future);
        // the inert scheduler has a bounded deterministic number of states
        for _ in 0..128 {
            if let Poll::Ready(outcome) = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            {
                return outcome;
            }
            self.tick();
        }
        panic!("fixture task did not settle")
    }
}

struct Fixture {
    now: i64,
    persisted: HashMap<(String, String), UserTicketSqlRow>,
    trace: Vec<String>,
    plan: VecDeque<Result<Option<Ticket>, TicketProviderFailure>>,
    read_error: bool,
    write_error: bool,
    settings_error: bool,
    provider_pending: bool,
}

#[derive(Clone)]
struct Effects(Arc<Mutex<Fixture>>);

impl Effects {
    /// Construct one independent process-local source fixture.
    fn new(plan: Vec<Result<Option<Ticket>, TicketProviderFailure>>) -> Self {
        Self(Arc::new(Mutex::new(Fixture {
            now: NOW,
            persisted: HashMap::new(),
            trace: Vec::new(),
            plan: plan.into(),
            read_error: false,
            write_error: false,
            settings_error: false,
            provider_pending: false,
        })))
    }
}

impl TicketLookupUrlParser for Effects {
    /// Bare synthetic fixture IDs have no absolute URL interpretation.
    fn parse_ticket_lookup_url(
        &self,
        input: &str,
    ) -> Option<crate::api::ticket_lookup_ids::TicketLookupUrl> {
        assert!(!input.contains(':'));
        None
    }
}

impl TicketLookupEffects for Effects {
    type CacheTransport = Self;
    type SettingsTransport = Self;

    /// Observe the source clock in exact call order.
    fn now_millis(&self) -> i64 {
        self.0.lock().unwrap().now
    }

    /// Reuse the inert actual SQL transport ports.
    fn cache_transport(&self) -> Self::CacheTransport {
        self.clone()
    }

    /// Reuse the inert actual settings SQL transport ports.
    fn settings_transport(&self) -> Self::SettingsTransport {
        self.clone()
    }

    /// Use only scripted provider results and a controllable settlement boundary.
    fn fetch_ticket(
        &self,
        lookup_id: &str,
        user_agent: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        assert_eq!(user_agent, "FerryFYI/1.0");
        let (result, mut pending) = {
            let mut state = self.0.lock().unwrap();
            state.trace.push(format!("provider:{lookup_id}"));
            state.now += 1_000;
            (
                state.plan.pop_front().expect("scripted provider result"),
                state.provider_pending,
            )
        };
        let mut result = Some(result);
        poll_fn(move |cx| {
            // retain one provider task across an observer-independent pending poll
            if pending {
                pending = false;
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            Poll::Ready(result.take().expect("one provider result"))
        })
    }

    /// Record only safe diagnostic categories.
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic) {
        self.0
            .lock()
            .unwrap()
            .trace
            .push(format!("diagnostic:{diagnostic:?}"));
    }
}

impl UserTicketCacheSqlTransport for Effects {
    type Error = &'static str;

    /// Use the same source time as the lookup owner.
    fn now_millis(&mut self) -> i64 {
        TicketLookupEffects::now_millis(self)
    }

    /// Return only an exact matching fixture account entry.
    fn select<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, USER_TICKET_READ_SQL);
        let [UserTicketBind::Text(subject), UserTicketBind::Text(id)] = binds else {
            panic!("account read bind")
        };
        let mut state = self.0.lock().unwrap();
        state.trace.push(format!("read:{id}"));
        ready(if state.read_error {
            Err("read")
        } else {
            Ok(state
                .persisted
                .get(&((*subject).into(), (*id).into()))
                .map(|row| UserTicketSqlRow {
                    subject: row.subject.clone(),
                    ticket_id: row.ticket_id.clone(),
                    ticket_data: row.ticket_data.clone(),
                    source_updated_at_millis: row.source_updated_at_millis,
                }))
        })
    }

    /// Apply only the reviewed bound account write and delete operations.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        let mut state = self.0.lock().unwrap();
        match (sql, binds) {
            (
                USER_TICKET_WRITE_SQL,
                [
                    UserTicketBind::TimestampMillis(source),
                    UserTicketBind::Text(subject),
                    UserTicketBind::TicketJson(ticket),
                    UserTicketBind::Text(id),
                    UserTicketBind::TimestampMillis(created),
                    UserTicketBind::TimestampMillis(updated),
                ],
            ) => {
                assert_eq!(created, updated);
                state.trace.push(format!("write:{id}"));
                // return the scripted driver failure before changing storage
                if state.write_error {
                    return ready(Err("write"));
                }
                state.persisted.insert(
                    ((*subject).into(), (*id).into()),
                    UserTicketSqlRow {
                        subject: (*subject).into(),
                        ticket_id: (*id).into(),
                        ticket_data: (*ticket).clone(),
                        source_updated_at_millis: *source,
                    },
                );
            }
            (USER_TICKET_DELETE_SQL, [UserTicketBind::Text(subject), UserTicketBind::Text(id)]) => {
                state.trace.push(format!("delete:{id}"));
                state.persisted.remove(&((*subject).into(), (*id).into()));
            }
            _ => panic!("unexpected SQL fixture effect"),
        }
        ready(Ok(()))
    }
}

impl AdminTicketSettingsSqlTransport for Effects {
    type Error = &'static str;
    type Transaction = ();

    /// Observe the actual settings load before each provider task.
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("settings".into());
        ready(if state.settings_error {
            Err("settings")
        } else {
            Ok(())
        })
    }

    /// Return the selected generated minimal profile.
    fn select_control<'a>(
        &'a mut self,
        _scope: KeyedReadScope<'a, ()>,
        _sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        ready(Ok(Some(TicketLookupControlRow {
            key: key.into(),
            user_agent_profile: "identified-minimal".into(),
        })))
    }

    /// The existing singleton fixture never reaches creation.
    fn sample_create_millis(&mut self) -> i64 {
        panic!("unexpected singleton create")
    }

    /// The existing singleton fixture never reaches insertion.
    fn insert_control<'a>(
        &'a mut self,
        _: &'a mut (),
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err("unexpected create"))
    }

    /// The source find-or-create transaction always commits the fixture read.
    fn commit_control(&mut self, _: ()) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Lookup does not modify the settings singleton.
    fn sample_update_millis(&mut self) -> i64 {
        panic!("unexpected singleton update")
    }

    /// Lookup does not modify the settings singleton.
    fn update_control(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected update"))
    }
}

/// Construct an account or anonymous route request.
fn request(id: &str, authenticated: bool) -> PublicTicketLookupRequest {
    PublicTicketLookupRequest {
        ticket_id: id.into(),
        subject: authenticated.then(|| SUBJECT.into()),
    }
}

/// Construct the exact completed lookup-layer output.
fn completed(id: &str, millis: i64) -> TicketLookupOutcome {
    TicketLookupOutcome::Completed {
        source_updated_at: millis as f64 / 1_000.0,
        ticket: Some(ticket(id)),
    }
}

/// Preserve the original typed upstream unavailable result.
fn unavailable() -> TicketProviderFailure {
    TicketProviderFailure::Unavailable {
        message: "fixture unavailable".into(),
        status: Some(503.0),
    }
}

/// Emit exact lookup outcome and source trace against the actual Node oracle.
fn emit(name: &str, outcomes: &[TicketLookupOutcome], effects: &Effects) {
    let results = outcomes
        .iter()
        .map(|outcome| match outcome {
            TicketLookupOutcome::Completed {
                source_updated_at,
                ticket: Some(ticket),
            } => format!("hit:{}:{source_updated_at}", ticket.id),
            TicketLookupOutcome::Completed {
                source_updated_at,
                ticket: None,
            } => format!("miss:{source_updated_at}"),
            TicketLookupOutcome::Unavailable { .. } => "unavailable".into(),
            TicketLookupOutcome::Failed => "failed".into(),
        })
        .collect::<Vec<_>>()
        .join("|");
    println!(
        "TICKET_LOOKUP\t{name}\t{results}\t{}",
        effects.0.lock().unwrap().trace.join("|")
    );
}

/// Fresh persisted reads bypass shared cache and serialized provider work.
#[test]
fn persisted_precedes_memory_and_provider() {
    let effects = Effects::new(Vec::new());
    effects
        .0
        .lock()
        .unwrap()
        .persisted
        .insert((SUBJECT.into(), A.into()), persisted(A, NOW - 1_000));
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let result = service.spawner.settle(service.start(request(A, true)));
    assert_eq!(result, completed(A, NOW - 1_000));
    assert_eq!(effects.0.lock().unwrap().trace, ["read:fixture-a"]);
    emit("fresh-persisted", &[result], &effects);
}

/// Only the typed unavailable result may use stale account data.
#[test]
fn stale_account_recovery_is_not_general_failure_masking() {
    for (name, plan, expected) in [
        (
            "stale-unavailable",
            Err(unavailable()),
            completed(A, NOW - 1_800_000),
        ),
        (
            "stale-other",
            Err(TicketProviderFailure::Other),
            TicketLookupOutcome::Failed,
        ),
        (
            "stale-miss",
            Ok(None),
            TicketLookupOutcome::Completed {
                source_updated_at: NOW as f64 / 1_000.0,
                ticket: None,
            },
        ),
    ] {
        let effects = Effects::new(vec![plan]);
        effects
            .0
            .lock()
            .unwrap()
            .persisted
            .insert((SUBJECT.into(), A.into()), persisted(A, NOW - 1_800_000));
        let service = Arc::new(TicketLookupService::new(
            effects.clone(),
            ManualSpawner::default(),
        ));
        let result = service.spawner.settle(service.start(request(A, true)));
        assert_eq!(result, expected);
        assert_eq!(
            effects.0.lock().unwrap().trace,
            ["read:fixture-a", "settings", "provider:fixture-a"]
        );
        emit(name, &[result], &effects);
    }
}

/// FIFO provider custody survives observer drop and rechecks resident cache.
#[test]
fn queue_is_fifo_and_noncanceling() {
    let effects = Effects::new(vec![Ok(Some(ticket(A))), Ok(Some(ticket(B)))]);
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let first = service.start(request(A, false));
    let duplicate = service.start(request(A, false));
    let second = service.start(request(B, false));
    drop(first);
    let second_a = service.spawner.settle(duplicate);
    let first_b = service.spawner.settle(second);
    assert_eq!(second_a, completed(A, NOW));
    assert_eq!(first_b, completed(B, NOW + 1_000));
    assert_eq!(
        effects.0.lock().unwrap().trace,
        [
            "settings",
            "provider:fixture-a",
            "settings",
            "provider:fixture-b"
        ]
    );
    // another resident hit requires neither runtime work nor provider effects
    let resident = service.spawner.settle(service.start(request(A, false)));
    assert_eq!(resident, completed(A, NOW));
    emit("fifo", &[second_a, first_b, resident], &effects);
}

/// Persist shared-memory hits for accounts while preserving source nonfatal SQL errors.
#[test]
fn account_memory_hit_and_cache_failure_policy() {
    let effects = Effects::new(vec![Ok(Some(ticket(A)))]);
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let first = service.spawner.settle(service.start(request(A, false)));
    assert_eq!(first, completed(A, NOW));
    {
        let mut state = effects.0.lock().unwrap();
        state.read_error = true;
        state.write_error = true;
    }
    let second = service.spawner.settle(service.start(request(A, true)));
    assert_eq!(second, completed(A, NOW));
    assert_eq!(
        effects.0.lock().unwrap().trace,
        [
            "settings",
            "provider:fixture-a",
            "read:fixture-a",
            "diagnostic:Read",
            "write:fixture-a",
            "diagnostic:Write"
        ]
    );
    emit("cache-failure", &[first, second], &effects);
}

/// Reset clears memory only; previously queued tasks can still publish.
#[test]
fn reset_does_not_cancel_active_provider() {
    let effects = Effects::new(vec![Ok(Some(ticket(A)))]);
    effects.0.lock().unwrap().provider_pending = true;
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let first = service.start(request(A, false));
    service.spawner.tick();
    service.reset_lookup_runtime();
    let first_result = service.spawner.settle(first);
    assert_eq!(first_result, completed(A, NOW));
    let second = service.spawner.settle(service.start(request(A, false)));
    assert_eq!(second, completed(A, NOW));
    assert_eq!(
        effects.0.lock().unwrap().trace,
        ["settings", "provider:fixture-a"]
    );
    emit("reset-active", &[first_result, second], &effects);
}

/// A rejected task does not poison its successor.
#[test]
fn rejected_provider_advances_serial_tail() {
    let effects = Effects::new(vec![Err(unavailable()), Ok(Some(ticket(B)))]);
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let first = service.start(request(A, false));
    let second = service.start(request(B, false));
    let first_result = service.spawner.settle(first);
    assert_eq!(
        first_result,
        TicketLookupOutcome::Unavailable {
            message: "fixture unavailable".into(),
            status: Some(503.0)
        }
    );
    let second_result = service.spawner.settle(second);
    assert_eq!(second_result, completed(B, NOW + 1_000));
    emit("rejected-tail", &[first_result, second_result], &effects);
}

/// Cache reads do not reorder FIFO and equality is expired.
#[test]
fn memory_capacity_order_and_expiry() {
    let mut cache = TicketMemoryCache::default();
    // fill the exact source cache capacity
    for key in 0..MAX_CACHED_TICKETS {
        let id = key.to_string();
        cache.write(id.clone(), ticket(&id), NOW);
    }
    assert!(cache.read("0", NOW).is_some());
    cache.write("next".into(), ticket("next"), NOW);
    assert_eq!(cache.entries.len(), MAX_CACHED_TICKETS);
    assert!(cache.read("0", NOW).is_none());
    assert!(cache.read("1", NOW + 1_800_000 - 1).is_some());
    assert!(cache.read("1", NOW + 1_800_000).is_none());
}

/// Forget removes only account storage, leaving shared memory intact.
#[test]
fn forget_does_not_evict_process_memory() {
    let effects = Effects::new(vec![Ok(Some(ticket(A)))]);
    let service = Arc::new(TicketLookupService::new(
        effects.clone(),
        ManualSpawner::default(),
    ));
    let first = service.spawner.settle(service.start(request(A, true)));
    assert_eq!(first, completed(A, NOW));
    let mut deletion = pin!(service.forget(SUBJECT, A));
    assert_eq!(
        deletion
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    );
    assert!(effects.0.lock().unwrap().persisted.is_empty());
    let second = service.spawner.settle(service.start(request(A, false)));
    assert_eq!(second, completed(A, NOW));
    assert_eq!(
        effects.0.lock().unwrap().trace,
        [
            "read:fixture-a",
            "settings",
            "provider:fixture-a",
            "write:fixture-a",
            "delete:fixture-a"
        ]
    );
    emit("forget", &[first, second], &effects);
}
