//! Qualify actual WSF scheduling and final send custody with isolated providers.

use super::*;

/// Verify live WSF and Jobs custody using just marked SQL and trusted loopback providers.
pub(crate) async fn verify_disposable_wsf_notifications(
    database: &ReadinessDatabase,
    endpoint: SocketAddr,
    roots: RootCertStore,
    push: Arc<push_runtime::Runtime>,
    owner_loss: bool,
) -> Result<(), LiveSchedulerError> {
    use ferry_application::api::bulletin_refresh::BulletinFreshness;

    database
        .verify_fixture()
        .await
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let actor = Arc::new(
        TerminalActor::start(
            crate::terminal_dock_sql::Database::new(database),
            crate::wsf_bulletin_sql::Database::new(database),
            crate::wsf_schedule_sql::Database::new(database),
            crate::wsf_short_sql::Database::new(database),
            None,
            true,
        )
        .await
        .map_err(|_| LiveSchedulerError::Runtime)?,
    );
    let bulletins = Arc::new(BulletinPublication::new());
    let (scheduler, fixture) = launch_fixture(
        database,
        endpoint,
        roots,
        Arc::clone(&push),
        Arc::clone(&actor),
        Arc::clone(&bulletins),
    )
    .await?;
    let requests = scheduler.operation_requests();
    let pool = database.pool(1);
    let checked = async {
        // allow ordinary composite startup to settle during the held bulletin request
        timeout(Duration::from_secs(4), async {
            loop {
                if scheduler.snapshot().completed_operations >= 1
                    && notification_fixture_count(&pool, "receipt").await? >= 1
                {
                    return Ok::<_, LiveSchedulerError>(());
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .map_err(|_| LiveSchedulerError::Verification)??;
        let before_failed = bulletins.bulletin_source_updated_at();
        let short_before = fixture.short_completions.load(Ordering::Acquire);
        fixture
            .reject_terminal_settlement
            .store(true, Ordering::Release);
        match notification_fixture_refresh(&requests, true).await {
            Err(LiveSchedulerError::Ownership) => {}
            observed => {
                eprintln!("notification fixture invalid failed settlement {observed:?}");
                return Err(LiveSchedulerError::Verification);
            }
        }
        // cache SQL may have applied while the send and freshness remain inert
        if bulletins.bulletin_source_updated_at() != before_failed
            || notification_fixture_count(&pool, "settlement").await? != 1
        {
            return Err(LiveSchedulerError::Verification);
        }
        notification_fixture_refresh(&requests, false).await?;
        // fill the pending tail while the first batch still owns its in-flight slot
        for _ in 0..2 {
            notification_fixture_refresh(&requests, true).await?;
        }
        if !matches!(
            notification_fixture_refresh(&requests, true).await,
            Err(LiveSchedulerError::NotificationDeferred)
        ) || notification_fixture_count(&pool, "deferred").await? != 0
        {
            return Err(LiveSchedulerError::Verification);
        }
        timeout(Duration::from_secs(4), async {
            loop {
                if fixture.short_completions.load(Ordering::Acquire) >= short_before + 2
                    && notification_fixture_count(&pool, "phase").await? >= 2
                {
                    return Ok::<_, LiveSchedulerError>(());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| LiveSchedulerError::Verification)??;
        // the first held request cannot monopolize phase writes or refresh settlement
        if notification_fixture_count(&pool, "receipt").await? != 1
            || notification_fixture_count(&pool, "intent").await? != 0
        {
            return Err(LiveSchedulerError::Verification);
        }
        println!("notification-fixture release");
        notification_fixture_wait(&pool, "receipt", 12).await?;
        notification_fixture_refresh(&requests, true).await?;
        notification_fixture_wait(&pool, "receipt", 14).await?;

        // force the same committed source generation without admitting any repeat
        notification_fixture_refresh(&requests, true).await?;

        // deliver a confirmed public cancellation after the independent lifecycle witness
        println!("notification-fixture cancel");
        notification_fixture_wait(&pool, "cancellation-receipt", 2).await?;
        notification_fixture_refresh(&requests, true).await?;
        notification_fixture_wait(&pool, "rule-removal-receipt", 1).await?;

        // pause while one physical attempt holds the first destination
        notification_fixture_refresh(&requests, true).await?;
        notification_fixture_wait(&pool, "pause-receipt", 1).await?;
        notification_fixture_pause(&pool, true).await?;
        println!("notification-fixture release-pause");
        notification_fixture_wait(&pool, "paused", 1).await?;
        // subsequent physical traffic must stop at the shared pause gate
        if notification_fixture_count(&pool, "pause-receipt").await? != 1 {
            return Err(LiveSchedulerError::Verification);
        }
        notification_fixture_pause(&pool, false).await?;

        // both shutdown modes revoke unsent work while Jobs owns the in-flight call
        notification_fixture_refresh(&requests, true).await?;
        notification_fixture_wait(&pool, "owner-receipt", 1).await?;
        if owner_loss {
            terminate_disposable_owner(database).await?;
            timeout(Duration::from_secs(2), async {
                while scheduler.snapshot().phase != LiveSchedulerPhase::Lost {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .map_err(|_| LiveSchedulerError::Verification)?;
        } else {
            scheduler.stop_admission();
            tokio::time::sleep(Duration::from_millis(100)).await;
            // a graceful drain must keep the owner lock while transport is held
            if notification_fixture_count(&pool, "physical-owner").await? != 1 {
                return Err(LiveSchedulerError::Verification);
            }
        }
        println!("notification-fixture release-owner");
        Ok::<_, LiveSchedulerError>(())
    }
    .await;
    // always release an intentionally held fixture response before draining
    println!("notification-fixture release-all");
    let drained = scheduler.shutdown().await;
    actor
        .close()
        .await
        .map_err(|_| LiveSchedulerError::Runtime)?;
    let final_receipts = notification_fixture_count(&pool, "owner-receipt").await;
    let final_locks = notification_fixture_count(&pool, "physical-owner").await;
    pool.close().await;
    checked?;
    let evidence = drained?;
    let expected = if owner_loss {
        LiveSchedulerPhase::Lost
    } else {
        LiveSchedulerPhase::Stopped
    };
    // the started request settled with no successor traffic or surviving owner lock
    if evidence.phase != expected || final_receipts? != 1 || final_locks? != 0 {
        return Err(LiveSchedulerError::Verification);
    }
    verify_fixture_account_urls(database, &push).await
}

/// drive url-less and root-relative account payloads through real recipient and provider custody
async fn verify_fixture_account_urls(
    database: &ReadinessDatabase,
    push: &Arc<push_runtime::Runtime>
) -> Result<(), LiveSchedulerError> {
    use crate::{wsf_notification_port::WsfNotificationPort, wsf_notification_runner::{Candidate, Category}};
    use ferry_application::jobs::{
        alert_subscription_rules::AlertSubscriptionChannel,
        push_queue_submit::PushSendResult,
        wsf_notification_recipients::{NotificationRecipientData, WsfNotificationRecipients}
    };

    let fence = Arc::new(AtomicBool::new(true));
    let mut port = WsfNotificationPort::new(database, Arc::clone(push));
    port.set_fence(Arc::clone(&fence));
    let mut recipients = WsfNotificationRecipients::new(port);
    let outcome = async {
        let date = (system_now_millis()? / 1_000).to_string();
        // capture both payload profiles at their ordinary account handoff
        for (title, url) in [("Fixture without URL", None), ("Fixture relative URL", Some("/seattle/alerts"))] {
            let candidate = Candidate {
                category: Category::Bulletin {
                    channel: AlertSubscriptionChannel::ServiceAlerts,
                    data: NotificationRecipientData {
                        body: "Fixture account notice.".to_owned(), title: title.to_owned(),
                        terminal_id: "7".to_owned(), date: date.clone(), url: url.map(str::to_owned)
                    }
                },
                expires: SystemTime::now() + Duration::from_secs(60)
            };
            let (messages, _) = WsfNotificationPort::recipient_page(&mut recipients, &candidate, None)
                .await.map_err(|_| LiveSchedulerError::Verification)?;
            // only the original subscribed account has two eligible destinations
            if messages.len() != 2 {
                return Err(LiveSchedulerError::Verification);
            }
            // preserve the ready device order at the synthetic wire capture
            for message in messages {
                let sent = push.submit_wsf_until(message, Arc::clone(&fence), candidate.expires).await
                    .map_err(|_| LiveSchedulerError::Verification)?;
                // the provider must accept each visible fixture envelope
                if sent != PushSendResult::AcceptedByProvider {
                    return Err(LiveSchedulerError::Verification);
                }
            }
        }
        Ok(())
    }.await;
    recipients.port_mut().close().await;
    outcome
}

/// run the qualified scheduler against the exact actor used by the fixture web listener
pub(crate) async fn launch_notification_flow_fixture(
    database: &ReadinessDatabase,
    endpoint: SocketAddr,
    roots: RootCertStore,
    push: Arc<push_runtime::Runtime>,
    actor: Arc<TerminalActor>,
    bulletins: Arc<BulletinPublication>,
) -> Result<LiveSchedulerHandle, LiveSchedulerError> {
    let (handle, _) = launch_fixture(database, endpoint, roots, push, actor, bulletins).await?;
    Ok(handle)
}

/// construct a loopback-only notifying owner after proving disposable database provenance
async fn launch_fixture(
    database: &ReadinessDatabase,
    endpoint: SocketAddr,
    roots: RootCertStore,
    push: Arc<push_runtime::Runtime>,
    actor: Arc<TerminalActor>,
    bulletins: Arc<BulletinPublication>,
) -> Result<(LiveSchedulerHandle, Arc<NotificationFixture>), LiveSchedulerError> {
    database
        .verify_fixture()
        .await
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let noaa = HttpsClient::new(endpoint, roots.clone(), Authority::NoaaCoops)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let open_meteo = HttpsClient::new(endpoint, roots.clone(), Authority::OpenMeteoForecast)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let wsf =
        wsf_https::Transport::local(endpoint, roots).map_err(|_| LiveSchedulerError::Provider)?;
    let access_code = "fixture push source".to_owned();
    let provider = wsf_live::WsfLiveProvider::new(wsf.clone(), access_code.clone())
        .map_err(|()| LiveSchedulerError::Configuration)?;
    let fixture = Arc::new(NotificationFixture {
        reject_terminal_settlement: AtomicBool::new(false),
        short_completions: AtomicU64::new(0),
    });
    // admit an older bulletin that the fixture first observes after this source startup
    let startup = system_now_millis()? as f64 / 1_000.0 - 2.0 * 3_600.0;
    let base = WsfSailingLifecycleBaseUrl::new("https://ferry.fyi")
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let mut config = LiveSchedulerConfig::disposable();
    config.mail_fixture_only = true;
    config.notification_fixture = Some(Arc::clone(&fixture));
    let scheduler = launch_with_clients(
        database,
        noaa,
        open_meteo,
        Some(WsfRuntime {
            actor: Arc::clone(&actor),
            bulletins: Arc::clone(&bulletins),
            notifications: Some(NotificationWork::new(database, push, base, startup)),
            provider,
            short_access_code: access_code,
            short_transport: wsf,
        }),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        config,
    )?;
    Ok((scheduler, fixture))
}

/// Retry a fixture manual entry only when it loses a coalesced lease to a short cadence.
async fn notification_fixture_refresh(
    requests: &OperationRequests,
    forced: bool,
) -> Result<(), LiveSchedulerError> {
    timeout(Duration::from_secs(2), async {
        loop {
            let result = if forced {
                requests.refresh_bulletins().await
            } else {
                match requests.run(AdminOperationName::WsfLongRefresh).await {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(LiveSchedulerError::Verification),
                    Err(error) => Err(error),
                }
            };
            // a coalesced refresh has made no source or cache mutations
            if !matches!(result, Err(LiveSchedulerError::Verification)) {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| LiveSchedulerError::Verification)?
}

/// Wait for a bounded fixture witness without controlling scheduler cadence.
async fn notification_fixture_wait(
    pool: &Pool,
    what: &str,
    minimum: i64,
) -> Result<(), LiveSchedulerError> {
    timeout(Duration::from_secs(5), async {
        loop {
            // stop polling once the real SQL boundary has observed the witness
            if notification_fixture_count(pool, what).await? >= minimum {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| {
        eprintln!("notification fixture wait expired stage={what}");
        LiveSchedulerError::Verification
    })?
}

/// Toggle the real uncached provider pause in the disposable database.
async fn notification_fixture_pause(pool: &Pool, paused: bool) -> Result<(), LiveSchedulerError> {
    let lease = pool.checkout().await.ok_or(LiveSchedulerError::Database)?;
    lease
        .client()
        .execute(
            r#"UPDATE "NotificationControls" SET paused=$1 WHERE "key"='global'"#,
            &[&paused],
        )
        .await
        .map_err(|_| LiveSchedulerError::Database)?;
    pool.release(lease);
    Ok(())
}

/// Sample only fixed fixture counts while the production scheduler owns its separate pool.
async fn notification_fixture_count(pool: &Pool, what: &str) -> Result<i64, LiveSchedulerError> {
    let sql = match what {
        "receipt" => r#"SELECT count(*) FROM "WsfPushFixtureReceipts""#,
        "pause-receipt" => r#"SELECT count(*) FROM "WsfPushFixtureReceipts" WHERE kind='pause'"#,
        "owner-receipt" => r#"SELECT count(*) FROM "WsfPushFixtureReceipts" WHERE kind='owner'"#,
        "cancellation-receipt" => r#"SELECT count(*) FROM "WsfPushFixtureReceipts" WHERE kind='cancellation'"#,
        "rule-removal-receipt" => r#"SELECT count(*) FROM "WsfPushFixtureReceipts" WHERE kind='rule-removal'"#,
        "paused" => {
            r#"SELECT count(*) FROM "NotificationRuntimeStatuses"
            WHERE channel='push' AND "requestResult"='paused' AND "inFlightCount"=0"#
        }
        "physical-owner" => {
            r#"SELECT count(*) FROM pg_catalog.pg_locks
            WHERE locktype='advisory' AND granted
              AND classid=$1::integer::oid AND objid=$2::integer::oid AND objsubid=2"#
        }
        "phase" => r#"SELECT count(*) FROM "NotificationDuePhases""#,
        "intent" => r#"SELECT count(*) FROM "NotificationDeliveryIntents""#,
        "settlement" => {
            r#"SELECT count(*) FROM "Bulletins" WHERE title LIKE '%Fixture settlement%'"#
        }
        "deferred" => r#"SELECT count(*) FROM "Bulletins" WHERE title LIKE '%Fixture deferred%'"#,
        _ => return Err(LiveSchedulerError::Verification),
    };
    let lease = pool.checkout().await.ok_or(LiveSchedulerError::Database)?;
    let lock_key = [
        &OWNER_KEY_NAMESPACE as &(dyn tokio_postgres::types::ToSql + Sync),
        &OWNER_KEY_NAME,
    ];
    let params = if what == "physical-owner" {
        lock_key.as_slice()
    } else {
        &[]
    };
    let row = lease
        .client()
        .query_one(sql, params)
        .await
        .map_err(|_| LiveSchedulerError::Database)?;
    pool.release(lease);
    row.try_get(0).map_err(|_| LiveSchedulerError::Database)
}
