use std::{
    collections::VecDeque,
    future::{Future, poll_fn, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::public_content_read::{
    PUBLIC_ANNOUNCEMENT_READ, PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicContent,
    PublicCrawlerAccess, StoredCrawlerPolicy, read_public_content,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Case {
    Existing,
    Created,
    Race,
    RaceMissing,
    BeginFail,
    ReadFail,
    CreateFail,
    CommitFail,
    ReadAndCommitFail,
    OutsideReadFail,
    AnnouncementsFail,
}

struct Transport {
    case: Case,
    trace: Vec<&'static str>,
    bind: Option<PublicSiteControlCreateBind>,
    clock_reads: usize,
}

impl Transport {
    /// Retain one explicit modeled driver outcome without executing SQL.
    fn new(case: Case) -> Self {
        Self {
            case,
            trace: Vec::new(),
            bind: None,
            clock_reads: 0,
        }
    }
}

/// Return deliberately non-default persisted fields to prove row custody.
fn row() -> PublicSiteControlRow {
    PublicSiteControlRow {
        crawler_policy: StoredCrawlerPolicy {
            ai_crawlers: Some("disallow".to_owned()),
            disallow_paths: Some(vec![Some("/admin".to_owned())]),
        },
        leaderboard_indexing_enabled: false,
        leaderboard_sharing_enabled: false,
        maintenance_enabled: true,
        maintenance_message: "Existing control".to_owned(),
    }
}

impl PublicContentSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// Issue the actual internal transaction token or fail before any read.
    fn begin_site_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.push("begin");
        ready(match self.case {
            Case::BeginFail => Err("begin"),
            _ => Ok(7),
        })
    }

    /// Verify exact prepared statement, key/default request and transaction scope.
    fn select_site_control<'a>(
        &'a mut self,
        scope: PublicSiteControlReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, PUBLIC_SITE_CONTROL_SELECT_SQL);
        assert_eq!(request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        ready(match scope {
            PublicSiteControlReadScope::Inside(token) => {
                assert_eq!(*token, 7);
                self.trace.push("inside-read");
                match self.case {
                    Case::Existing | Case::CommitFail => Ok(Some(row())),
                    Case::ReadFail | Case::ReadAndCommitFail => Err("read"),
                    _ => Ok(None),
                }
            }
            PublicSiteControlReadScope::Outside => {
                self.trace.push("outside-read");
                match self.case {
                    Case::RaceMissing => Ok(None),
                    Case::OutsideReadFail => Err("outside"),
                    Case::Race => Ok(Some(row())),
                    _ => panic!("unexpected outside read"),
                }
            }
        })
    }

    /// Capture the single source timestamp only on the creation branch.
    fn sample_site_control_create_millis(&mut self) -> i64 {
        self.clock_reads += 1;
        1_775_000_000_000
    }

    /// Only the exact singleton key conflict may produce an absent returned row.
    fn insert_site_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, PUBLIC_SITE_CONTROL_CREATE_SQL);
        assert_eq!(bind.request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        assert!(!bind.ads_enabled);
        assert_eq!(bind.created_updated_at_millis, 1_775_000_000_000);
        self.trace.push("create");
        self.bind = Some(bind);
        ready(match self.case {
            Case::Race | Case::RaceMissing | Case::OutsideReadFail => Ok(None),
            Case::CreateFail => Err("create"),
            Case::Created => Ok(Some(row())),
            _ => panic!("unexpected insert"),
        })
    }

    /// Record the finally commit, including error precedence on rejection.
    fn commit_site_control(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 7);
        self.trace.push("commit");
        ready(match self.case {
            Case::CommitFail | Case::ReadAndCommitFail => Err("commit"),
            _ => Ok(()),
        })
    }

    /// Return only the database's ordered published fields without a local re-sort.
    fn select_public_announcements(
        &mut self,
        sql: &'static str,
        request: PublicAnnouncementRead,
    ) -> impl Future<Output = Result<Vec<PublicAnnouncement>, Self::Error>> + Send {
        assert_eq!(sql, PUBLIC_ANNOUNCEMENT_SELECT_SQL);
        assert_eq!(request, PUBLIC_ANNOUNCEMENT_READ);
        self.trace.push("announcements");
        ready(match self.case {
            Case::AnnouncementsFail => Err("announcements"),
            _ => Ok(vec![
                PublicAnnouncement {
                    id: "b".to_owned(),
                    title: "Newest".to_owned(),
                    body: "Body B".to_owned(),
                },
                PublicAnnouncement {
                    id: "a".to_owned(),
                    title: "Older".to_owned(),
                    body: "Body A".to_owned(),
                },
            ]),
        })
    }
}

