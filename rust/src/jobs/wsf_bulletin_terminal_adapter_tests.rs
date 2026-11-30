use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::persistence::wsf_bulletin_sql::{
    WsfBulletinInsertError, WsfBulletinRow, WsfBulletinSqlBind, WsfBulletinStatement,
    WsfBulletinTimestamp,
};

use super::*;

struct ParsedUrl {
    hash: String,
    hostname: String,
    origin: String,
    pathname: String,
    search: String,
}

#[derive(Default)]
struct Authority {
    aliases: Vec<String>,
}

impl WsfBulletinNormalizationAuthority for Authority {
    type HtmlError = &'static str;
    type ParsedUrl = ParsedUrl;

    /// Convert only the explicit reviewed fixture HTML values.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        match html {
            "<p>Original body</p>" => Ok("Original body".to_owned()),
            "<p>Updated body</p>" => Ok("Updated body".to_owned()),
            "<p>Latest body</p>" => Ok("Latest body".to_owned()),
            "<bad>" => Err("html"),
            _ => Ok("Fixture".to_owned()),
        }
    }

    /// Resolve the two canonical route aliases used by fixture titles.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        self.aliases.push(alias.to_owned());
        match alias.to_ascii_lowercase().as_str() {
            "muk" => Some("MUK".to_owned()),
            "cli" => Some("CLI".to_owned()),
            _ => None,
        }
    }

    /// Resolve the fixture terminal through the reviewed static manifest.
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        (terminal_id == "14").then(|| "mukilteo".to_owned())
    }

    /// Parse the absolute canonical source URL used by terminal refresh fixtures.
    fn parse_whatwg_url(&mut self, url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        let remainder = url.strip_prefix("https://")?;
        let (hostname, path) = remainder.split_once('/')?;
        Some(ParsedUrl {
            hash: String::new(),
            hostname: hostname.to_owned(),
            origin: format!("https://{hostname}"),
            pathname: format!("/{path}"),
            search: String::new(),
        })
    }

    /// Read the reviewed parsed hostname.
    fn whatwg_hostname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hostname.clone()
    }

    /// Read the reviewed parsed pathname.
    fn whatwg_pathname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.pathname.clone()
    }

    /// Read the reviewed parsed query.
    fn whatwg_search(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.search.clone()
    }

    /// Read the reviewed parsed fragment.
    fn whatwg_hash(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hash.clone()
    }

    /// Replace only the reviewed parsed pathname.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        parsed.pathname = pathname.to_owned();
    }

    /// Serialize the reviewed parsed absolute URL.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        format!(
            "{}{}{}{}",
            parsed.origin, parsed.pathname, parsed.search, parsed.hash
        )
    }

    /// Match only the fixture's canonical Ferry FYI host profile.
    fn is_ferry_fyi_public_host(&mut self, hostname: &str) -> bool {
        hostname == "ferry.fyi"
    }
}

#[derive(Default)]
struct Tasks {
    fail_next: bool,
    notifications: Vec<WsfBulletinNotification>,
}

impl WsfBulletinNotificationTaskAuthority for Tasks {
    type Custody = usize;
    type Error = &'static str;

    /// Capture the owned task payload or return it intact on explicit fixture rejection.
    fn start_owned_bulletin_notification_task(
        &mut self,
        notification: WsfBulletinNotification,
    ) -> Result<Self::Custody, WsfBulletinNotificationTaskStartError<Self::Error>> {
        // rejected task starts preserve their original owned payload
        if std::mem::take(&mut self.fail_next) {
            return Err(WsfBulletinNotificationTaskStartError {
                notification: Box::new(notification),
                source: "task",
            });
        }
        let custody = self.notifications.len();
        self.notifications.push(notification);
        Ok(custody)
    }
}

/// Resolve one manually controlled find future after the cache update interleaving.
struct FindFuture {
    ready: Rc<Cell<bool>>,
    result: Option<Result<Option<WsfBulletinRow>, &'static str>>,
}

impl Future for FindFuture {
    type Output = Result<Option<WsfBulletinRow>, &'static str>;

    /// Stay pending until the test releases the exact lookup boundary.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // the unresolved lookup retains its owned row result
        if !self.ready.get() {
            return Poll::Pending;
        }
        Poll::Ready(self.result.take().expect("one find result"))
    }
}

#[derive(Default)]
pub(crate) struct TransportState {
    pub(crate) events: Vec<&'static str>,
    find_ids: Vec<String>,
    pub(crate) inserted_body_text: Vec<String>,
    update_sql: Vec<String>,
}

struct Transport {
    find_ready: Rc<Cell<bool>>,
    find_results: VecDeque<Result<Option<WsfBulletinRow>, &'static str>>,
    insert_results: VecDeque<Result<(), WsfBulletinInsertError<&'static str>>>,
    state: Rc<RefCell<TransportState>>,
    timestamps: VecDeque<WsfBulletinTimestamp>,
    update_results: VecDeque<Result<(), &'static str>>,
}

impl Transport {
    /// Construct one transport whose first lookup is controlled by the caller.
    fn new(find_ready: Rc<Cell<bool>>) -> Self {
        Self {
            find_ready,
            find_results: VecDeque::from([Ok(None)]),
            insert_results: VecDeque::from([Ok(())]),
            state: Rc::new(RefCell::new(TransportState::default())),
            timestamps: VecDeque::from([
                WsfBulletinTimestamp { unix_micros: 100 },
                WsfBulletinTimestamp { unix_micros: 200 },
            ]),
            update_results: VecDeque::from([Ok(())]),
        }
    }
}

impl WsfBulletinSqlTransport for Transport {
    type Error = &'static str;
    type FindFuture<'a> = FindFuture;
    type InsertFuture<'a> = std::future::Ready<Result<(), WsfBulletinInsertError<Self::Error>>>;
    type UpdateFuture<'a> = std::future::Ready<Result<(), Self::Error>>;

    /// Sample one deterministic managed timestamp.
    fn timestamp_now(&mut self) -> WsfBulletinTimestamp {
        self.state.borrow_mut().events.push("clock");
        self.timestamps.pop_front().expect("queued timestamp")
    }

    /// Capture the bound ID and return the controlled lookup future.
    fn find_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::FindFuture<'a> {
        let WsfBulletinSqlBind::Text(id) = statement.binds[0] else {
            panic!("find must bind text ID")
        };
        let mut state = self.state.borrow_mut();
        state.events.push("find");
        state.find_ids.push(id.to_owned());
        FindFuture {
            ready: self.find_ready.clone(),
            result: Some(self.find_results.pop_front().expect("queued find")),
        }
    }

    /// Capture the post-find body-text bind before returning the insert result.
    fn insert_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        let WsfBulletinSqlBind::Text(body_text) = statement.binds[1] else {
            panic!("insert bodyText must be text")
        };
        let mut state = self.state.borrow_mut();
        state.events.push("insert");
        state.inserted_body_text.push(body_text.to_owned());
        std::future::ready(self.insert_results.pop_front().expect("queued insert"))
    }

    /// Capture inactive lifecycle SQL before returning its fixture result.
    fn update_bulletins<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        let mut state = self.state.borrow_mut();
        state.events.push("update");
        state.update_sql.push(statement.sql.clone());
        std::future::ready(self.update_results.pop_front().expect("queued update"))
    }
}

/// Poll one future exactly once with an inert waker.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// Drive one fixture future that is expected to settle immediately.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    // every non-controlled fixture future must settle on its first poll
    match poll_once(future.as_mut()) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Construct one canonical terminal refresh bulletin record.
fn record(body_html: &str, title: &str, date: f64) -> TerminalBulletinRecord {
    TerminalBulletinRecord {
        body_html: body_html.to_owned(),
        date,
        terminal_id: "14".to_owned(),
        title: title.to_owned(),
        url: "https://ferry.fyi/mukilteo/alerts".to_owned(),
    }
}