/// Poll one fully inert ready driver sequence without a runtime dependency.
fn run<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert driver must settle"),
    }
}

/// Emit the actual SQL projection and compare all installed findOrCreate branches.
#[test]
fn matches_actual_installed_model_queries_and_transaction_outcomes() {
    // the source generator inlines the singleton literal; the Rust driver binds it
    println!(
        "CONTENT_SQL\tsite\t{}",
        PUBLIC_SITE_CONTROL_SELECT_SQL.replace("$1", "'public'")
    );
    println!("CONTENT_SQL\tannouncements\t{PUBLIC_ANNOUNCEMENT_SELECT_SQL}");
    let mut create = Transport::new(Case::Created);
    assert_eq!(
        run(load_public_site_control(
            &mut create,
            PUBLIC_SITE_CONTROL_READ_OR_CREATE
        )),
        Ok(row())
    );
    let bind = create.bind.expect("actual creation bind");
    let defaults = bind.request.defaults;
    assert!(defaults.crawler_disallow_paths.is_empty());
    assert_eq!(create.clock_reads, 1);
    println!(
        "CONTENT_CREATE\t{}\t{}\t[]\t{}\t{}\t{}\t{}\t{}\tsame-clock",
        bind.request.key,
        defaults.crawler_ai_crawlers,
        defaults.leaderboard_indexing_enabled,
        defaults.leaderboard_sharing_enabled,
        defaults.maintenance_enabled,
        defaults.maintenance_message,
        bind.ads_enabled
    );
    // exercise every actual installed transaction outcome and record its complete sequence
    for (case, name, expected) in [
        (Case::Existing, "existing", Ok(row())),
        (Case::Created, "created", Ok(row())),
        (Case::Race, "race", Ok(row())),
        (
            Case::RaceMissing,
            "race-missing",
            Err(PublicContentSqlError::ConflictMissing),
        ),
        (
            Case::BeginFail,
            "begin-fail",
            Err(PublicContentSqlError::Begin("begin")),
        ),
        (
            Case::ReadFail,
            "read-fail",
            Err(PublicContentSqlError::Read("read")),
        ),
        (
            Case::CreateFail,
            "create-fail",
            Err(PublicContentSqlError::Create("create")),
        ),
        (
            Case::CommitFail,
            "commit-fail",
            Err(PublicContentSqlError::Commit("commit")),
        ),
    ] {
        let mut transport = Transport::new(case);
        let actual = run(load_public_site_control(
            &mut transport,
            PUBLIC_SITE_CONTROL_READ_OR_CREATE,
        ));
        assert_eq!(actual, expected);
        let outcome = match actual {
            Ok(_) => "ok",
            Err(PublicContentSqlError::ConflictMissing) => "conflict-missing",
            Err(_) => "error",
        };
        assert_eq!(
            transport.clock_reads,
            usize::from(matches!(
                case,
                Case::Created | Case::Race | Case::RaceMissing | Case::CreateFail
            ))
        );
        println!(
            "CONTENT_TX\t{name}\t{}\t{outcome}",
            transport.trace.join(",")
        );
    }
}

/// A failure in the source finally commit overrides the earlier lookup rejection.
#[test]
fn preserves_commit_failure_precedence_and_conflict_read_error() {
    let mut both = Transport::new(Case::ReadAndCommitFail);
    assert_eq!(
        run(load_public_site_control(
            &mut both,
            PUBLIC_SITE_CONTROL_READ_OR_CREATE
        )),
        Err(PublicContentSqlError::Commit("commit"))
    );
    assert_eq!(both.trace, ["begin", "inside-read", "commit"]);
    let mut outside = Transport::new(Case::OutsideReadFail);
    assert_eq!(
        run(load_public_site_control(
            &mut outside,
            PUBLIC_SITE_CONTROL_READ_OR_CREATE
        )),
        Err(PublicContentSqlError::Read("outside"))
    );
    assert_eq!(
        outside.trace,
        ["begin", "inside-read", "create", "outside-read", "commit"]
    );
}