#[test]
fn creation_task_keeps_original_revision_while_post_find_persistence_reads_latest_cache() {
    let mut adapter =
        WsfBulletinTerminalAdapter::new(1_795_550_400.0, Authority::default(), Tasks::default());
    let created = adapter
        .get_or_update(&record(
            "<p>Original body</p>",
            "MUK/CLI - Alert - Terminal closure",
            1_795_550_410.0,
        ))
        .expect("created bulletin");
    assert!(created.was_created);
    assert!(matches!(
        created.notification,
        WsfBulletinTerminalNotification::DetachedTaskCustody(0)
    ));

    let find_ready = Rc::new(Cell::new(false));
    let mut transport = Transport::new(find_ready.clone());
    let state = transport.state.clone();
    {
        let mut persistence = std::pin::pin!(persist_wsf_terminal_bulletin(
            &created.bulletin,
            1_795_550_420.0,
            &mut transport,
        ));
        assert!(poll_once(persistence.as_mut()).is_pending());
        let updated = adapter
            .get_or_update(&record(
                "<p>Latest body</p>",
                "MUK/CLI - Alert - Terminal closure",
                1_795_550_410.0,
            ))
            .expect("existing bulletin updates");
        assert!(!updated.was_created);
        assert!(created.bulletin.same_object(&updated.bulletin));
        assert!(matches!(
            updated.notification,
            WsfBulletinTerminalNotification::Existing
        ));
        find_ready.set(true);
        assert_eq!(
            poll_once(persistence.as_mut()),
            Poll::Ready(Ok(WsfBulletinPersistOutcome::Created))
        );
    }

    let (_, tasks) = adapter.into_authorities();
    assert_eq!(tasks.notifications.len(), 1);
    assert_eq!(tasks.notifications[0].body_text, "Original body");
    assert_eq!(
        tasks.notifications[0].url.as_deref(),
        Some("https://ferry.fyi/mukilteo/alerts")
    );
    assert_eq!(state.borrow().inserted_body_text, ["Latest body"]);
    assert_eq!(state.borrow().events, ["find", "clock", "insert"]);
    let original_body = &tasks.notifications[0].body_text;
    let persisted_body = state.borrow().inserted_body_text[0].clone();
    // project only source-visible persistence operations while SQL tests own managed clocks
    let events = state
        .borrow()
        .events
        .iter()
        .filter(|event| **event != "clock")
        .map(|event| format!("{event:?}"))
        .collect::<Vec<_>>()
        .join(",");
    println!("TRACE [\"bulletin-post-find\",[{original_body:?},{persisted_body:?},[{events}]]]");
}

#[test]
fn skipped_creation_guards_never_start_detached_tasks() {
    let mut adapter =
        WsfBulletinTerminalAdapter::new(1_795_550_400.0, Authority::default(), Tasks::default());
    let low = adapter
        .get_or_update(&record(
            "<p>Original body</p>",
            "MUK/CLI - Customer survey",
            1_795_550_410.0,
        ))
        .expect("low bulletin skips");
    let old = adapter
        .get_or_update(&record(
            "<p>Original body</p>",
            "MUK/CLI - Old notice",
            1_795_550_399.0,
        ))
        .expect("old bulletin skips");

    assert!(matches!(
        low.notification,
        WsfBulletinTerminalNotification::Skipped(WsfBulletinNotificationSkip::NonHighPriority)
    ));
    assert!(matches!(
        old.notification,
        WsfBulletinTerminalNotification::Skipped(WsfBulletinNotificationSkip::Old)
    ));
    let (authority, tasks) = adapter.into_authorities();
    assert!(tasks.notifications.is_empty());
    assert!(authority.aliases.is_empty());
}

#[test]
fn task_start_failure_returns_original_payload_and_cache_retry_does_not_duplicate() {
    let tasks = Tasks {
        fail_next: true,
        notifications: Vec::new(),
    };
    let mut adapter = WsfBulletinTerminalAdapter::new(1_795_550_400.0, Authority::default(), tasks);
    let input = record(
        "<p>Original body</p>",
        "MUK/CLI - Alert - Terminal closure",
        1_795_550_410.0,
    );
    let error = match adapter.get_or_update(&input) {
        Ok(_) => panic!("task authority must reject once"),
        Err(error) => error,
    };
    let WsfBulletinTerminalCacheError::NotificationTask { bulletin, source } = error else {
        panic!("expected task-start failure")
    };
    assert_eq!(source.source, "task");
    assert_eq!(source.notification.body_text, "Original body");
    let retried = adapter
        .get_or_update(&input)
        .expect("cached retry is an update");
    assert!(bulletin.same_object(&retried.bulletin));
    assert!(matches!(
        retried.notification,
        WsfBulletinTerminalNotification::Existing
    ));
    let (_, tasks) = adapter.into_authorities();
    assert!(tasks.notifications.is_empty());
}

#[test]
fn persistence_integer_failure_occurs_after_find_and_mark_inactive_uses_sql_adapter() {
    let mut adapter = WsfBulletinTerminalAdapter::new(0.0, Authority::default(), Tasks::default());
    let created = adapter
        .get_or_update(&record(
            "<p>Original body</p>",
            "MUK/CLI - Alert - Terminal closure",
            f64::from(i32::MAX) + 1.0,
        ))
        .expect("cache accepts JavaScript date");
    let find_ready = Rc::new(Cell::new(true));
    let mut transport = Transport::new(find_ready);
    let state = transport.state.clone();

    let result = block_on_ready(persist_wsf_terminal_bulletin(
        &created.bulletin,
        1_795_550_420.0,
        &mut transport,
    ));
    assert!(matches!(
        result,
        Err(WsfBulletinTerminalPersistError::Integer(
            WsfBulletinIntegerError {
                field: crate::persistence::wsf_bulletin_sql::WsfBulletinIntegerField::Date,
                ..
            }
        ))
    ));
    assert_eq!(state.borrow().events, ["find"]);

    let active_ids = [adapter.bulletin_id(&created.bulletin)];
    block_on_ready(
        crate::persistence::wsf_bulletin_sql::mark_inactive_wsf_bulletins_for_terminal(
            &mut transport,
            "14",
            &active_ids,
            1_795_550_420.0,
        ),
    )
    .expect("inactive update settles");
    assert_eq!(state.borrow().events, ["find", "clock", "update"]);
    assert!(state.borrow().update_sql[0].contains("NOT IN"));
}

#[test]
fn sorting_retains_handle_identity_and_source_priority_order() {
    let mut adapter = WsfBulletinTerminalAdapter::new(0.0, Authority::default(), Tasks::default());
    let info = adapter
        .get_or_update(&record("<p>Original body</p>", "parking notice", 9.0))
        .expect("info fixture");
    let high_old = adapter
        .get_or_update(&record("<p>Original body</p>", "high old", 3.0))
        .expect("old high fixture");
    let high_new = adapter
        .get_or_update(&record("<p>Original body</p>", "high new", 4.0))
        .expect("new high fixture");
    let sorted = adapter.sort(vec![
        info.bulletin.clone(),
        high_old.bulletin.clone(),
        high_new.bulletin.clone(),
    ]);

    assert!(sorted[0].same_object(&high_new.bulletin));
    assert!(sorted[1].same_object(&high_old.bulletin));
    assert!(sorted[2].same_object(&info.bulletin));
}

/// Reuse the actual cache and SQL fixture in the terminal integration test.
pub(crate) fn terminal_bulletin_integration_fixture() -> (
    WsfBulletinTerminalAdapter<
        impl WsfBulletinNormalizationAuthority<HtmlError = &'static str>,
        impl WsfBulletinNotificationTaskAuthority<Error = &'static str>,
    >,
    impl WsfBulletinSqlTransport<Error = &'static str>,
    Rc<RefCell<TransportState>>,
) {
    terminal_bulletin_fixture_with_find_gate(Rc::new(Cell::new(true)))
}

/// Reuse the same SQL fixture while retaining a caller-controlled find completion.
pub(crate) fn terminal_bulletin_fixture_with_find_gate(
    find_ready: Rc<Cell<bool>>,
) -> (
    WsfBulletinTerminalAdapter<
        impl WsfBulletinNormalizationAuthority<HtmlError = &'static str>,
        impl WsfBulletinNotificationTaskAuthority<Error = &'static str>,
    >,
    impl WsfBulletinSqlTransport<Error = &'static str>,
    Rc<RefCell<TransportState>>,
) {
    let adapter =
        WsfBulletinTerminalAdapter::new(1_795_550_000.0, Authority::default(), Tasks::default());
    let mut transport = Transport::new(find_ready);
    transport.update_results.push_back(Ok(()));
    transport
        .timestamps
        .push_back(WsfBulletinTimestamp { unix_micros: 300 });
    let state = transport.state.clone();
    (adapter, transport, state)
}