/// The independent announcement query preserves source order and rejects read failure.
#[test]
fn keeps_published_notice_order_and_no_default_on_failure() {
    let mut transport = Transport::new(Case::Existing);
    let rows = run(load_public_announcements(
        &mut transport,
        PUBLIC_ANNOUNCEMENT_READ,
    ))
    .expect("published rows");
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert_eq!(transport.trace, ["announcements"]);
    let mut failed = Transport::new(Case::AnnouncementsFail);
    assert_eq!(
        run(load_public_announcements(
            &mut failed,
            PUBLIC_ANNOUNCEMENT_READ
        )),
        Err(PublicContentSqlError::Announcements("announcements"))
    );
}

type ReadResult<T> = Result<T, PublicContentSqlError<&'static str>>;
type OwnedRead = Box<dyn FnOnce() + Send>;

struct Completion<T> {
    result: Option<ReadResult<T>>,
    waker: Option<Waker>,
}

struct Receipt<T>(Arc<Mutex<Completion<T>>>);

impl<T: Send + 'static> StartedPublicContentRead for Receipt<T> {
    type Output = T;
    type Error = PublicContentSqlError<&'static str>;

    /// Observe completion without retaining the queued operation itself.
    fn settle(self) -> impl Future<Output = ReadResult<T>> + Send {
        poll_fn(move |cx| {
            let mut completion = self.0.lock().expect("fixture completion");
            // do not block the waiter while an independently owned operation is pending
            if let Some(result) = completion.result.take() {
                Poll::Ready(result)
            } else {
                completion.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
    }
}

#[derive(Default)]
struct OwnerState {
    issued: Vec<PublicContentSqlReadKind>,
    queued: VecDeque<OwnedRead>,
    completed: usize,
}

#[derive(Clone)]
struct Owner {
    state: Arc<Mutex<OwnerState>>,
    site: Case,
    announcements: Case,
}

impl Owner {
    /// Construct independent transport outcomes and one deterministic owned task queue.
    fn new(site: Case, announcements: Case) -> Self {
        Self {
            state: Arc::new(Mutex::new(OwnerState::default())),
            site,
            announcements,
        }
    }

    /// Settle one already issued operation outside the queue lock.
    fn drive_one(&self) {
        let task = self
            .state
            .lock()
            .expect("owner queue")
            .queued
            .pop_front()
            .expect("issued SQL operation");
        task();
        self.state.lock().expect("owner queue").completed += 1;
    }
}

impl PublicContentSqlTaskOwner for Owner {
    type Transport = Transport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Supply a separate transport to each already identified source branch.
    fn transport(&mut self, kind: PublicContentSqlReadKind) -> Self::Transport {
        self.state.lock().expect("owner queue").issued.push(kind);
        Transport::new(match kind {
            PublicContentSqlReadKind::SiteControl => self.site,
            PublicContentSqlReadKind::Announcements => self.announcements,
        })
    }

    /// Transfer the actual SQL future to the owner before a receipt can observe it.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = ReadResult<T>> + Send + 'static,
    ) -> Self::Read<T> {
        let completion = Arc::new(Mutex::new(Completion {
            result: None,
            waker: None,
        }));
        let publisher = Arc::clone(&completion);
        self.state
            .lock()
            .expect("owner queue")
            .queued
            .push_back(Box::new(move || {
                let result = run(operation);
                let waker = {
                    let mut held = publisher.lock().expect("fixture completion");
                    held.result = Some(result);
                    held.waker.take()
                };
                // wake after releasing the result lock
                if let Some(waker) = waker {
                    waker.wake();
                }
            }));
        Receipt(completion)
    }
}

/// Retain the result of both actual SQL task owners for downstream composition tests.
pub(crate) fn fixture_content_from_sql_owner() -> PublicContent {
    let owner = Owner::new(Case::Existing, Case::Existing);
    let mut effects = PublicContentSqlEffects::new(owner.clone());
    let mut result = pin!(read_public_content(&mut effects));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(result.as_mut().poll(&mut cx).is_pending());
    assert_eq!(
        owner.state.lock().expect("owner queue").issued,
        [
            PublicContentSqlReadKind::SiteControl,
            PublicContentSqlReadKind::Announcements
        ]
    );
    owner.drive_one();
    assert!(result.as_mut().poll(&mut cx).is_pending());
    owner.drive_one();
    let Poll::Ready(Ok(content)) = result.as_mut().poll(&mut cx) else {
        panic!("both SQL owners settled")
    };
    content
}

/// Prove the public service really dispatches both SQL owners, not a copied result fixture.
#[test]
fn actual_sql_adapter_preserves_independent_started_custody() {
    let content = fixture_content_from_sql_owner();
    assert_eq!(
        content
            .announcements
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert_eq!(
        content.crawler_policy.ai_crawlers,
        PublicCrawlerAccess::Disallow
    );
    assert_eq!(content.crawler_policy.disallow_paths, ["/admin"]);
    assert!(!content.leaderboard_indexing_enabled);
    assert!(content.maintenance.enabled);
    assert_eq!(content.maintenance.message, "Existing control");

    let owner = Owner::new(Case::BeginFail, Case::Existing);
    let mut effects = PublicContentSqlEffects::new(owner.clone());
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut result = pin!(read_public_content(&mut effects));
        // drive only the first operation and observe the source fast failure
        assert!(result.as_mut().poll(&mut cx).is_pending());
        owner.drive_one();
        assert_eq!(
            result.as_mut().poll(&mut cx),
            Poll::Ready(Err(PublicContentSqlError::Begin("begin")))
        );
    }
    // the independently queued notice query cannot disappear with the returned waiter
    assert_eq!(owner.state.lock().expect("owner queue").queued.len(), 1);
    owner.drive_one();
    assert_eq!(owner.state.lock().expect("owner queue").completed, 2);
}

/// Reject any detached key, defaults or nonpublic announcement request before DB effects.
#[test]
fn rejects_noncanonical_requests_before_transport_admission() {
    let detached = PublicSiteControlReadOrCreate {
        key: "unrelated",
        ..PUBLIC_SITE_CONTROL_READ_OR_CREATE
    };
    let altered_defaults = PublicSiteControlReadOrCreate {
        defaults: crate::api::public_content_read::PublicSiteControlDefaults {
            maintenance_enabled: true,
            ..PUBLIC_SITE_CONTROL_READ_OR_CREATE.defaults
        },
        ..PUBLIC_SITE_CONTROL_READ_OR_CREATE
    };
    let unpublished = PublicAnnouncementRead {
        published: false,
        ..PUBLIC_ANNOUNCEMENT_READ
    };
    let altered_order = PublicAnnouncementRead {
        order: &[],
        ..PUBLIC_ANNOUNCEMENT_READ
    };
    let mut transport = Transport::new(Case::Existing);
    // both singleton request dimensions must remain fixed before beginning a transaction
    for request in [detached, altered_defaults] {
        assert_eq!(
            run(load_public_site_control(&mut transport, request)),
            Err(PublicContentSqlError::NoncanonicalRequest)
        );
    }
    // no noncanonical notice query reaches the driver
    for request in [unpublished, altered_order] {
        assert_eq!(
            run(load_public_announcements(&mut transport, request)),
            Err(PublicContentSqlError::NoncanonicalRequest)
        );
    }
    assert!(transport.trace.is_empty());
    assert_eq!(transport.clock_reads, 0);

    let owner = Owner::new(Case::Existing, Case::Existing);
    let mut effects = PublicContentSqlEffects::new(owner.clone());
    let site = effects.start_site_control_read_or_create(detached);
    let notices = effects.start_published_announcements(unpublished);
    assert!(owner.state.lock().expect("owner queue").issued.is_empty());
    owner.drive_one();
    owner.drive_one();
    assert_eq!(
        run(site.settle()),
        Err(PublicContentSqlError::NoncanonicalRequest)
    );
    assert_eq!(
        run(notices.settle()),
        Err(PublicContentSqlError::NoncanonicalRequest)
    );
}
