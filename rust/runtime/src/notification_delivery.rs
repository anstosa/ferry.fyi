//! Store crossing observations before expanding or delivering verified device intents.

use super::{
    fare_sql::PgDate,
    native_sql::Uuid,
    notification_sql::{Database, Error, Transaction, digest, get, millis},
    postgres::ReadinessDatabase,
};
use ferry_application::{
    contract::generated_notifications::{
        NOTIFICATION_ACCOUNT_DEVICE_LIMIT, NOTIFICATION_TRIP_MAX_LIFETIME_MS, NotificationCrossingPhase as Phase,
    },
    jobs::{
        alert_subscription_rules::get_route_subscription_key, push_queue_submit::AccountDevice,
    },
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio_postgres::Row;

pub(super) const PHASE_MS: u64 = 300_000;
const SOURCE_MS: u64 = 180_000;
pub(super) const DOCK_MS: u64 = 600_000;
const PAGE: i64 = 16;
const MAX_ATTEMPTS: i32 = 5;

#[derive(Clone, Eq, PartialEq)]
pub(super) struct PublicCrossing {
    pub(super) service_date: String,
    pub(super) departure: String,
    pub(super) arrival: String,
    pub(super) vessel: String,
    pub(super) scheduled_seconds: u64,
}

impl PublicCrossing {
    /// use schedule identity independently of boat assignment
    fn key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.service_date, self.departure, self.arrival, self.scheduled_seconds
        )
    }
}

#[derive(Clone)]
pub(super) struct PhaseObservation {
    pub(super) crossing: PublicCrossing,
    pub(super) phase: Phase,
    pub(super) observed_ms: u64,
    pub(super) source_ms: Option<u64>,
    pub(super) departed_seconds: Option<u64>,
    pub(super) eta_seconds: Option<u64>,
}

pub(super) struct VesselDockObservation {
    pub(super) departing: Option<String>,
    pub(super) arriving: Option<String>,
    pub(super) loading: Option<String>,
    pub(super) present_terminal: Option<String>,
}

pub(super) struct VesselObservation {
    pub(super) vessel: String,
    pub(super) source_ms: u64,
    pub(super) received_ms: u64,
    pub(super) departed_seconds: Option<u64>,
    pub(super) in_service: bool,
    pub(super) at_dock: bool,
    pub(super) underway: Option<PublicCrossing>,
    pub(super) eta_seconds: Option<u64>,
    pub(super) dock: Option<VesselDockObservation>,
}

impl VesselObservation {
    /// require independent recent receipt and upstream observations
    pub(super) fn fresh_at(&self, now: u64) -> bool {
        self.in_service
            && [self.source_ms, self.received_ms].into_iter().all(|at| {
                at <= now && now - at <= SOURCE_MS
            })
    }

    /// require a provider eta within five minutes of an underway receipt
    pub(super) fn disembark_eta(&self) -> Option<u64> {
        self.eta_seconds.filter(|eta| {
            !self.at_dock && (self.received_ms..=self.received_ms.saturating_add(PHASE_MS))
                .contains(&eta.saturating_mul(1_000))
        })
    }

    /// corroborate a destination observation with the captured crossing
    pub(super) fn destination_dock(&self, crossing: &PublicCrossing) -> bool {
        self.at_dock && self.dock.as_ref().is_some_and(|dock| dock_matches(dock, crossing))
    }

    /// enforce ordered arrival evidence after underway
    pub(super) fn follows_underway(&self, underway_ms: u64) -> bool {
        self.source_ms > underway_ms && self.source_ms - underway_ms <= DOCK_MS
    }
}

pub(super) struct Delivery {
    stage: Database,
    work: Database,
    recovered_unknown: AtomicBool,
    expansion_pages: tokio::sync::Mutex<HashMap<(String, &'static str), ExpansionPage>>
}

struct ExpansionPage {
    expires: SystemTime,
    automatic: Option<Uuid>,
    explicit: Option<(String, String)>
}

impl Delivery {
    /// isolate observation staging from recipient and provider connection pressure
    pub(super) fn new(
        database: &ReadinessDatabase,
        secret: Option<&[u8]>,
        project: Option<&str>,
    ) -> Self {
        Self {
            stage: Database::new(database, secret, project),
            work: Database::new(database, secret, project),
            recovered_unknown: AtomicBool::new(false),
            expansion_pages: tokio::sync::Mutex::new(HashMap::new())
        }
    }

    /// resolve the same provider project for preview, fanout and physical custody
    pub(super) fn project(&self) -> Option<&str> {
        self.work.project()
    }

    /// report recovered ambiguity without inventing a new send
    pub(super) fn take_recovered_unknown(&self) -> bool {
        self.recovered_unknown.swap(false, Ordering::AcqRel)
    }

    /// drain both sql pools after scheduler and http work settles
    pub(super) async fn close(&self) {
        self.stage.close().await;
        self.work.close().await;
    }

    /// resolve at most one account's verified device identities in stable order
    pub(super) async fn account_devices(&self, subject: &str) -> Result<Vec<AccountDevice>, Error> {
        let Some(project) = self.work.project() else {
            return Ok(Vec::new());
        };
        let tx = self.work.begin().await?;
        let rows = tx
            .query(
                r#"SELECT id,"tokenRevision","bindingRevision" FROM "NotificationInstallations"
            WHERE subject=$1 AND "providerProject"=$2 AND "targetKind"='fcm-token'
              AND "expiresAt">clock_timestamp() AND "targetRejectedAt" IS NULL
            ORDER BY id LIMIT $3"#,
                &[
                    &subject,
                    &project,
                    &(NOTIFICATION_ACCOUNT_DEVICE_LIMIT as i64),
                ],
            )
            .await?;
        let result = rows.iter().map(account_device).collect();
        tx.finish("COMMIT").await?;
        result
    }

    /// normalize only the settings snapshot already read for this account
    pub(super) async fn write_normalized_account_metadata(
        &self,
        subject: &str,
        observed: Option<&str>,
        normalized: &str,
        fence: &AtomicBool,
    ) -> Result<(), Error> {
        owned(fence)?;
        let tx = self.work.begin().await?;
        tx.lock_subjects(std::iter::once(subject)).await?;
        tx.mutate(
            r#"UPDATE "UserSettings" SET "appMetadata"=$2::text::jsonb,"updatedAt"=now()
            WHERE subject=$1 AND "appMetadata"::text IS NOT DISTINCT FROM $3"#,
            &[&subject, &normalized, &observed],
        )
        .await?;
        owned(fence)?;
        tx.finish("COMMIT").await
    }

    /// commit only public observations while the scheduler owns source staging
    pub(super) async fn stage(
        &self,
        phases: &[PhaseObservation],
        vessels: &[VesselObservation],
        cancelled: &[PublicCrossing],
        fence: &AtomicBool,
    ) -> Result<(), Error> {
        owned(fence)?;
        let tx = self.stage.begin().await?;
        let now = millis(SystemTime::now())?;
        // a durable due phase is independent of account and installation locks
        for phase in phases {
            owned(fence)?;
            stage_phase(&tx, phase, true, now).await?;
        }
        // a definite public cancellation closes the exact directed slot
        for cancelled in cancelled {
            owned(fence)?;
            stage_trip_evidence(&tx, "cancelled", &cancelled.key(), time(now), now).await?;
            tx.mutate(r#"WITH closed AS (
             SELECT id FROM "NotificationCurrentTrips" WHERE "crossingKey"=$1 AND state='active'
               AND "expiresAt">clock_timestamp() FOR NO KEY UPDATE SKIP LOCKED
           ) UPDATE "NotificationCurrentTrips" t
             SET "expiresAt"=GREATEST(t."lastUnderwaySourceAt"+interval '1 microsecond',statement_timestamp()),"updatedAt"=now()
             FROM closed WHERE t.id=closed.id"#, &[&cancelled.key()]).await?;
        }
        // advance or close an enrolled trip only from current public status
        for vessel in vessels {
            owned(fence)?;
            stage_vessel(&tx, vessel, now).await?;
        }
        owned(fence)?;
        tx.finish("COMMIT").await
    }
}

/// retain committed public trip fences without taking device, intent, or trip locks
async fn stage_trip_evidence(
    tx: &Transaction<'_>, kind: &str, key: &str, source: SystemTime, now: u64
) -> Result<(), Error> {
    let expiry = time(now.saturating_add(NOTIFICATION_TRIP_MAX_LIFETIME_MS));
    tx.mutate(r#"INSERT INTO "NotificationTripSourceEvidence" AS e (kind,key,"sourceAt","expiresAt")
      VALUES ($1,$2,$3,$4) ON CONFLICT (kind,key) DO UPDATE
      SET "sourceAt"=excluded."sourceAt","expiresAt"=excluded."expiresAt"
      WHERE e."sourceAt"<excluded."sourceAt""#, &[&kind,&key,&source,&expiry]).await?;
    Ok(())
}

/// expose only the selected installation and current revisions to queue code
pub(super) fn account_device(row: &Row) -> Result<AccountDevice, Error> {
    Ok(AccountDevice {
        installation_id: get::<Uuid>(row, "id")?.text(),
        token_revision: get(row, "tokenRevision")?,
        binding_revision: get(row, "bindingRevision")?,
    })
}

/// stop new effects after the scheduler has retired this owner
pub(super) fn owned(fence: &AtomicBool) -> Result<(), Error> {
    fence
        .load(Ordering::Acquire)
        .then_some(())
        .ok_or(Error::Unavailable)
}

/// translate bounded public unix millisecond clocks into PostgreSQL timestamps
fn time(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

/// maintain the first useful deadline when a phase is observed again
async fn stage_phase(
    tx: &Transaction<'_>,
    phase: &PhaseObservation,
    explicit: bool,
    now: u64,
) -> Result<(), Error> {
    let observed = phase.observed_ms;
    let mut expires = observed.saturating_add(PHASE_MS);
    // allow the inclusive live eta edge with brief delivery grace
    if phase.phase == Phase::PrepareDisembark
        && let Some(eta) = phase.eta_seconds
    {
        expires = expires.min(eta.saturating_mul(1_000).saturating_add(30_000));
    }
    // never revive a stale or future observation
    if observed > now || expires <= now || expires <= observed {
        return Ok(());
    }
    let crossing = &phase.crossing;
    let date = PgDate::parse(&crossing.service_date).map_err(|_| Error::TripUnavailable)?;
    let scheduled = time(crossing.scheduled_seconds.saturating_mul(1_000));
    let departed = phase
        .departed_seconds
        .map(|seconds| time(seconds.saturating_mul(1_000)));
    let eta = phase
        .eta_seconds
        .map(|seconds| time(seconds.saturating_mul(1_000)));
    let source = phase.source_ms.map(time);
    let code = phase.phase.as_str();
    // a qualified public underway phase can gain its first detector after staging
    let automatic = !explicit || phase.phase == Phase::PrepareDisembark;
    tx.mutate(r#"INSERT INTO "NotificationDuePhases" (
          "crossingKey",phase,"serviceDate","scheduledDepartureAt","vesselId","departureTerminalId",
          "arrivalTerminalId","departedAt","estimatedArrivalAt","observedAt","sourceObservedAt",
          "explicitEligible","automaticEligible","expiresAt"
        ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)
        ON CONFLICT ("crossingKey",phase) DO UPDATE SET
          "explicitEligible"="NotificationDuePhases"."explicitEligible" OR excluded."explicitEligible",
          "automaticEligible"="NotificationDuePhases"."automaticEligible" OR excluded."automaticEligible",
          "vesselId"=CASE WHEN excluded."automaticEligible" AND NOT "NotificationDuePhases"."automaticEligible"
            THEN excluded."vesselId" ELSE "NotificationDuePhases"."vesselId" END,
          "departedAt"=CASE WHEN excluded."automaticEligible" AND NOT "NotificationDuePhases"."automaticEligible"
            THEN excluded."departedAt" ELSE "NotificationDuePhases"."departedAt" END,
          "sourceObservedAt"=CASE WHEN excluded."automaticEligible" AND NOT "NotificationDuePhases"."automaticEligible"
            THEN excluded."sourceObservedAt" ELSE "NotificationDuePhases"."sourceObservedAt" END
        WHERE "NotificationDuePhases"."expiresAt">clock_timestamp()
          AND ((excluded."automaticEligible" AND NOT "NotificationDuePhases"."automaticEligible")
               OR (excluded."explicitEligible" AND NOT "NotificationDuePhases"."explicitEligible"))"#,
        &[&crossing.key(), &code, &date, &scheduled, &crossing.vessel, &crossing.departure,
          &crossing.arrival, &departed, &eta, &time(observed), &source, &explicit, &automatic, &time(expires)]).await?;
    Ok(())
}

/// accept direct destination evidence or a corroborated departure-direction flip
fn dock_matches(dock: &VesselDockObservation, crossing: &PublicCrossing) -> bool {
    let destination = crossing.arrival.as_str();
    // contradictory positive dock location cannot prove arrival
    if dock
        .present_terminal
        .as_deref()
        .is_some_and(|terminal| terminal != destination)
        || dock
            .loading
            .as_deref()
            .is_some_and(|terminal| terminal != destination)
    {
        return false;
    }
    let direct = dock.departing.as_deref() == Some(crossing.departure.as_str())
        && dock.arriving.as_deref() == Some(destination);
    direct
        || (dock.present_terminal.as_deref() == Some(destination)
            && [
                dock.departing.as_deref(),
                dock.arriving.as_deref(),
                dock.loading.as_deref(),
            ]
            .contains(&Some(destination)))
}

/// decode the immutable crossing identity already validated at trip enrollment
fn trip_crossing(row: &Row) -> Result<PublicCrossing, Error> {
    Ok(PublicCrossing {
        service_date: get(row, "serviceDate")?,
        departure: get(row, "departureTerminalId")?,
        arrival: get(row, "arrivalTerminalId")?,
        vessel: get(row, "vesselId")?,
        scheduled_seconds: millis(get(row, "scheduledDepartureAt")?)? / 1_000,
    })
}

/// keep observation staging independent of provider-held installation and intent locks
async fn stage_vessel(
    tx: &Transaction<'_>,
    vessel: &VesselObservation,
    now: u64,
) -> Result<(), Error> {
    // independently require freshness of the vessel source and receiving clock
    if !vessel.fresh_at(now) {
        return Ok(());
    }
    let Some(departed) = vessel.departed_seconds else {
        return Ok(());
    };
    let source = time(vessel.source_ms);
    let departure = time(departed.saturating_mul(1_000));
    // close older crossings only on affirmative underway evidence
    if !vessel.at_dock && vessel.underway.is_some() {
        stage_trip_evidence(tx, "newer", &vessel.vessel, departure, now).await?;
        tx.mutate(r#"WITH closed AS (
             SELECT t.id,(SELECT a."expiresAt" FROM "NotificationDuePhases" a
               WHERE a."crossingKey"=t."crossingKey" AND a.phase='arrived' AND a."automaticEligible"
                 AND a."vesselId"=t."vesselId" AND a."departedAt"=t."departedAt"
                 AND a."sourceObservedAt">t."lastUnderwaySourceAt"
                 AND a."sourceObservedAt"<=t."lastUnderwaySourceAt"+interval '10 minutes'
                 AND a."sourceObservedAt"<$2 AND a."expiresAt">clock_timestamp()) AS "arrivalExpiry"
             FROM "NotificationCurrentTrips" t WHERE t."vesselId"=$1 AND t."departedAt"<$2
               AND t.state='active' AND t."expiresAt">clock_timestamp() FOR NO KEY UPDATE OF t SKIP LOCKED
           ) UPDATE "NotificationCurrentTrips" t
             SET "expiresAt"=LEAST(t."expiresAt",GREATEST(t."lastUnderwaySourceAt"+interval '1 microsecond',
               COALESCE(closed."arrivalExpiry",statement_timestamp()))),"updatedAt"=now()
             FROM closed WHERE t.id=closed.id"#, &[&vessel.vessel, &departure]).await?;
    }
    // only one projection is needed per crossing, even with many detectors
    let trips = tx.query(r#"SELECT DISTINCT ON ("crossingKey")
         "crossingKey","serviceDate"::text AS "serviceDate","departureTerminalId","arrivalTerminalId","vesselId",
         "scheduledDepartureAt","lastUnderwaySourceAt"
       FROM "NotificationCurrentTrips" WHERE "vesselId"=$1 AND "departedAt"=$2 AND state='active'
         AND "expiresAt">clock_timestamp() AND "lastUnderwaySourceAt"<=$3
         AND (NOT $4 OR "lastUnderwaySourceAt"<$3)
       ORDER BY "crossingKey","lastUnderwaySourceAt" DESC"#, &[&vessel.vessel,&departure,&source,&vessel.at_dock]).await?;
    for trip in &trips {
        let crossing = trip_crossing(trip)?;
        let underway_ms = millis(get(trip, "lastUnderwaySourceAt")?)?;
        let phase = if vessel.at_dock {
            // require a fresh upstream dock observation after confirmed underway status
            if !vessel.follows_underway(underway_ms) || !vessel.destination_dock(&crossing) {
                continue;
            }
            Phase::Arrived
        } else {
            // keep the newest confirmed underway observation for this exact slot
            if vessel.underway.as_ref() != Some(&crossing) || source < departure {
                continue;
            }
            tx.mutate(r#"WITH current AS (
                SELECT id FROM "NotificationCurrentTrips" WHERE "crossingKey"=$1 AND "vesselId"=$2
                  AND "departedAt"=$3 AND state='active' AND "lastUnderwaySourceAt"<$4 AND "expiresAt">$4
                FOR NO KEY UPDATE SKIP LOCKED
              ) UPDATE "NotificationCurrentTrips" t
                 SET "lastUnderwaySourceAt"=$4,"updatedAt"=now() FROM current WHERE t.id=current.id"#,
                &[&crossing.key(), &vessel.vessel, &departure, &source]).await?;
            // static eta cannot produce a disembark phase
            if vessel.disembark_eta().is_none() {
                continue;
            }
            Phase::PrepareDisembark
        };
        stage_phase(
            tx,
            &PhaseObservation {
                crossing,
                phase,
                observed_ms: vessel.received_ms,
                source_ms: Some(vessel.source_ms),
                departed_seconds: Some(departed),
                eta_seconds: vessel.eta_seconds,
            },
            false,
            now,
        )
        .await?;
    }
    Ok(())
}

struct Due {
    crossing: PublicCrossing,
    key: String,
    phase: Phase,
    source: Option<SystemTime>,
    departed: Option<SystemTime>,
    expires: SystemTime,
}

impl Due {
    /// decode the public phase without reading an arbitrary message payload
    fn read(row: &Row) -> Result<Self, Error> {
        let phase: String = get(row, "phase")?;
        Ok(Self {
            crossing: trip_crossing(row)?,
            key: get(row, "crossingKey")?,
            phase: Phase::parse(&phase).ok_or(Error::Unavailable)?,
            source: get(row, "sourceObservedAt")?,
            departed: get(row, "departedAt")?,
            expires: get(row, "expiresAt")?,
        })
    }

    /// borrow the closed stored phase spelling
    fn code(&self) -> &'static str {
        self.phase.as_str()
    }
}

const DUE_FIELDS: &str = r#""crossingKey",phase,"serviceDate"::text AS "serviceDate","scheduledDepartureAt",
    "vesselId","departureTerminalId","arrivalTerminalId","departedAt","observedAt","sourceObservedAt","expiresAt""#;

impl Delivery {
    /// retire idle installations in their authorization lock order
    async fn prune_idle_installation(&self, fence: &AtomicBool) -> Result<(), Error> {
        owned(fence)?;
        let tx = self.work.begin().await?;
        let rows = tx
            .query(
                r#"SELECT id,subject FROM "NotificationInstallations"
          WHERE "expiresAt"<=clock_timestamp() ORDER BY "expiresAt",id LIMIT $1"#,
                &[&PAGE],
            )
            .await?;
        // a held refresh or provider operation leaves the device discoverable
        for row in &rows {
            owned(fence)?;
            let id: Uuid = get(row, "id")?;
            let subject: Option<String> = get(row, "subject")?;
            if retire_idle(&tx, &id, subject.as_deref()).await? {
                break;
            }
        }
        owned(fence)?;
        tx.finish("COMMIT").await
    }

    /// expand one independently polled page without waiting on provider custody
    pub(super) async fn expand_one(&self, fence: &AtomicBool) -> Result<bool, Error> {
        owned(fence)?;
        let Some(project) = self.work.project() else {
            return Ok(false);
        };
        let maintenance = self.work.begin().await?;
        let recovered_unknown = expire_work(&maintenance).await?;
        maintenance.finish("COMMIT").await?;
        self.prune_idle_installation(fence).await?;
        if recovered_unknown {
            self.recovered_unknown.store(true, Ordering::Release);
        }
        let tx = self.work.begin().await?;
        let sql = format!(
            r#"SELECT {DUE_FIELDS},"explicitEligible","automaticEligible"
            FROM "NotificationDuePhases" d WHERE "expiresAt">clock_timestamp() OR (phase='arrived' AND EXISTS (
                SELECT 1 FROM "NotificationPhaseExpansions" x
                WHERE x."crossingKey"=d."crossingKey" AND x.phase=d.phase))
            ORDER BY "updatedAt","expiresAt","crossingKey",phase LIMIT 1 FOR NO KEY UPDATE SKIP LOCKED"#
        );
        let rows = tx.query(&sql, &[]).await?;
        let Some(row) = rows.first() else {
            tx.finish("COMMIT").await?;
            return Ok(false);
        };
        let due = Due::read(row)?;
        let now = SystemTime::now();
        let fresh = due.expires > now;
        let mut pages = self.expansion_pages.lock().await;
        pages.retain(|_, page| page.expires > now);
        let mut progressed = false;
        // cycle only live pages so contended candidates are revisited before expiry
        if fresh {
            let page = pages.entry((due.key.clone(), due.code())).or_insert(ExpansionPage {
                expires: due.expires, automatic: None, explicit: None
            });
            // give automatic and exact follows independent page turns
            if get(row, "automaticEligible")? {
                progressed |= expand_automatic(&tx, &due, project, fence, &mut page.automatic).await?;
            }
            if get(row, "explicitEligible")? {
                progressed |= expand_explicit(&tx, &due, project, fence, &mut page.explicit).await?;
            }
        } else if get(row, "explicitEligible")? {
            // only settled expired arrival work can retire a follow rule
            progressed = cleanup_explicit(&tx, &due, project, fence).await?;
        }
        tx.mutate(
            r#"UPDATE "NotificationDuePhases" SET "updatedAt"=clock_timestamp()
            WHERE "crossingKey"=$1 AND phase=$2"#,
            &[&due.key, &due.code()],
        )
        .await?;
        owned(fence)?;
        tx.finish("COMMIT").await?;
        Ok(progressed)
    }
}

/// acquire the subject before the exact installation without blocking the page
async fn try_device(
    tx: &Transaction<'_>,
    id: &Uuid,
    subject: Option<&str>,
    project: &str,
) -> Result<Option<Row>, Error> {
    // anonymous installation operations have no subject lock
    if let Some(subject) = subject
        && !tx.try_lock_subject(subject).await?
    {
        return Ok(None);
    }
    Ok(tx
        .query(
            r#"SELECT id,subject,target,"tokenRevision","bindingRevision"
      FROM "NotificationInstallations" WHERE id=$1 AND subject IS NOT DISTINCT FROM $2
        AND "providerProject"=$3 AND "targetKind"='fcm-token' AND "expiresAt">clock_timestamp() FOR UPDATE SKIP LOCKED"#,
            &[id, &subject, &project],
        )
        .await?
        .pop())
}

/// attach a new valid origin while retaining the immutable claim deadline
async fn materialize(
    tx: &Transaction<'_>,
    due: &Due,
    device: &Uuid,
    revision: i32,
    trip: Option<&Uuid>,
) -> Result<(Uuid, String), Error> {
    // the caller holds the device and exact origin authority; a prior provider receipt stays terminal
    tx.mutate(r#"UPDATE "NotificationDeliveryIntents" SET state='pending',
        "expectedTokenRevision"=$4,"retryAt"=clock_timestamp(),"updatedAt"=now()
        WHERE "installationId"=$1 AND "crossingKey"=$2 AND phase=$3 AND state='not_submitted'
          AND ($5::uuid IS NULL OR "tripId" IS DISTINCT FROM $5)
          AND "expiresAt">clock_timestamp() AND $6::timestamptz>clock_timestamp()
          AND "attemptCount"<$7"#,
        &[device,&due.key,&due.code(),&revision,&trip,&due.expires,&MAX_ATTEMPTS]).await?;
    let rows = tx
        .query(
            r#"INSERT INTO "NotificationDeliveryIntents"
        ("installationId","crossingKey",phase,"tripId","expectedTokenRevision","expiresAt")
        VALUES ($1,$2,$3,$4,$5,$6)
        ON CONFLICT ("installationId","crossingKey",phase) DO UPDATE
        SET "tripId"=COALESCE(excluded."tripId","NotificationDeliveryIntents"."tripId")
        RETURNING id,state"#,
            &[
                device,
                &due.key,
                &due.code(),
                &trip,
                &revision,
                &due.expires,
            ],
        )
        .await?;
    let row = rows.first().ok_or(Error::Unavailable)?;
    Ok((get(row, "id")?, get(row, "state")?))
}

/// preserve a qualified old arrival under the device lock before replacement
pub(super) async fn preserve_staged_arrival(
    tx: &Transaction<'_>, device: &Uuid, revision: i32, trip: &Uuid, crossing: &str
) -> Result<(), Error> {
    let sql = format!(r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases"
      WHERE "crossingKey"=$1 AND phase='arrived' AND "automaticEligible" AND "expiresAt">clock_timestamp()"#);
    let rows = tx.query(&sql, &[&crossing]).await?;
    // an absent or expired phase cannot preserve an old crossing
    if let Some(row) = rows.first() {
        materialize_automatic(tx, &Due::read(row)?, device, revision, trip).await?;
    }
    Ok(())
}

/// share locked automatic qualification between expansion and enrollment
async fn materialize_automatic(
    tx: &Transaction<'_>, due: &Due, device: &Uuid, revision: i32, trip: &Uuid
) -> Result<bool, Error> {
    let arriving = due.phase == Phase::Arrived;
    let locked = tx.query(r#"SELECT t.id FROM "NotificationCurrentTrips" t WHERE t.id=$1
       AND t.state='active' AND t."expiresAt">clock_timestamp() AND $4::timestamptz>clock_timestamp()
       AND t."crossingKey"=$5 AND t."vesselId"=$6 AND t."departedAt"=$7 AND t."installationId"=$8
       AND NOT EXISTS (SELECT 1 FROM "NotificationDeliveryIntents" n
         WHERE n."installationId"=$8 AND n."crossingKey"=$5 AND n.phase=$9
           AND (n."expiresAt"<=clock_timestamp() OR (n.state NOT IN ('pending','claimed','admitted','accepted')
             AND NOT (n.state='not_submitted' AND n."tripId" IS DISTINCT FROM t.id AND n."attemptCount"<$10))))
       AND (NOT $2 OR (t."lastUnderwaySourceAt"<$3 AND t."lastUnderwaySourceAt">=$3-interval '10 minutes'))
       AND NOT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence" e
         WHERE e."expiresAt">clock_timestamp() AND (
           (e.kind='cancelled' AND e.key=t."crossingKey") OR
           (e.kind='newer' AND e.key=t."vesselId" AND e."sourceAt">t."departedAt"
             AND (NOT $2 OR e."sourceAt"<=$3))))
       FOR UPDATE OF t SKIP LOCKED"#, &[trip,&arriving,&due.source,&due.expires,&due.key,&due.crossing.vessel,&due.departed,device,&due.code(),&MAX_ATTEMPTS]).await?;
    // trip cancellation, replacement, or a concurrent close revokes this origin
    if locked.is_empty() {
        return Ok(false);
    }
    let (intent, state) = materialize(tx, due, device, revision, Some(trip)).await?;
    // retain only exact live arrival custody before a newer trip can enroll
    if arriving && matches!(state.as_str(), "pending" | "claimed" | "admitted" | "accepted") {
        tx.mutate(r#"UPDATE "NotificationCurrentTrips" t SET state='arrived',
            "expiresAt"=LEAST(t."expiresAt",n."expiresAt"),"updatedAt"=now()
            FROM "NotificationDeliveryIntents" n WHERE t.id=$1 AND n.id=$2 AND n."tripId"=t.id
              AND n."expiresAt">clock_timestamp()
              AND n."expiresAt">t."lastUnderwaySourceAt""#,
            &[trip, &intent]).await?;
    }
    Ok(true)
}

/// materialize current trips independently of explicit account follows
async fn expand_automatic(
    tx: &Transaction<'_>,
    due: &Due,
    project: &str,
    fence: &AtomicBool,
    after: &mut Option<Uuid>
) -> Result<bool, Error> {
    let arriving = due.phase == Phase::Arrived;
    let candidates = tx.query(r#"SELECT t.id,t."installationId",i.subject
      FROM "NotificationCurrentTrips" t JOIN "NotificationInstallations" i ON i.id=t."installationId"
      WHERE t."crossingKey"=$1 AND t.state='active' AND t."vesselId"=$2 AND t."departedAt"=$3
        AND t."expiresAt">clock_timestamp() AND i."providerProject"=$4 AND i."expiresAt">clock_timestamp()
        AND (NOT $5 OR (t."lastUnderwaySourceAt"<$6 AND t."lastUnderwaySourceAt">=$6-interval '10 minutes'))
        AND NOT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence" e
          WHERE e."expiresAt">clock_timestamp() AND (
            (e.kind='cancelled' AND e.key=t."crossingKey") OR
            (e.kind='newer' AND e.key=t."vesselId" AND e."sourceAt">t."departedAt"
              AND (NOT $5 OR e."sourceAt"<=$6))))
        AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryIntents" n
          WHERE n."installationId"=i.id AND n."crossingKey"=$1 AND n.phase=$8
            AND ((n."tripId"=t.id AND (NOT $5 OR n."expiresAt"<=clock_timestamp()
                 OR n.state NOT IN ('pending','claimed','admitted','accepted')))
              OR (n.state NOT IN ('pending','claimed','admitted')
              AND (NOT $5 OR n.state<>'accepted')
              AND NOT (n.state='not_submitted' AND n."expiresAt">clock_timestamp() AND n."attemptCount"<$9))))
        AND ($10::uuid IS NULL OR t.id>$10)
      ORDER BY t.id LIMIT $7"#,
      &[&due.key,&due.crossing.vessel,&due.departed,&project,&arriving,&due.source,&PAGE,&due.code(),&MAX_ATTEMPTS,&*after]).await?;
    // wrap when the ordered scan reaches its end, even when predecessors remain held
    if candidates.is_empty() {
        *after = None;
    }
    let mut progressed = false;
    // a locked device remains an eligible candidate for the next page
    for candidate in &candidates {
        owned(fence)?;
        *after = Some(get(candidate, "id")?);
        let device: Uuid = get(candidate, "installationId")?;
        let subject: Option<String> = get(candidate, "subject")?;
        let Some(row) = try_device(tx, &device, subject.as_deref(), project).await? else {
            continue;
        };
        let trip: Uuid = get(candidate, "id")?;
        // the current trip can change after discovery
        if materialize_automatic(tx, due, &device, get(&row, "tokenRevision")?, &trip).await? {
            progressed = true;
            break;
        }
    }
    Ok(progressed)
}

const RULE_ROWS: &str = r#"FROM "UserSettings" u CROSS JOIN LATERAL jsonb_array_elements(
    CASE WHEN jsonb_typeof(u."appMetadata"->'alertRules')='array'
      THEN u."appMetadata"->'alertRules' ELSE '[]'::jsonb END) r"#;
const RULE_MATCH: &str = r#"(r->>'routeKey'=$3 OR
    r->>'routeKey'=split_part($3,':',2)||':'||split_part($3,':',1))
    AND r->>'date'=to_char($4::timestamptz AT TIME ZONE 'America/Los_Angeles','YYYY-MM-DD')
    AND r->>'startTime'=to_char($4::timestamptz AT TIME ZONE 'America/Los_Angeles','HH24:MI')
    AND r->>'endTime'=r->>'startTime' AND (NOT r ? 'enabled' OR r->'enabled'='true'::jsonb)
    AND jsonb_typeof(r->'daysOfWeek')='array'
    AND r->'daysOfWeek' @> jsonb_build_array(EXTRACT(ISODOW FROM $4::timestamptz
        AT TIME ZONE 'America/Los_Angeles')::int)
    AND jsonb_typeof(r->'channels')='array'
    AND r->'channels' ?| ARRAY['sailing-updates','delays','cancellations','service-alerts','wait-times']
    AND jsonb_typeof(r->'terminalIds')='array' AND r->'terminalIds' ? $5
    AND (NOT r ? 'nickname' OR jsonb_typeof(r->'nickname')='string')
    AND NOT jsonb_path_exists(r,'$.terminalIds[*] ? (@.type() != "string")')
    AND NOT jsonb_path_exists(r,'$.daysOfWeek[*] ? (@ != 1 && @ != 2 && @ != 3 && @ != 4 && @ != 5 && @ != 6 && @ != 7)')
    AND jsonb_typeof(r->'id')='string' AND r->>'id'<>''"#;

/// discover current exact rules and backfill devices independent of uuid ordering
async fn expand_explicit(
    tx: &Transaction<'_>,
    due: &Due,
    project: &str,
    fence: &AtomicBool,
    after: &mut Option<(String, String)>
) -> Result<bool, Error> {
    let route =
        get_route_subscription_key(&[due.crossing.departure.clone(), due.crossing.arrival.clone()]);
    let scheduled = time(due.crossing.scheduled_seconds.saturating_mul(1_000));
    let sql = format!(
        r#"SELECT u.subject,r->>'id' AS "ruleId" {RULE_ROWS}
      LEFT JOIN "NotificationFollowRuleRevisions" v ON v.subject=u.subject
        AND v."ruleIdDigest"=encode(sha256(convert_to(r->>'id','UTF8')),'hex')
      LEFT JOIN "NotificationPhaseExpansions" x ON x."ruleRevisionId"=v.id
        AND x."crossingKey"=$1 AND x.phase=$2
      WHERE {RULE_MATCH} AND (x.state IS NULL OR x.state='pending' OR EXISTS (
        SELECT 1 FROM "NotificationInstallations" i
        WHERE i.subject=u.subject AND i."providerProject"=$6 AND i."expiresAt">clock_timestamp()
        AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId"
          WHERE o."ruleRevisionId"=v.id AND o."bindingRevision"=i."bindingRevision" AND n."installationId"=i.id
            AND n."crossingKey"=$1 AND n.phase=$2)))
        AND ($8::text IS NULL OR (u.subject,r->>'id')>($8,$9::text))
      ORDER BY u.subject,r->>'id' LIMIT $7"#
    );
    let (subject_after, rule_after) = after.as_ref().map_or((None, None), |(subject, rule)| {
        (Some(subject.as_str()), Some(rule.as_str()))
    });
    let candidates = tx
        .query(
            &sql,
            &[
                &due.key,
                &due.code(),
                &route,
                &scheduled,
                &due.crossing.departure,
                &project,
                &PAGE,
                &subject_after,
                &rule_after
            ],
        )
        .await?;
    // revisit skipped rule keys once the ordered scan reaches its end
    if candidates.is_empty() {
        *after = None;
    }
    // lock one account and verify the rule survived the discovery snapshot
    for candidate in &candidates {
        owned(fence)?;
        let subject: String = get(candidate, "subject")?;
        let rule: String = get(candidate, "ruleId")?;
        *after = Some((subject.clone(), rule.clone()));
        if !tx.try_lock_subject(&subject).await? {
            continue;
        }
        let current_sql = format!(
            r#"SELECT u."appMetadata"::text AS metadata {RULE_ROWS}
             WHERE u.subject=$1 AND r->>'id'=$2 AND {RULE_MATCH}"#
        );
        let current = tx
            .query(
                &current_sql,
                &[&subject, &rule, &route, &scheduled, &due.crossing.departure],
            )
            .await?;
        let Some(current) = current.first() else {
            continue;
        };
        let metadata: String = get(current, "metadata")?;
        if !current_exact_rule(&metadata, &rule, &due.crossing) {
            continue;
        }
        let rule_digest = digest(&rule);
        tx.mutate(
            r#"INSERT INTO "NotificationFollowRuleRevisions" (subject,"ruleIdDigest")
          VALUES ($1,$2) ON CONFLICT DO NOTHING"#,
            &[&subject, &rule_digest],
        )
        .await?;
        let rows = tx
            .query(
                r#"SELECT id FROM "NotificationFollowRuleRevisions"
          WHERE subject=$1 AND "ruleIdDigest"=$2"#,
                &[&subject, &rule_digest],
            )
            .await?;
        let revision: Uuid = get(rows.first().ok_or(Error::Unavailable)?, "id")?;
        return expand_account(tx, due, project, &subject, &revision, fence).await;
    }
    cleanup_explicit(tx, due, project, fence).await
}

/// materialize one unexpanded device or mark actual account exhaustion
async fn expand_account(
    tx: &Transaction<'_>,
    due: &Due,
    project: &str,
    subject: &str,
    revision: &Uuid,
    fence: &AtomicBool,
) -> Result<bool, Error> {
    tx.mutate(
        r#"INSERT INTO "NotificationPhaseExpansions" ("crossingKey",phase,"ruleRevisionId",state)
        VALUES ($1,$2,$3,'pending') ON CONFLICT ("crossingKey",phase,"ruleRevisionId")
          DO UPDATE SET state='pending',"updatedAt"=now()"#,
        &[&due.key, &due.code(), revision],
    )
    .await?;
    let devices = tx.query(r#"SELECT i.id FROM "NotificationInstallations" i
      WHERE i.subject=$1 AND i."providerProject"=$2 AND i."expiresAt">clock_timestamp()
        AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId"
          WHERE o."ruleRevisionId"=$3 AND o."bindingRevision"=i."bindingRevision" AND n."installationId"=i.id
            AND n."crossingKey"=$4 AND n.phase=$5)
      ORDER BY i.id LIMIT $6"#, &[&subject,&project,revision,&due.key,&due.code(),&(NOTIFICATION_ACCOUNT_DEVICE_LIMIT as i64)]).await?;
    // an empty unlocked scan proves exhaustion, unlike skip-locked emptiness
    if devices.is_empty() {
        tx.mutate(
            r#"UPDATE "NotificationPhaseExpansions" SET state='complete',"updatedAt"=now()
          WHERE "crossingKey"=$1 AND phase=$2 AND "ruleRevisionId"=$3"#,
            &[&due.key, &due.code(), revision],
        )
        .await?;
        return Ok(true);
    }
    // select another device if a provider currently holds the first row
    for row in &devices {
        owned(fence)?;
        let device: Uuid = get(row, "id")?;
        let Some(locked) = try_device(tx, &device, Some(subject), project).await? else {
            continue;
        };
        let (intent, _) = materialize(tx, due, &device, get(&locked, "tokenRevision")?, None).await?;
        let binding: i32 = get(&locked, "bindingRevision")?;
        tx.mutate(r#"INSERT INTO "NotificationDeliveryOrigins" ("intentId","ruleRevisionId","bindingRevision")
          VALUES ($1,$2,$3) ON CONFLICT ("intentId","ruleRevisionId")
          DO UPDATE SET "bindingRevision"=excluded."bindingRevision""#, &[&intent,revision,&binding]).await?;
        return Ok(true);
    }
    Ok(false)
}

/// retire the same explicit arrival rule only after expansion and receipt settlement
async fn cleanup_explicit(
    tx: &Transaction<'_>,
    due: &Due,
    project: &str,
    fence: &AtomicBool,
) -> Result<bool, Error> {
    if due.phase != Phase::Arrived {
        return Ok(false);
    }
    let rows = tx.query(r#"SELECT v.id,v.subject,v."ruleIdDigest" FROM "NotificationPhaseExpansions" x
      JOIN "NotificationFollowRuleRevisions" v ON v.id=x."ruleRevisionId"
      WHERE x."crossingKey"=$1 AND x.phase='arrived' AND x.state IN ('complete','expired')
        AND ($2<=clock_timestamp() OR EXISTS (
          SELECT 1 FROM "NotificationDeliveryOrigins" o WHERE o."ruleRevisionId"=v.id))
        AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId"
          WHERE o."ruleRevisionId"=v.id AND n."crossingKey"=$1 AND n.phase='arrived'
            AND n.state IN ('pending','claimed','admitted','unknown') AND n."expiresAt">clock_timestamp())
      ORDER BY v.subject,v.id LIMIT $3"#, &[&due.key,&due.expires,&PAGE]).await?;
    for row in &rows {
        owned(fence)?;
        let subject: String = get(row, "subject")?;
        let revision: Uuid = get(row, "id")?;
        let digest: String = get(row, "ruleIdDigest")?;
        if !tx.try_lock_subject(&subject).await? {
            continue;
        }
        // revalidate the same expansion and current devices after acquiring account custody
        let removed = retire_rule(tx, due, project, &subject, &revision, &digest).await?;
        if removed {
            return Ok(true);
        }
    }
    Ok(false)
}

/// remove only a completed rule instance with no outstanding device work
async fn retire_rule(
    tx: &Transaction<'_>,
    due: &Due,
    project: &str,
    subject: &str,
    revision: &Uuid,
    digest: &str,
) -> Result<bool, Error> {
    let rows = tx.query(r#"SELECT v.id FROM "NotificationFollowRuleRevisions" v
      JOIN "NotificationPhaseExpansions" x ON x."ruleRevisionId"=v.id
      WHERE v.id=$1 AND v.subject=$2 AND v."ruleIdDigest"=$3 AND x."crossingKey"=$4
        AND x.phase='arrived' AND x.state IN ('complete','expired')
        AND NOT EXISTS (
          SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId"
          WHERE o."ruleRevisionId"=v.id AND n."crossingKey"=$4 AND n.phase='arrived'
            AND n.state IN ('pending','claimed','admitted','unknown') AND n."expiresAt">clock_timestamp())
        AND ($5<=clock_timestamp() OR NOT EXISTS (
          SELECT 1 FROM "NotificationInstallations" i
          WHERE i.subject=v.subject AND i."providerProject"=$6 AND i."expiresAt">clock_timestamp()
            AND NOT EXISTS (
              SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId"
              WHERE o."ruleRevisionId"=v.id AND o."bindingRevision"=i."bindingRevision"
                AND n."installationId"=i.id AND n."crossingKey"=$4 AND n.phase='arrived')))"#,
      &[revision,&subject,&digest,&due.key,&due.expires,&project]).await?;
    // leave a contended or newly eligible device to the next expansion pass
    if rows.is_empty() {
        return Ok(false);
    }
    tx.mutate(r#"UPDATE "UserSettings" u SET "appMetadata"=jsonb_set(u."appMetadata",'{alertRules}',
         COALESCE((SELECT jsonb_agg(r.value ORDER BY r.ordinality)
           FROM jsonb_array_elements(u."appMetadata"->'alertRules') WITH ORDINALITY r
           WHERE encode(sha256(convert_to(r.value->>'id','UTF8')),'hex') IS DISTINCT FROM $2),'[]'::jsonb)),
         "updatedAt"=now()
      WHERE u.subject=$1 AND jsonb_typeof(u."appMetadata"->'alertRules')='array'"#,
      &[&subject,&digest]).await?;
    tx.mutate(
        r#"DELETE FROM "NotificationFollowRuleRevisions" WHERE id=$1 AND subject=$2"#,
        &[revision, &subject],
    )
    .await?;
    Ok(true)
}

/// recheck expiry after subject authorization and the device lock
async fn retire_idle(
    tx: &Transaction<'_>,
    id: &Uuid,
    subject: Option<&str>,
) -> Result<bool, Error> {
    if let Some(subject) = subject
        && !tx.try_lock_subject(subject).await?
    {
        return Ok(false);
    }
    Ok(tx
        .mutate(
            r#"WITH expired AS (
      SELECT id FROM "NotificationInstallations" WHERE id=$1 AND subject IS NOT DISTINCT FROM $2
        AND "expiresAt"<=clock_timestamp() FOR UPDATE SKIP LOCKED
      ) DELETE FROM "NotificationInstallations" i USING expired WHERE i.id=expired.id"#,
            &[id, &subject],
        )
        .await?
        != 0)
}

/// recover only pre-provider claims and retain spent phase keys through the crossing window
async fn expire_work(tx: &Transaction<'_>) -> Result<bool, Error> {
    tx.mutate(
        r#"WITH expired AS (
      SELECT id FROM "NotificationRegistrationChallenges" WHERE "expiresAt"<=clock_timestamp()
      ORDER BY "expiresAt",id LIMIT $1 FOR UPDATE SKIP LOCKED
      ) DELETE FROM "NotificationRegistrationChallenges" c USING expired WHERE c.id=expired.id"#,
        &[&PAGE],
    )
    .await?;
    // sweep bounded public evidence independently of recipient and provider custody
    tx.mutate(r#"WITH expired AS (
      SELECT kind,key FROM "NotificationTripSourceEvidence" WHERE "expiresAt"<=clock_timestamp()
      ORDER BY "expiresAt",kind,key LIMIT $1 FOR UPDATE SKIP LOCKED
      ) DELETE FROM "NotificationTripSourceEvidence" e USING expired x WHERE (e.kind,e.key)=(x.kind,x.key)"#,
        &[&PAGE]).await?;
    let recovered = tx.query(
        r#"WITH work AS (
        SELECT id FROM "NotificationDeliveryIntents"
        WHERE (state='claimed' AND "claimExpiresAt"<=clock_timestamp())
           OR (state='admitted' AND "admittedAt"<=clock_timestamp()-interval '10 seconds')
           OR (state='pending' AND "expiresAt"<=clock_timestamp())
        ORDER BY "expiresAt",id LIMIT $1 FOR UPDATE SKIP LOCKED
      ) UPDATE "NotificationDeliveryIntents" n
        SET state=CASE WHEN n.state='admitted' THEN 'unknown'
          WHEN n."expiresAt"<=clock_timestamp() THEN 'expired' ELSE 'pending' END,
          "claimId"=NULL,"claimExpiresAt"=NULL,"updatedAt"=now() FROM work WHERE n.id=work.id RETURNING n.state"#,
        &[&PAGE],
    )
    .await?;
    tx.mutate(r#"WITH expired AS (
        SELECT x."crossingKey",x.phase,x."ruleRevisionId" FROM "NotificationPhaseExpansions" x
        JOIN "NotificationDuePhases" d ON d."crossingKey"=x."crossingKey" AND d.phase=x.phase
        WHERE x.state='pending' AND d."expiresAt"<=clock_timestamp()
        ORDER BY d."expiresAt" LIMIT $1 FOR UPDATE OF x SKIP LOCKED
      ) UPDATE "NotificationPhaseExpansions" x SET state='expired',"updatedAt"=now()
        FROM expired e WHERE (x."crossingKey",x.phase,x."ruleRevisionId")=(e."crossingKey",e.phase,e."ruleRevisionId")"#, &[&PAGE]).await?;
    tx.mutate(
        r#"WITH expired AS (
        SELECT id FROM "NotificationCurrentTrips" WHERE "expiresAt"<=clock_timestamp()
        ORDER BY "expiresAt",id LIMIT $1 FOR UPDATE SKIP LOCKED
      ) DELETE FROM "NotificationCurrentTrips" t USING expired e WHERE t.id=e.id"#,
        &[&PAGE],
    )
    .await?;
    tx.mutate(
        r#"WITH expired AS (
        SELECT "crossingKey",phase FROM "NotificationDuePhases"
        WHERE "expiresAt"<=clock_timestamp()-interval '4 hours' ORDER BY "expiresAt"
        LIMIT $1 FOR UPDATE SKIP LOCKED
      ) DELETE FROM "NotificationDuePhases" d USING expired e
        WHERE d."crossingKey"=e."crossingKey" AND d.phase=e.phase"#,
        &[&PAGE],
    )
    .await?;
    Ok(recovered
        .iter()
        .any(|row| get::<String>(row, "state").is_ok_and(|state| state == "unknown")))
}

pub(super) struct Claim {
    id: Uuid,
    key: Uuid,
    pub(super) wait_until: SystemTime
}

pub(super) struct Admitted {
    id: Uuid,
    at: SystemTime,
    pub(super) attempts: i32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Outcome {
    Accepted,
    Failed,
    Paused,
    Unavailable,
    Expired,
    Cancelled,
    NotSubmitted,
    Unknown,
    Retry,
    Deferred,
    Rejected,
}

impl Outcome {
    /// serialize the closed state after a physical attempt settles
    fn state(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Failed | Self::Rejected => "failed",
            Self::Paused => "paused",
            Self::Unavailable => "unavailable",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
            Self::NotSubmitted => "not_submitted",
            Self::Unknown => "unknown",
            Self::Retry | Self::Deferred => "pending",
        }
    }
}

pub(super) struct Custody<'a> {
    tx: Transaction<'a>,
    id: Uuid,
    revision: i32,
    project: &'a str,
    pub(super) target: String,
    pub(super) expires: SystemTime,
}

pub(super) struct PhaseCustody<'a> {
    pub(super) custody: Custody<'a>,
    pub(super) crossing_key: String,
    pub(super) phase: Phase,
}

impl PhaseCustody<'_> {
    /// resolve final pause and the deadline authorized by current origins after tls
    pub(super) async fn final_admission(&self, marker: &Admitted) -> Result<SystemTime, Outcome> {
        let row = read_admitted_phase(&self.custody.tx, marker).await
            .map_err(|_| Outcome::Unavailable)?.ok_or(Outcome::NotSubmitted)?;
        // pause is temporary even when a source origin no longer qualifies
        if get(&row, "paused").map_err(|_| Outcome::Unavailable)? {
            return Err(Outcome::Paused);
        }
        let revision: i32 = get(&row, "expectedTokenRevision").map_err(|_| Outcome::Unavailable)?;
        // only the selected token revision can use this deadline
        if revision != self.custody.revision || !get::<bool>(&row, "targetReady").map_err(|_| Outcome::Unavailable)? {
            return Err(Outcome::NotSubmitted);
        }
        get::<Option<SystemTime>>(&row, "effectiveExpiresAt")
            .map_err(|_| Outcome::Unavailable)?.ok_or(Outcome::NotSubmitted)
    }
}

impl Custody<'_> {
    /// reread the current account preference while binding and target custody are held
    pub(super) async fn account_admission(
        &self,
        subject: &str,
        scope: Option<&ferry_application::jobs::wsf_notification_recipients::SubscriptionScope>
    ) -> Result<SystemTime, Outcome> {
        account_eligible(&self.tx, subject, scope).await.map_err(|_| Outcome::Unavailable)?
            .then_some(self.expires).ok_or(Outcome::Cancelled)
    }

    /// quarantine the exact rejected revision while retaining live rotation custody
    async fn quarantine_target(&self) -> Result<(), Error> {
        self.tx
            .mutate(
                r#"UPDATE "NotificationInstallations"
         SET "targetRejectedAt"=statement_timestamp(),"updatedAt"=statement_timestamp()
         WHERE id=$1 AND "tokenRevision"=$2 AND "providerProject"=$3 AND target=$4
           AND "targetRejectedAt" IS NULL"#,
                &[&self.id, &self.revision, &self.project, &self.target],
            )
            .await?;
        Ok(())
    }

    /// settle an ordinary account attempt and release its owner lock
    pub(super) async fn finish(mut self, outcome: Outcome) -> Result<(), Error> {
        self.tx.renew_deadline();
        // retain unsubmitted work for a verified replacement
        if outcome == Outcome::Rejected {
            self.quarantine_target().await?;
        }
        self.tx.finish("COMMIT").await
    }

    /// settle a receipt while the original target and intent are held
    pub(super) async fn finish_phase(
        mut self,
        marker: Admitted,
        outcome: Outcome,
        attempted: bool
    ) -> Result<(), Error> {
        self.tx.renew_deadline();
        // quarantine the target while settling the physically rejected phase as terminal
        if outcome == Outcome::Rejected {
            self.quarantine_target().await?;
        }
        settle_admitted(&self.tx, &marker, outcome, attempted).await?;
        self.tx.finish("COMMIT").await
    }
}

/// settle only the current durable admission
async fn settle_admitted(
    tx: &Transaction<'_>,
    marker: &Admitted,
    outcome: Outcome,
    attempted: bool
) -> Result<(), Error> {
    let outcome = if outcome == Outcome::Retry && marker.attempts >= MAX_ATTEMPTS {
        Outcome::Failed
    } else {
        outcome
    };
    let deferred = outcome == Outcome::Deferred;
    let delay = if deferred {
        250
    } else {
        (250_u64 << marker.attempts.saturating_sub(1).clamp(0, 3)).min(2_000)
    };
    let retry = SystemTime::now() + Duration::from_millis(delay);
    tx.mutate(
        r#"UPDATE "NotificationDeliveryIntents" SET state=$3,"retryAt"=$4,"updatedAt"=now(),
        "attemptCount"=CASE WHEN $5 THEN "attemptCount" ELSE "attemptCount"-1 END
      WHERE id=$1 AND state='admitted' AND "admittedAt"=$2"#,
        &[&marker.id, &marker.at, &outcome.state(), &retry, &attempted],
    )
    .await?;
    Ok(())
}

impl Delivery {
    /// recoverable claims never authorize physical traffic by themselves
    pub(super) async fn claim(&self, fence: &AtomicBool) -> Result<Option<Claim>, Error> {
        owned(fence)?;
        let tx = self.work.begin().await?;
        let rows = tx
            .query(
                r#"WITH next AS (
          SELECT n.id FROM "NotificationDeliveryIntents" n
          JOIN "NotificationInstallations" i ON i.id=n."installationId"
          WHERE n.state='pending' AND n."expiresAt">clock_timestamp() AND n."retryAt"<=clock_timestamp()
            AND i."targetRejectedAt" IS NULL
          ORDER BY (n.phase='arrived') DESC,n."retryAt",n."expiresAt",n.id LIMIT 1 FOR UPDATE OF n SKIP LOCKED
        ) UPDATE "NotificationDeliveryIntents" n SET state='claimed',"claimId"=gen_random_uuid(),
          "claimExpiresAt"=clock_timestamp()+interval '10 seconds',"updatedAt"=now()
          FROM next WHERE n.id=next.id RETURNING n.id,n."claimId",
            LEAST(n."expiresAt", n."claimExpiresAt") AS deadline"#,
                &[],
            )
            .await?;
        let result = rows
            .first()
            .map(|row| {
                Ok::<_, Error>(Claim {
                    id: get(row, "id")?,
                    key: get(row, "claimId")?,
                    wait_until: get(row, "deadline")?
                })
            })
            .transpose()?;
        owned(fence)?;
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// commit the durable ambiguity barrier before any provider request
    pub(super) async fn admit(
        &self,
        claim: Claim,
        fence: &AtomicBool,
    ) -> Result<Option<Admitted>, Error> {
        owned(fence)?;
        let tx = self.work.begin().await?;
        let rows = tx
            .query(
                r#"UPDATE "NotificationDeliveryIntents" SET state='admitted',
            "claimId"=NULL,"claimExpiresAt"=NULL,"admittedAt"=clock_timestamp(),
            "attemptCount"="attemptCount"+1,"updatedAt"=now()
          WHERE id=$1 AND state='claimed' AND "claimId"=$2 AND "claimExpiresAt">clock_timestamp()
            AND "expiresAt">clock_timestamp() RETURNING "admittedAt","attemptCount""#,
                &[&claim.id, &claim.key],
            )
            .await?;
        let result = rows
            .first()
            .map(|row| {
                Ok::<_, Error>(Admitted {
                    id: claim.id,
                    at: get(row, "admittedAt")?,
                    attempts: get(row, "attemptCount")?,
                })
            })
            .transpose()?;
        owned(fence)?;
        tx.finish("COMMIT").await?;
        Ok(result)
    }
}

// resolve the common deadline first, then any independent explicit or automatic origin
const PHASE_DEADLINE: &str = r#"    CASE WHEN n."expiresAt">clock_timestamp() AND d."expiresAt">clock_timestamp()
     AND i."expiresAt">clock_timestamp()
     AND NOT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence" e
       WHERE e.kind='cancelled' AND e.key=n."crossingKey" AND e."expiresAt">clock_timestamp())
     AND (n.phase<>'prepare-disembark' OR NOT EXISTS (
       SELECT 1 FROM "NotificationDuePhases" a WHERE a."crossingKey"=n."crossingKey"
          AND a.phase='arrived' AND a."expiresAt">clock_timestamp()))
     THEN CASE WHEN EXISTS (
        SELECT 1 FROM "NotificationDeliveryOrigins" o JOIN "NotificationFollowRuleRevisions" r
          ON r.id=o."ruleRevisionId" WHERE o."intentId"=n.id AND o."bindingRevision"=i."bindingRevision" AND r.subject=i.subject)
      THEN LEAST(n."expiresAt", d."expiresAt", i."expiresAt")
      ELSE (SELECT LEAST(n."expiresAt", d."expiresAt", i."expiresAt", t."expiresAt")
        FROM "NotificationCurrentTrips" t WHERE t.id=n."tripId"
           AND t."installationId"=n."installationId" AND t."crossingKey"=n."crossingKey"
           AND t."vesselId"=d."vesselId" AND t."departedAt"=d."departedAt"
           AND t."expiresAt">clock_timestamp()
           AND NOT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence" e
             WHERE e."expiresAt">clock_timestamp() AND e.kind='newer' AND e.key=t."vesselId"
               AND e."sourceAt">t."departedAt" AND (n.phase<>'arrived' OR e."sourceAt"<=d."sourceObservedAt"))
           AND (t.state='active' OR (n.phase='arrived' AND t.state='arrived')))
      END END"#;

/// transfer only a live pending or pre-provider claim to its newly proved target
pub(super) async fn rotate_phase_targets(
    tx: &Transaction<'_>, device: &Uuid, revision: i32
) -> Result<(), Error> {
    // a definitive pre-provider deferral can retain an older verified revision
    let sql = format!(r#"UPDATE "NotificationDeliveryIntents" n
      SET "expectedTokenRevision"=$2,"updatedAt"=statement_timestamp()
      FROM "NotificationDuePhases" d, "NotificationInstallations" i
      WHERE n."installationId"=$1 AND i.id=n."installationId"
        AND n."crossingKey"=d."crossingKey" AND n.phase=d.phase
        AND n."expectedTokenRevision"<$2 AND i."tokenRevision"=$2 AND i."targetRejectedAt" IS NULL
        AND (n.state='pending' OR (n.state='claimed' AND n."claimExpiresAt">clock_timestamp()))
        AND ({PHASE_DEADLINE}) IS NOT NULL"#);
    tx.mutate(&sql, &[device, &revision]).await?;
    Ok(())
}

/// sample policy and current origins while retaining the exact admission marker
async fn read_admitted_phase(
    tx: &Transaction<'_>, marker: &Admitted
) -> Result<Option<Row>, Error> {
    let sql = format!(r#"SELECT n.phase,n."crossingKey",n."expectedTokenRevision",
      COALESCE((SELECT paused FROM "NotificationControls" WHERE key='global'),false) AS paused,
      (i."targetRejectedAt" IS NULL) AS "targetReady",
      {PHASE_DEADLINE} AS "effectiveExpiresAt"
      FROM "NotificationDeliveryIntents" n JOIN "NotificationDuePhases" d
        ON d."crossingKey"=n."crossingKey" AND d.phase=n.phase
      JOIN "NotificationInstallations" i ON i.id=n."installationId"
      WHERE n.id=$1 AND n.state='admitted' AND n."admittedAt"=$2 FOR UPDATE OF n SKIP LOCKED"#);
    Ok(tx.query(&sql, &[&marker.id, &marker.at]).await?.pop())
}

impl Delivery {
    /// release a known pre-provider refusal without inventing a receipt
    pub(super) async fn settle_before_send(
        &self,
        marker: &Admitted,
        outcome: Outcome,
    ) -> Result<(), Error> {
        let tx = self.work.begin().await?;
        settle_admitted(&tx, marker, outcome, false).await?;
        tx.finish("COMMIT").await
    }

    /// re-enter account, device and intent custody after durable admission
    pub(super) async fn phase_custody(
        &self,
        marker: &Admitted,
    ) -> Result<Option<PhaseCustody<'_>>, Error> {
        let project = self.work.project().ok_or(Error::Unavailable)?;
        let tx = self.work.begin().await?;
        let owners = tx
            .query(
                r#"SELECT n."installationId",i.subject FROM "NotificationDeliveryIntents" n
          JOIN "NotificationInstallations" i ON i.id=n."installationId"
          WHERE n.id=$1 AND n.state='admitted' AND n."admittedAt"=$2"#,
                &[&marker.id, &marker.at],
            )
            .await?;
        let Some(owner) = owners.first() else {
            tx.finish("COMMIT").await?;
            return Ok(None);
        };
        let id: Uuid = get(owner, "installationId")?;
        let subject: Option<String> = get(owner, "subject")?;
        let Some(device) = try_device(&tx, &id, subject.as_deref(), project).await? else {
            tx.finish("ROLLBACK").await?;
            return Err(Error::Conflict);
        };
        let revision: i32 = get(&device, "tokenRevision")?;
        let Some(row) = read_admitted_phase(&tx, marker).await? else {
            tx.finish("ROLLBACK").await?;
            return Err(Error::Conflict);
        };
        let expected: i32 = get(&row, "expectedTokenRevision")?;
        let expires: Option<SystemTime> = get(&row, "effectiveExpiresAt")?;
        // resolve rotation for only this live marker before its first physical attempt
        let Some(expires) = expires.filter(|_| expected <= revision) else {
            settle_admitted(&tx, marker, Outcome::NotSubmitted, false).await?;
            tx.finish("COMMIT").await?;
            return Ok(None);
        };
        // the locked verified installation can have rotated while this owner reentered custody
        if expected < revision {
            tx.mutate(r#"UPDATE "NotificationDeliveryIntents" SET "expectedTokenRevision"=$3,"updatedAt"=now()
                WHERE id=$1 AND "admittedAt"=$2 AND state='admitted'"#,
                &[&marker.id, &marker.at, &revision]).await?;
        }
        // preserve this known unsent marker at the verified revision even while quarantined
        if !get::<bool>(&row, "targetReady")? {
            settle_admitted(&tx, marker, Outcome::Deferred, false).await?;
            tx.finish("COMMIT").await?;
            return Ok(None);
        }
        let code: String = get(&row, "phase")?;
        Ok(Some(PhaseCustody {
            custody: Custody {
                tx,
                id,
                revision,
                project,
                target: get(&device, "target")?,
                expires
            },
            crossing_key: get(&row, "crossingKey")?,
            phase: Phase::parse(&code).ok_or(Error::Unavailable)?
        }))
    }
}

impl Delivery {
    /// lock a verified account generation before resolving its provider destination
    pub(super) async fn account_custody(
        &self,
        subject: &str,
        account: &AccountDevice,
        scope: Option<&ferry_application::jobs::wsf_notification_recipients::SubscriptionScope>,
        expires: SystemTime,
    ) -> Result<Option<Custody<'_>>, Error> {
        let project = self.work.project().ok_or(Error::Unavailable)?;
        let id = Uuid::parse(&account.installation_id).map_err(|_| Error::NotFound)?;
        let tx = self.work.begin().await?;
        tx.lock_subjects(std::iter::once(subject)).await?;
        let rows = tx
            .query(
                r#"SELECT target,"expiresAt" FROM "NotificationInstallations"
            WHERE id=$1 AND subject=$2 AND "providerProject"=$3 AND "tokenRevision"=$4
              AND "bindingRevision"=$5 AND "targetKind"='fcm-token'
              AND "expiresAt">clock_timestamp() AND "targetRejectedAt" IS NULL FOR UPDATE"#,
                &[
                    &id,
                    &subject,
                    &project,
                    &account.token_revision,
                    &account.binding_revision,
                ],
            )
            .await?;
        let Some(device) = rows.first() else {
            tx.finish("COMMIT").await?;
            return Ok(None);
        };
        // a current account association alone does not authorize an unsubscribed notice
        if !account_eligible(&tx, subject, scope).await? {
            tx.finish("COMMIT").await?;
            return Ok(None);
        }
        Ok(Some(Custody {
            tx,
            id,
            revision: account.token_revision,
            project,
            target: get(device, "target")?,
            expires: expires.min(get(device, "expiresAt")?),
        }))
    }
}

/// resolve account consent from the latest settings in the target transaction
async fn account_eligible(
    tx: &Transaction<'_>,
    subject: &str,
    scope: Option<&ferry_application::jobs::wsf_notification_recipients::SubscriptionScope>
) -> Result<bool, Error> {
    let settings = tx.query(
        r#"SELECT "appMetadata"::text AS metadata FROM "UserSettings" WHERE subject=$1"#,
        &[&subject]
    ).await?;
    let metadata = settings.first().map(|row| get::<Option<String>>(row, "metadata"))
        .transpose()?.flatten().and_then(|text| serde_json::from_str(&text).ok());
    Ok(match scope {
        Some(scope) => metadata.is_some_and(|metadata| scope_matches(scope, metadata)),
        None => metadata.as_ref().is_some_and(super::admin_notification_sql::eligible_notification_metadata)
    })
}

/// project normalized current rules through the same eligibility query as fanout
fn scope_matches(
    scope: &ferry_application::jobs::wsf_notification_recipients::SubscriptionScope,
    value: serde_json::Value,
) -> bool {
    use ferry_application::jobs::{
        alert_metadata_normalization::{AlertMetadataJsonValue, normalize_app_metadata},
        alert_subscription_rules::has_alert_rule_subscription,
    };
    let AlertMetadataJsonValue::Object(metadata) = metadata_value(value) else {
        return false;
    };
    let groups = super::wsf_notification_port::route_terminal_groups();
    let Ok(normalized) = normalize_app_metadata(&metadata, &groups) else {
        return false;
    };
    has_alert_rule_subscription(
        normalized.typed_alert_rules(),
        scope.input(),
        &mut ScopeClock,
    )
    .unwrap_or(false)
}

/// pass the persisted rule JSON through the existing normalizer
fn metadata_value(
    value: serde_json::Value,
) -> ferry_application::jobs::alert_metadata_normalization::AlertMetadataJsonValue {
    use ferry_application::jobs::alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue as Value,
    };
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(flag) => Value::Bool(flag),
        serde_json::Value::Number(number) => number.as_f64().map_or(Value::Null, Value::Number),
        serde_json::Value::String(text) => Value::String(text),
        serde_json::Value::Array(values) => {
            Value::Array(values.into_iter().map(metadata_value).collect())
        }
        serde_json::Value::Object(fields) => Value::Object(AlertMetadataJsonObject::new(
            fields
                .into_iter()
                .map(|(key, value)| (key, metadata_value(value)))
                .collect(),
        )),
    }
}

struct ScopeClock;

impl ferry_application::jobs::alert_subscription_rules::AlertRulePacificClock for ScopeClock {
    type Error = Error;

    /// preserve the existing reviewed Pacific time projection
    fn project_pacific_time(
        &mut self,
        seconds: f64,
    ) -> Result<Option<ferry_application::jobs::alert_subscription_rules::AlertRuleSourceTime>, Error>
    {
        Ok(super::wsf_notification_port::project_pacific(seconds))
    }

    /// sample the Pacific wall time for queue queries without a fixed event timestamp
    fn current_local_time(
        &mut self,
    ) -> Result<Option<ferry_application::jobs::alert_subscription_rules::AlertRuleSourceTime>, Error>
    {
        self.project_pacific_time(millis(SystemTime::now())? as f64 / 1_000.0)
    }
}

/// verify the durable transaction boundaries on the marked scheduler fixture database
pub(super) async fn verify_disposable(
    database: &ReadinessDatabase,
    sender: &super::push_runtime::Runtime
) -> Result<(), Error> {
    database
        .verify_fixture()
        .await
        .map_err(|_| Error::Unavailable)?;
    sender.verify_fixture_turns().await.map_err(|_| Error::Unavailable)?;
    let delivery = sender.deliveries();
    let project = delivery.project().ok_or(Error::Unavailable)?;
    let subject = "auth0|fixture-delivery-transaction";
    let now = millis(SystemTime::now())?;
    let scheduled = (now - 480_000) / 60_000 * 60;
    let setup = delivery.work.begin().await?;
    let calendar = setup
        .query(
            r#"SELECT
      to_char($1::timestamptz AT TIME ZONE 'America/Los_Angeles','YYYY-MM-DD') AS date,
      to_char($1::timestamptz AT TIME ZONE 'America/Los_Angeles','HH24:MI') AS slot,
      EXTRACT(ISODOW FROM $1::timestamptz AT TIME ZONE 'America/Los_Angeles')::int AS weekday"#,
            &[&time(scheduled * 1_000)],
        )
        .await?;
    let record = calendar.first().ok_or(Error::Unavailable)?;
    let date: String = get(record, "date")?;
    let slot: String = get(record, "slot")?;
    let weekday: i32 = get(record, "weekday")?;
    let metadata = serde_json::json!({"alertRules":[
        {"id":"delivery-exact","date":&date,"startTime":&slot,"endTime":&slot,"routeKey":"917:916",
         "daysOfWeek":[weekday],"terminalIds":["916"],"channels":["delays"]},
        {"id":"delivery-mismatched-day","date":&date,"startTime":&slot,"endTime":&slot,"routeKey":"916:917",
         "daysOfWeek":[weekday % 7 + 1],"terminalIds":["916"],"channels":["sailing-updates"]}
    ]}).to_string();
    setup.mutate(r#"INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
      VALUES ($1,$2::text::jsonb,'[]',now(),now())"#, &[&subject,&metadata]).await?;
    let older =
        Uuid::parse("10000000-0000-4000-8000-000000000010").map_err(|_| Error::Unavailable)?;
    let newer =
        Uuid::parse("10000000-0000-4000-8000-000000000020").map_err(|_| Error::Unavailable)?;
    let added =
        Uuid::parse("10000000-0000-4000-8000-000000000001").map_err(|_| Error::Unavailable)?;
    fixture_device(&setup, &older, subject, project, "fixture-phase-held", "1").await?;
    fixture_device(&setup, &newer, subject, project, "fixture-phase-other", "2").await?;
    setup.finish("COMMIT").await?;
    let fence = AtomicBool::new(true);
    let crossing = PublicCrossing {
        service_date: date,
        departure: "916".into(),
        arrival: "917".into(),
        vessel: "9001".into(),
        scheduled_seconds: scheduled,
    };
    let key = crossing.key();
    let observed = fixture_qualified_arrival(crossing, now)?;
    delivery
        .stage(std::slice::from_ref(&observed), &[], &[], &fence)
        .await?;
    let hold = delivery.work.begin().await?;
    hold.query(
        r#"SELECT id FROM "NotificationInstallations" WHERE id=$1 FOR UPDATE"#,
        &[&older],
    )
    .await?;
    let due_sql = format!(
        r#"SELECT {DUE_FIELDS}, "explicitEligible", "automaticEligible"
          FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#
    );
    let scan = delivery.work.begin().await?;
    let rows = scan.query(&due_sql, &[&key]).await?;
    let row = rows.first().ok_or(Error::Unavailable)?;
    // only explicit eligibility exists before any detector enrolls
    if !get::<bool>(row, "explicitEligible")? || get::<bool>(row, "automaticEligible")? {
        return Err(Error::Conflict);
    }
    let due = Due::read(row)?;
    expand_explicit(&scan, &due, project, &fence, &mut None).await?;
    if fixture_intents(&scan, &key).await? != 1 {
        return Err(Error::Conflict);
    }
    scan.finish("COMMIT").await?;
    hold.finish("ROLLBACK").await?;
    verify_backfill_and_recovery(delivery, &due, &observed, project, subject, &added, &fence).await?;
    verify_pretransport_reactivation(sender, &due.crossing, &slot, weekday).await?;
    verify_contended_pages(delivery, &due.crossing, &slot, weekday, project, &fence).await?;
    verify_reason_only_cancellation(sender, &due.crossing, project, &fence).await
}

/// prove a typed tidal cancellation reaches the same custody gates as a flagged crossing
async fn verify_reason_only_cancellation(
    sender: &super::push_runtime::Runtime, template: &PublicCrossing, project: &str, fence: &AtomicBool
) -> Result<(), Error> {
    let delivery = sender.deliveries();
    let now = millis(SystemTime::now())?;
    let crossing = PublicCrossing { departure: "924".into(), arrival: "925".into(), vessel: "9006".into(), ..template.clone() };
    let key = crossing.key();
    let departed = crossing.scheduled_seconds + 1;
    let device = Uuid::parse("40000000-0000-4000-8000-000000009006").map_err(|_| Error::Unavailable)?;
    let subject = "auth0|fixture-reason-only";
    let target = "fixture-tidal-reason-only";
    let capability = digest(&format!("disposable-delivery:{target}"));
    let setup = delivery.work.begin().await?;
    setup.mutate(r#"INSERT INTO "UserSettings" (subject,"favoriteRouteIds","createdAt","updatedAt")
       VALUES ($1,'[]',now(),now())"#, &[&subject]).await?;
    fixture_device(&setup, &device, subject, project, target, target).await?;
    setup.finish("COMMIT").await?;

    super::terminal_actor::notification_slot_matches(&fixture_schedule(&crossing, now, false),
        &crossing.departure, &crossing.arrival, &crossing.service_date, crossing.scheduled_seconds as f64, &crossing.vessel)
        .ok_or(Error::TripUnavailable)?;
    let hint = super::notification_sql::Crossing {
        service_date: crossing.service_date.clone(), departure: crossing.departure.clone(),
        arrival: crossing.arrival.clone(), vessel: crossing.vessel.clone(), scheduled_seconds: crossing.scheduled_seconds,
        departed_seconds: departed, source_millis: now-1
    };
    delivery.work.start_trip(&capability, &device, &hint).await?;
    let prepare = PhaseObservation { crossing: crossing.clone(), phase: Phase::PrepareDisembark,
        observed_ms: now, source_ms: Some(now-1), departed_seconds: Some(departed), eta_seconds: Some(now/1000+30) };
    delivery.stage(&[prepare], &[], &[], fence).await?;
    let tx = delivery.work.begin().await?;
    let due_sql = format!(r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases" WHERE "crossingKey"=$1"#);
    let due = Due::read(tx.query(&due_sql, &[&key]).await?.first().ok_or(Error::Unavailable)?)?;
    if !expand_automatic(&tx, &due, project, fence, &mut None).await? {
        return Err(Error::Conflict);
    }
    let id: Uuid = get(tx.query(r#"SELECT id FROM "NotificationDeliveryIntents" WHERE "crossingKey"=$1"#,
        &[&key]).await?.first().ok_or(Error::Unavailable)?, "id")?;
    tx.finish("COMMIT").await?;

    let hold = delivery.work.begin().await?;
    hold.query(r#"SELECT id FROM "NotificationInstallations" WHERE id=$1 FOR UPDATE"#, &[&device]).await?;
    let commit = async {
        // the old enrollment must reach the row wait before public cancellation commits
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let read = delivery.work.begin().await?;
                let rows = read.query(r#"SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE wait_event_type='Lock'
                  AND query LIKE '%"capabilityDigest"%' AND query LIKE '%FOR UPDATE%') AS waiting"#, &[]).await?;
                let waiting: bool = get(rows.first().ok_or(Error::Unavailable)?, "waiting")?;
                read.finish("COMMIT").await?;
                if waiting {
                    return Ok::<_, Error>(());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.map_err(|_| Error::Unavailable)??;
        let schedule = fixture_schedule(&crossing, now, true);
        let cancelled = super::wsf_notification_observation::capture_cancellations(&schedule.ordered_handles(), now as f64/1000.0);
        if cancelled.len() != 1 || cancelled[0].key() != key {
            return Err(Error::Conflict);
        }
        delivery.stage(&[], &[], &cancelled, fence).await?;
        hold.finish("ROLLBACK").await
    };
    let (waiting, committed) = futures_util::future::join(delivery.work.start_trip(&capability, &device, &hint), commit).await;
    committed?;
    if !matches!(waiting, Err(Error::TripUnavailable)) {
        return Err(Error::Conflict);
    }
    let admitted = fixture_admission(delivery, &id, fence).await?;
    sender.verify_fixture_phase(admitted, fence, Outcome::Cancelled).await.map_err(|_| Error::Unavailable)?;
    assert_fixture_intent(delivery, &id, "not_submitted", 0, due.expires).await
}

/// prove a held prefix cannot hide the seventeenth valid recipient from either scan
async fn verify_contended_pages(
    delivery: &Delivery, template: &PublicCrossing, slot: &str, weekday: i32,
    project: &str, fence: &AtomicBool
) -> Result<(), Error> {
    let now = millis(SystemTime::now())?;
    let crossing = PublicCrossing { departure: "922".into(), arrival: "923".into(), vessel: "9005".into(), ..template.clone() };
    let key = crossing.key();
    let phase = fixture_qualified_arrival(crossing.clone(), now)?;
    let departed = time(phase.departed_seconds.ok_or(Error::Unavailable)? * 1_000);
    let metadata = serde_json::json!({"alertRules":[{
        "id":"fixture-page-exact","date":crossing.service_date,"startTime":slot,"endTime":slot,
        "routeKey":"922:923","daysOfWeek":[weekday],"terminalIds":["922"],"channels":["sailing-updates"]
    }]}).to_string();
    let setup = delivery.work.begin().await?;
    let subjects = (0..=PAGE).map(|index| format!("auth0|fixture-page-{index:02}")).collect::<Vec<_>>();
    // keep the subject and trip ordering identical across the two scans
    for (index, subject) in subjects.iter().enumerate() {
        let target = format!("fixture-page-{index:02}");
        let device = Uuid::parse(&format!("30000000-0000-4000-8000-{index:012}")).map_err(|_| Error::Unavailable)?;
        let trip = Uuid::parse(&format!("40000000-0000-4000-8000-{index:012}")).map_err(|_| Error::Unavailable)?;
        setup.mutate(r#"INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
            VALUES ($1,$2::text::jsonb,'[]',now(),now())"#, &[subject,&metadata]).await?;
        fixture_device(&setup, &device, subject, project, &target, &target).await?;
        setup.mutate(r#"INSERT INTO "NotificationCurrentTrips" (id,"installationId","crossingKey","serviceDate",
            "scheduledDepartureAt","vesselId","departureTerminalId","arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
            VALUES ($1,$2,$3,$4,$5,'9005','922','923',$6,$7,$8)"#,
            &[&trip,&device,&key,&PgDate::parse(&crossing.service_date).map_err(|_| Error::Unavailable)?,
                &time(crossing.scheduled_seconds*1000),&departed,&time(now-5_000),&time(now+600_000)]).await?;
    }
    setup.finish("COMMIT").await?;
    let dock = VesselObservation {
        vessel: crossing.vessel.clone(), source_ms: now-1, received_ms: now,
        departed_seconds: phase.departed_seconds,in_service: true,at_dock: true,underway: None,eta_seconds: None,
        dock: Some(VesselDockObservation { departing: Some(crossing.departure.clone()), arriving: Some(crossing.arrival.clone()),
            loading: None, present_terminal: Some(crossing.arrival.clone()) })
    };
    delivery.stage(&[phase], &[dock], &[], fence).await?;
    let held = delivery.work.begin().await?;
    held.lock_subjects(subjects.iter().take(PAGE as usize).map(String::as_str)).await?;
    let mut held = Some(held);
    let mut auto = None;
    let mut explicit = None;
    // poll beyond the held prefix and later prove that the skipped page wraps
    for (polls, expected) in [(2, 1), (PAGE + 1, PAGE + 1)] {
        for _ in 0..polls {
            let scan = delivery.work.begin().await?;
            let sql = format!(r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#);
            let due = Due::read(scan.query(&sql, &[&key]).await?.first().ok_or(Error::Unavailable)?)?;
            expand_automatic(&scan, &due, project, fence, &mut auto).await?;
            expand_explicit(&scan, &due, project, fence, &mut explicit).await?;
            scan.finish("COMMIT").await?;
        }
        let read = delivery.work.begin().await?;
        let joined = read.query(r#"SELECT count(*) AS count FROM "NotificationDeliveryIntents" n
            JOIN "NotificationDeliveryOrigins" o ON o."intentId"=n.id
            WHERE n."crossingKey"=$1 AND n."tripId" IS NOT NULL"#, &[&key]).await?;
        if fixture_intents(&read, &key).await? != expected || get::<i64>(joined.first().ok_or(Error::Unavailable)?, "count")? != expected {
            return Err(Error::Conflict);
        }
        read.finish("COMMIT").await?;
        if let Some(held) = held.take() {
            held.finish("ROLLBACK").await?;
        }
    }
    Ok(())
}

/// verify definitive refusal and renewed origins with the marked fixture sender
async fn verify_pretransport_reactivation(
    sender: &super::push_runtime::Runtime,
    template: &PublicCrossing,
    slot: &str,
    weekday: i32
) -> Result<(), Error> {
    let delivery = sender.deliveries();
    let project = delivery.project().ok_or(Error::Unavailable)?;
    let fence = AtomicBool::new(true);
    // each phase begins with one explicit follow that is revoked after durable admission
    for (departure, arrival, vessel, target, automatic) in [
        ("918", "919", "9003", "fixture-r3-follow", false),
        ("920", "921", "9004", "fixture-r3-trip", true)
    ] {
        let now = millis(SystemTime::now())?;
        let crossing = PublicCrossing { departure: departure.into(), arrival: arrival.into(),
            vessel: vessel.into(), ..template.clone() };
        let key = crossing.key();
        let phase = fixture_qualified_arrival(crossing.clone(), now)?;
        let subject = format!("auth0|{target}");
        let device = Uuid::parse(&format!("10000000-0000-4000-8000-00000000{vessel}"))
            .map_err(|_| Error::Unavailable)?;
        let metadata = serde_json::json!({"alertRules":[{
            "id":"fixture-r3-exact","date":crossing.service_date,"startTime":slot,"endTime":slot,
            "routeKey":format!("{departure}:{arrival}"),"daysOfWeek":[weekday],
            "terminalIds":[departure],"channels":["sailing-updates"]
        }]}).to_string();
        let setup = delivery.work.begin().await?;
        setup.mutate(r#"INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
          VALUES ($1,$2::text::jsonb,'[]',now(),now())"#, &[&subject,&metadata]).await?;
        fixture_device(&setup, &device, &subject, project, target, vessel).await?;
        setup.finish("COMMIT").await?;
        delivery.stage(std::slice::from_ref(&phase), &[], &[], &fence).await?;
        let due_sql = format!(r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#);
        let scan = delivery.work.begin().await?;
        let due = Due::read(scan.query(&due_sql, &[&key]).await?.first().ok_or(Error::Unavailable)?)?;
        if !expand_explicit(&scan, &due, project, &fence, &mut None).await? {
            return Err(Error::Conflict);
        }
        let rows = scan.query(r#"SELECT id FROM "NotificationDeliveryIntents" WHERE "crossingKey"=$1"#,
            &[&key]).await?;
        let intent: Uuid = get(rows.first().ok_or(Error::Unavailable)?, "id")?;
        scan.finish("COMMIT").await?;

        let admission = fixture_admission(delivery, &intent, &fence).await?;
        let revoke = delivery.work.begin().await?;
        revoke.lock_subjects(std::iter::once(subject.as_str())).await?;
        revoke.mutate(r#"DELETE FROM "NotificationFollowRuleRevisions" WHERE subject=$1"#, &[&subject]).await?;
        revoke.mutate(r#"UPDATE "UserSettings" SET "appMetadata"='{}'::jsonb WHERE subject=$1"#, &[&subject]).await?;
        revoke.finish("COMMIT").await?;
        sender.verify_fixture_phase(admission, &fence, Outcome::Cancelled).await.map_err(|_| Error::Unavailable)?;
        assert_fixture_intent(delivery, &intent, "not_submitted", 0, due.expires).await?;

        // exercise a distinct rule revision or another independent trip origin
        if automatic {
            fixture_new_auto_origin(delivery, &due, &phase, &device, project, &fence).await?;
        } else {
            let readd = delivery.work.begin().await?;
            readd.lock_subjects(std::iter::once(subject.as_str())).await?;
            readd.mutate(r#"UPDATE "UserSettings" SET "appMetadata"=$2::text::jsonb WHERE subject=$1"#,
                &[&subject,&metadata]).await?;
            if !expand_explicit(&readd, &due, project, &fence, &mut None).await? {
                return Err(Error::Conflict);
            }
            readd.finish("COMMIT").await?;
        }
        assert_fixture_intent(delivery, &intent, "pending", 0, due.expires).await?;

        // repeat final gate loss beyond the transport budget without opening a provider request
        for _ in 0..=MAX_ATTEMPTS {
            let admission = fixture_admission(delivery, &intent, &fence).await?;
            sender.verify_fixture_phase(admission, &AtomicBool::new(false), Outcome::Cancelled)
                .await.map_err(|_| Error::Unavailable)?;
            assert_fixture_intent(delivery, &intent, "pending", 0, due.expires).await?;
        }
        if automatic {
            assert_fixture_trip_state(delivery, &device, "arrived").await?;
        }
        let admission = fixture_admission(delivery, &intent, &fence).await?;
        sender.verify_fixture_phase(admission, &fence, Outcome::Accepted).await.map_err(|_| Error::Unavailable)?;
        assert_fixture_intent(delivery, &intent, "accepted", 1, due.expires).await?;
        if automatic {
            assert_fixture_trip_state(delivery, &device, "arrived").await?;
        }
        let after = delivery.work.begin().await?;
        let (_, state) = materialize(&after, &due, &device, 1, None).await?;
        if state != "accepted" || fixture_intents(&after, &key).await? != 1 {
            return Err(Error::Conflict);
        }
        after.finish("COMMIT").await?;
    }
    Ok(())
}

/// establish a new detector after an explicit origin was definitively refused
async fn fixture_new_auto_origin(
    delivery: &Delivery,
    due: &Due,
    phase: &PhaseObservation,
    device: &Uuid,
    project: &str,
    fence: &AtomicBool
) -> Result<(), Error> {
    let departed = phase.departed_seconds.ok_or(Error::Unavailable)?;
    let now = millis(SystemTime::now())?;
    let crossing = &due.crossing;
    let trip = delivery.work.begin().await?;
    trip.mutate(r#"INSERT INTO "NotificationCurrentTrips"
      ("installationId","crossingKey","serviceDate","scheduledDepartureAt","vesselId","departureTerminalId",
       "arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
      VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
        &[device,&due.key,&PgDate::parse(&crossing.service_date).map_err(|_| Error::Unavailable)?,
          &time(crossing.scheduled_seconds*1000),&crossing.vessel,&crossing.departure,&crossing.arrival,
          &time(departed*1000),&time(now-5000),&time(now+600_000)]).await?;
    trip.finish("COMMIT").await?;
    let dock = VesselObservation {
        vessel: crossing.vessel.clone(), source_ms: now, received_ms: now, departed_seconds: Some(departed),
        in_service: true, at_dock: true, underway: None, eta_seconds: None,
        dock: Some(VesselDockObservation { departing: Some(crossing.departure.clone()), arriving: Some(crossing.arrival.clone()),
            loading: None, present_terminal: Some(crossing.arrival.clone()) })
    };
    delivery.stage(&[], &[dock], &[], fence).await?;
    let scan = delivery.work.begin().await?;
    let sql = format!(r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#);
    let current = Due::read(scan.query(&sql, &[&due.key]).await?.first().ok_or(Error::Unavailable)?)?;
    if !expand_automatic(&scan, &current, project, fence, &mut None).await? {
        return Err(Error::Conflict);
    }
    scan.finish("COMMIT").await
}

/// require the same intent, unchanged deadline and precise physical attempt budget
async fn assert_fixture_intent(
    delivery: &Delivery,
    id: &Uuid,
    state: &str,
    attempts: i32,
    expires: SystemTime
) -> Result<(), Error> {
    let read = delivery.work.begin().await?;
    let rows = read.query(r#"SELECT state,"attemptCount","expiresAt" FROM "NotificationDeliveryIntents" WHERE id=$1"#,&[id]).await?;
    let row = rows.first().ok_or(Error::Unavailable)?;
    if get::<String>(row, "state")? != state || get::<i32>(row,"attemptCount")? != attempts
        || get::<SystemTime>(row,"expiresAt")? != expires
    {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await
}

/// verify that a qualified arrival retains arrival-only custody across retries
async fn assert_fixture_trip_state(delivery: &Delivery, device: &Uuid, state: &str) -> Result<(), Error> {
    let read = delivery.work.begin().await?;
    let rows = read.query(r#"SELECT state FROM "NotificationCurrentTrips" WHERE "installationId"=$1"#,&[device]).await?;
    if get::<String>(rows.first().ok_or(Error::Unavailable)?, "state")? != state {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await
}

/// publish the fixture slot through the same owned public schedule cache
fn fixture_schedule(
    crossing: &PublicCrossing, now: u64, tidal: bool
) -> ferry_application::jobs::wsf_public_schedule_cache::WsfPublicScheduleCache {
    use ferry_application::jobs::{
        wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{WsfScheduleCancellationReason, WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel, wsf_schedule_key}
    };
    let schedules = WsfPublicScheduleCache::default();
    let slot: WsfSchedulePairSlot<WsfOwnedScheduleCrossing, _> = WsfSchedulePairSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: tidal.then_some(WsfScheduleCancellationReason::Tidal),
        crossing: None,
        has_passed: false,
        mate_id: crossing.arrival.clone(),
        time: crossing.scheduled_seconds as f64,
        vessel: WsfScheduleSlotVessel::Fallback {
            abbreviation: "FXT".into(), id: crossing.vessel.clone(), name: "Fixture".into(),
            speed: 15.0, tall_vehicle_capacity: 30.0, vehicle_capacity: 100.0, vessel_watch_url: String::new()
        },
        vessel_position: None,
        wuid: "fixture-qualified-arrival".into()
    };
    schedules.publish_owned(WsfSchedulePairData {
        key: wsf_schedule_key(&crossing.departure, &crossing.arrival, &crossing.service_date),
        date: crossing.service_date.clone(), forecast_source_updated_at: None,
        mate_id: crossing.arrival.clone(), slots: vec![slot], source_updated_at: now as f64,
        terminal_id: crossing.departure.clone(), valid_range: None
    });
    schedules
}

/// drive a disposable exact follow through the same qualified arrival projector
fn fixture_qualified_arrival(crossing: PublicCrossing, now: u64) -> Result<PhaseObservation, Error> {
    let schedules = fixture_schedule(&crossing, now, false);
    let mut qualified = super::wsf_notification_observation::QualifiedTransitions::default();
    let mut vessel = VesselObservation {
        vessel: crossing.vessel.clone(), source_ms: now - 230_000, received_ms: now - 229_000,
        departed_seconds: Some(crossing.scheduled_seconds - 60),
        in_service: true, at_dock: false, underway: Some(crossing.clone()), eta_seconds: None, dock: None
    };
    qualified.observe(std::slice::from_ref(&vessel), &schedules, now - 120_000);
    // a newer upstream timestamp is still stale even with a fresh receipt and five-minute eta
    vessel.source_ms = now - 210_000;
    vessel.received_ms = now;
    vessel.eta_seconds = Some(now / 1_000 + 120);
    if !qualified.observe(std::slice::from_ref(&vessel), &schedules, now).is_empty() {
        return Err(Error::Conflict);
    }
    vessel.at_dock = true;
    vessel.underway = None;
    vessel.dock = Some(VesselDockObservation {
        departing: Some(crossing.departure), arriving: Some(crossing.arrival.clone()),
        loading: None, present_terminal: Some(crossing.arrival)
    });
    // the stale dock must leave the previously confirmed underway anchor usable
    if !qualified.observe(std::slice::from_ref(&vessel), &schedules, now).is_empty() {
        return Err(Error::Conflict);
    }
    vessel.source_ms = now - 1;
    qualified.observe(&[vessel], &schedules, now).pop().ok_or(Error::Unavailable)
}

/// seed a verified synthetic account installation inside the owned fixture
async fn fixture_device(
    tx: &Transaction<'_>,
    id: &Uuid,
    subject: &str,
    project: &str,
    target: &str,
    label: &str,
) -> Result<(), Error> {
    let capability = digest(&format!("disposable-delivery:{label}"));
    tx.mutate(r#"INSERT INTO "NotificationInstallations"
      (id,"capabilityDigest",platform,"providerProject","targetKind",target,subject,"lastSeenAt","expiresAt")
      VALUES ($1,$2,'web',$3,'fcm-token',$4,$5,now(),now()+interval '1 hour')"#,
      &[id,&capability,&project,&target,&subject]).await?;
    Ok(())
}

/// count only intents for the isolated fixture crossing
async fn fixture_intents(tx: &Transaction<'_>, key: &str) -> Result<i64, Error> {
    let rows = tx
        .query(
            r#"SELECT count(*) AS count FROM "NotificationDeliveryIntents" WHERE "crossingKey"=$1"#,
            &[&key],
        )
        .await?;
    get(rows.first().ok_or(Error::Unavailable)?, "count")
}

/// prove backfill, origin revocation, rotation and ambiguous restart recovery together
async fn verify_backfill_and_recovery(
    delivery: &Delivery,
    due: &Due,
    observed: &PhaseObservation,
    project: &str,
    subject: &str,
    added: &Uuid,
    fence: &AtomicBool,
) -> Result<(), Error> {
    let backfill = delivery.work.begin().await?;
    expand_explicit(&backfill, due, project, fence, &mut None).await?;
    if fixture_intents(&backfill, &due.key).await? != 2 {
        return Err(Error::Conflict);
    }
    expand_explicit(&backfill, due, project, fence, &mut None).await?;
    fixture_device(
        &backfill,
        added,
        subject,
        project,
        "fixture-phase-late-device",
        "3",
    )
    .await?;
    expand_explicit(&backfill, due, project, fence, &mut None).await?;
    let revisions = backfill
        .query(
            r#"SELECT count(*) AS count FROM "NotificationFollowRuleRevisions"
      WHERE subject=$1"#,
            &[&subject],
        )
        .await?;
    if fixture_intents(&backfill, &due.key).await? != 3 || get::<i64>(&revisions[0], "count")? != 1
    {
        return Err(Error::Conflict);
    }
    let departed = due.crossing.scheduled_seconds.saturating_sub(60);
    let departed_at = time(departed * 1_000);
    let dock_ms = millis(SystemTime::now())?;
    backfill.mutate(r#"INSERT INTO "NotificationCurrentTrips"
        ("installationId","crossingKey","serviceDate","scheduledDepartureAt","vesselId","departureTerminalId",
         "arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
        &[added,&due.key,&PgDate::parse(&due.crossing.service_date).map_err(|_| Error::Unavailable)?,
          &time(due.crossing.scheduled_seconds*1_000),&due.crossing.vessel,&due.crossing.departure,
          &due.crossing.arrival,&departed_at,&time(dock_ms-5_000),&time(dock_ms+600_000)]).await?;
    backfill.finish("COMMIT").await?;
    let mut vessel = VesselObservation {
        vessel: due.crossing.vessel.clone(),
        source_ms: dock_ms,
        received_ms: dock_ms,
        departed_seconds: Some(departed),
        in_service: true,
        at_dock: true,
        underway: None,
        eta_seconds: None,
        dock: Some(VesselDockObservation {
            departing: Some(due.crossing.departure.clone()),
            arriving: Some(due.crossing.arrival.clone()),
            loading: None,
            present_terminal: Some(due.crossing.arrival.clone()),
        }),
    };
    // original terminal fields cannot override affirmative evidence at the origin
    if let Some(dock) = vessel.dock.as_mut() {
        dock.present_terminal = Some(due.crossing.departure.clone());
    }
    delivery
        .stage(&[], std::slice::from_ref(&vessel), &[], fence)
        .await?;
    let check = delivery.work.begin().await?;
    let rows = check
        .query(
            r#"SELECT "automaticEligible" FROM "NotificationDuePhases"
      WHERE "crossingKey"=$1 AND phase='arrived'"#,
            &[&due.key],
        )
        .await?;
    if get::<bool>(&rows[0], "automaticEligible")? {
        return Err(Error::Conflict);
    }
    check.finish("COMMIT").await?;
    if let Some(dock) = vessel.dock.as_mut() {
        dock.present_terminal = Some(due.crossing.arrival.clone());
    }
    delivery.stage(&[], &[vessel], &[], fence).await?;
    let tx = delivery.work.begin().await?;
    let due_sql = format!(
        r#"SELECT {DUE_FIELDS} FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#
    );
    let rows = tx.query(&due_sql, &[&due.key]).await?;
    let current = Due::read(rows.first().ok_or(Error::Unavailable)?)?;
    // merging automatic eligibility retains one intent for the same device and phase
    if !expand_automatic(&tx, &current, project, fence, &mut None).await? || fixture_intents(&tx, &due.key).await? != 3 {
        return Err(Error::Conflict);
    }
    tx.mutate(
        r#"DELETE FROM "NotificationFollowRuleRevisions" WHERE subject=$1"#,
        &[&subject],
    )
    .await?;
    let result = tx
        .query(
            r#"SELECT id FROM "NotificationDeliveryIntents"
      WHERE "crossingKey"=$1 AND "installationId"=$2"#,
            &[&due.key, added],
        )
        .await?;
    let intent: Uuid = get(&result[0], "id")?;
    tx.finish("COMMIT").await?;
    verify_deferred_custody(delivery, &intent, added, fence).await?;
    let marker = fixture_admission(delivery, &intent, fence).await?;
    let attempt = Uuid::parse("40000000-0000-4000-8000-000000009007").map_err(|_| Error::Unavailable)?;
    let capability = digest("disposable-delivery:3");
    let nonce = digest("fixture-live-admission-rotation");
    let target = "fixture-phase-rotated";
    let proof = super::notification_sql::Challenge {
        id: &attempt, capability_digest: &capability, nonce_digest: &nonce, platform: "web", target,
        project, expected_installation: Some(added), expected: Some(1)
    };
    // the same possession confirmation cannot rewrite or reopen a durable admitted row
    if !matches!(delivery.work.create_challenge(&proof, "127.0.0.46").await?, super::notification_sql::ChallengeAdmission::Send(_)) {
        return Err(Error::Conflict);
    }
    let ready = delivery.work.confirm(&attempt, &capability, &nonce, project).await?;
    if ready.token_revision != 2 || ready.installation_id != added.text() {
        return Err(Error::Conflict);
    }
    let read = delivery.work.begin().await?;
    let rows = read.query(r#"SELECT "expectedTokenRevision" FROM "NotificationDeliveryIntents" WHERE id=$1"#, &[&intent]).await?;
    if get::<i32>(rows.first().ok_or(Error::Unavailable)?, "expectedTokenRevision")? != 1 {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await?;
    let phase = delivery
        .phase_custody(&marker)
        .await?
        .ok_or(Error::Conflict)?;
    // only the sender's original in-process marker can finish reentering fresh custody
    if phase.custody.revision != 2 || phase.custody.target != target {
        return Err(Error::Conflict);
    }
    phase.custody.finish(Outcome::Unavailable).await?;
    let recovered = verify_quarantined_rotation(delivery, &marker, due, added, &proof, fence).await?;
    verify_restart_and_expiry(delivery, due, observed, &recovered, fence).await
}

/// verify known unsent custody across a quarantine and a second proved rotation
async fn verify_quarantined_rotation(
    delivery: &Delivery,
    marker: &Admitted,
    due: &Due,
    device: &Uuid,
    prior: &super::notification_sql::Challenge<'_>,
    fence: &AtomicBool
) -> Result<Admitted, Error> {
    let quarantine = delivery.work.begin().await?;
    // arrange the ordering where the local marker had yet to adopt revision two
    quarantine.mutate(r#"UPDATE "NotificationDeliveryIntents" SET "expectedTokenRevision"=1 WHERE id=$1"#, &[&marker.id]).await?;
    quarantine.mutate(r#"UPDATE "NotificationInstallations" SET "targetRejectedAt"=now()
        WHERE id=$1 AND "tokenRevision"=2"#, &[device]).await?;
    quarantine.finish("COMMIT").await?;
    // the running owner may settle its own definitely unsent admission without a retry penalty
    if delivery.phase_custody(marker).await?.is_some() {
        return Err(Error::Conflict);
    }
    assert_fixture_intent(delivery, &marker.id, "pending", 0, due.expires).await?;
    let setup = delivery.work.begin().await?;
    let revision = setup.query(r#"SELECT "expectedTokenRevision" FROM "NotificationDeliveryIntents" WHERE id=$1"#, &[&marker.id]).await?;
    // custody retained the latest proved generation while its destination was rejected
    if get::<i32>(revision.first().ok_or(Error::Unavailable)?, "expectedTokenRevision")? != 2 {
        return Err(Error::Conflict);
    }
    // also exercise deferral when the owner had never acquired the rotated row
    setup.mutate(r#"UPDATE "NotificationDeliveryIntents" SET "expectedTokenRevision"=1 WHERE id=$1"#, &[&marker.id]).await?;
    setup.mutate(r#"UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval '3 minutes',
        "consumedAt"=now()-interval '2 minutes',"expiresAt"=now()-interval '1 minute' WHERE id=$1"#, &[prior.id]).await?;
    setup.finish("COMMIT").await?;
    let attempt = Uuid::parse("40000000-0000-4000-8000-000000009008").map_err(|_| Error::Unavailable)?;
    let nonce = digest("fixture-quarantined-admission-rotation");
    let proof = super::notification_sql::Challenge {
        id: &attempt, capability_digest: prior.capability_digest, nonce_digest: &nonce, platform: prior.platform,
        target: "fixture-phase-rotated-again", project: prior.project, expected_installation: Some(device), expected: Some(2)
    };
    // a distinct proved target can adopt the live recoverable work from revision one
    if !matches!(delivery.work.create_challenge(&proof, "127.0.0.46").await?, super::notification_sql::ChallengeAdmission::Send(_)) {
        return Err(Error::Conflict);
    }
    let ready = delivery.work.confirm(&attempt, proof.capability_digest, &nonce, proof.project).await?;
    let read = delivery.work.begin().await?;
    let revision = read.query(r#"SELECT "expectedTokenRevision" FROM "NotificationDeliveryIntents" WHERE id=$1"#, &[&marker.id]).await?;
    // confirmation advanced the pending row without changing the attempt or deadline
    if ready.token_revision != 3 || get::<i32>(revision.first().ok_or(Error::Unavailable)?, "expectedTokenRevision")? != 3 {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await?;
    assert_fixture_intent(delivery, &marker.id, "pending", 0, due.expires).await?;
    fixture_admission(delivery, &marker.id, fence).await
}

/// verify preserved ambiguity and expiry with fresh transactions after a simulated crash
async fn verify_restart_and_expiry(
    delivery: &Delivery,
    due: &Due,
    observed: &PhaseObservation,
    marker: &Admitted,
    fence: &AtomicBool,
) -> Result<(), Error> {
    let admitted = delivery.work.begin().await?;
    admitted
        .mutate(
            r#"UPDATE "NotificationDeliveryIntents" SET state='admitted',
      "admittedAt"=clock_timestamp()-interval '11 seconds' WHERE id=$1"#,
            &[&marker.id],
        )
        .await?;
    admitted.finish("COMMIT").await?;
    // a fresh connection retains the provider ambiguity from the committed marker
    let recovered = delivery.work.begin().await?;
    expire_work(&recovered).await?;
    let state = recovered
        .query(
            r#"SELECT state,"installationId" FROM "NotificationDeliveryIntents" WHERE id=$1"#,
            &[&marker.id],
        )
        .await?;
    if get::<String>(&state[0], "state")? != "unknown" {
        return Err(Error::Conflict);
    }
    // neither a newly materialized origin nor a token revision change revives unknown custody
    let device: Uuid = get(&state[0], "installationId")?;
    let (_, state) = materialize(&recovered, due, &device, 3, None).await?;
    if state != "unknown" {
        return Err(Error::Conflict);
    }
    recovered
        .mutate(
            r#"UPDATE "NotificationDuePhases"
      SET "observedAt"=now()-interval '6 minutes',"expiresAt"=now()-interval '1 second'
      WHERE "crossingKey"=$1 AND phase='arrived'"#,
            &[&due.key],
        )
        .await?;
    expire_work(&recovered).await?;
    recovered.finish("COMMIT").await?;
    delivery
        .stage(std::slice::from_ref(observed), &[], &[], fence)
        .await?;
    let repeated = delivery.work.begin().await?;
    let rows = repeated
        .query(
            r#"SELECT "expiresAt"<clock_timestamp() AS expired
      FROM "NotificationDuePhases" WHERE "crossingKey"=$1 AND phase='arrived'"#,
            &[&due.key],
        )
        .await?;
    if !get::<bool>(&rows[0], "expired")? || fixture_intents(&repeated, &due.key).await? != 3 {
        return Err(Error::Conflict);
    }
    repeated.finish("COMMIT").await?;
    verify_stage_rollback(delivery, observed, fence).await?;
    verify_privacy_retention(delivery, fence).await?;
    println!(
        "Notification delivery transactions: weekday, contention, late backfill, merged origin, quarantine deferral, rotation, unknown recovery, tombstone, retention races, and staging rollback passed"
    );
    Ok(())
}

/// verify a failed phase write leaves previously staged observations replayable
async fn verify_stage_rollback(
    delivery: &Delivery,
    observed: &PhaseObservation,
    fence: &AtomicBool,
) -> Result<(), Error> {
    let now = millis(SystemTime::now())?;
    let mut crossing = observed.crossing.clone();
    crossing.scheduled_seconds += 60;
    let valid = PhaseObservation {
        crossing: crossing.clone(),
        phase: Phase::Arrived,
        observed_ms: now,
        source_ms: None,
        departed_seconds: None,
        eta_seconds: None,
    };
    let key = crossing.key();
    crossing.arrival = crossing.departure.clone();
    let invalid = PhaseObservation {
        crossing,
        phase: Phase::Arrived,
        observed_ms: now,
        source_ms: None,
        departed_seconds: None,
        eta_seconds: None,
    };
    let observations = [valid, invalid];
    if delivery.stage(&observations, &[], &[], fence).await.is_ok() {
        return Err(Error::Conflict);
    }
    let read = delivery.work.begin().await?;
    let rows = read
        .query(
            r#"SELECT "crossingKey" FROM "NotificationDuePhases" WHERE "crossingKey"=$1"#,
            &[&key],
        )
        .await?;
    if !rows.is_empty() {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await?;
    delivery.stage(&observations[..1], &[], &[], fence).await?;
    delivery.stage(&observations[..1], &[], &[], fence).await?;
    let read = delivery.work.begin().await?;
    let rows = read
        .query(
            r#"SELECT "crossingKey" FROM "NotificationDuePhases" WHERE "crossingKey"=$1"#,
            &[&key],
        )
        .await?;
    if rows.len() != 1 {
        return Err(Error::Conflict);
    }
    read.finish("COMMIT").await
}

/// verify abandoned proof cleanup and conditional idle retirement
async fn verify_privacy_retention(delivery: &Delivery, fence: &AtomicBool) -> Result<(), Error> {
    let project = delivery.project().ok_or(Error::Unavailable)?;
    let subject = "auth0|fixture-delivery-transaction";
    let expired =
        Uuid::parse("10000000-0000-4000-8000-000000000040").map_err(|_| Error::Unavailable)?;
    let renewed =
        Uuid::parse("10000000-0000-4000-8000-000000000050").map_err(|_| Error::Unavailable)?;
    let setup = delivery.work.begin().await?;
    fixture_device(
        &setup,
        &expired,
        subject,
        project,
        "fixture-phase-expired-device",
        "4",
    )
    .await?;
    fixture_device(
        &setup,
        &renewed,
        subject,
        project,
        "fixture-phase-renewed-device",
        "5",
    )
    .await?;
    setup
        .mutate(
            r#"UPDATE "NotificationInstallations"
       SET "lastSeenAt"=now()-interval '2 days',"expiresAt"=now()-interval '1 minute'
       WHERE id IN ($1,$2)"#,
            &[&expired, &renewed],
        )
        .await?;
    let capability = digest("fixture-abandoned-registration");
    let nonce = digest("fixture-unused-proof");
    setup.mutate(r#"INSERT INTO "NotificationRegistrationChallenges"
      (id,"capabilityDigest","nonceDigest",platform,"providerProject","targetKind",target,"createdAt","updatedAt","expiresAt")
      VALUES(gen_random_uuid(),$1,$2,'web',$3,'fcm-token','fixture-abandoned-device',
        now()-interval '3 minutes',now()-interval '3 minutes',now()-interval '2 minutes')"#,
      &[&capability,&nonce,&project]).await?;
    setup.finish("COMMIT").await?;
    let renewal = delivery.work.begin().await?;
    renewal.lock_subjects(std::iter::once(subject)).await?;
    renewal
        .mutate(
            r#"UPDATE "NotificationInstallations" SET "lastSeenAt"=now(),
      "expiresAt"=now()+interval '1 hour' WHERE id=$1"#,
            &[&renewed],
        )
        .await?;
    delivery.prune_idle_installation(fence).await?;
    renewal.finish("COMMIT").await?;
    // a stale expiry candidate must not retire the just-renewed device
    let maintenance = delivery.work.begin().await?;
    if retire_idle(&maintenance, &renewed, Some(subject)).await? {
        return Err(Error::Conflict);
    }
    if !retire_idle(&maintenance, &expired, Some(subject)).await? {
        return Err(Error::Conflict);
    }
    expire_work(&maintenance).await?;
    let remaining = maintenance
        .query(
            r#"SELECT id FROM "NotificationRegistrationChallenges"
        WHERE "capabilityDigest"=$1"#,
            &[&capability],
        )
        .await?;
    if !remaining.is_empty() {
        return Err(Error::Conflict);
    }
    maintenance.finish("COMMIT").await
}

/// acquire the fixture's exact intent instead of claiming other scheduler work
async fn fixture_admission(
    delivery: &Delivery,
    intent: &Uuid,
    fence: &AtomicBool,
) -> Result<Admitted, Error> {
    let tx = delivery.work.begin().await?;
    let rows = tx
        .query(
            r#"UPDATE "NotificationDeliveryIntents"
        SET state='claimed',"claimId"=gen_random_uuid(),"claimExpiresAt"=now()+interval '10 seconds'
        WHERE id=$1 AND state='pending' RETURNING id,"claimId",
          LEAST("expiresAt", "claimExpiresAt") AS deadline"#,
            &[intent],
        )
        .await?;
    let row = rows.first().ok_or(Error::Conflict)?;
    let claim = Claim {
        id: get(row, "id")?,
        key: get(row, "claimId")?,
        wait_until: get(row, "deadline")?
    };
    tx.finish("COMMIT").await?;
    delivery.admit(claim, fence).await?.ok_or(Error::Conflict)
}

/// held device custody must not consume any physical attempt budget
async fn verify_deferred_custody(
    delivery: &Delivery,
    intent: &Uuid,
    device: &Uuid,
    fence: &AtomicBool,
) -> Result<(), Error> {
    let hold = delivery.work.begin().await?;
    hold.query(
        r#"SELECT id FROM "NotificationInstallations" WHERE id=$1 FOR UPDATE"#,
        &[device],
    )
    .await?;
    for _ in 0..=MAX_ATTEMPTS {
        let marker = fixture_admission(delivery, intent, fence).await?;
        if marker.attempts != 1
            || !matches!(delivery.phase_custody(&marker).await, Err(Error::Conflict))
        {
            return Err(Error::Conflict);
        }
        delivery
            .settle_before_send(&marker, Outcome::Deferred)
            .await?;
    }
    hold.finish("ROLLBACK").await
}

/// revalidate an exact normalized rule with canonical Pacific matching
fn current_exact_rule(metadata: &str, id: &str, crossing: &PublicCrossing) -> bool {
    use ferry_application::jobs::{
        alert_metadata_normalization::{AlertMetadataJsonValue, normalize_app_metadata},
        alert_subscription_rules::{
            AlertRuleCurrentTime, AlertRuleMatchInput, AlertSubscriptionChannel,
            has_alert_rule_subscription,
        },
    };
    let Ok(value) = serde_json::from_str(metadata) else {
        return false;
    };
    let AlertMetadataJsonValue::Object(metadata) = metadata_value(value) else {
        return false;
    };
    let Ok(normalized) = normalize_app_metadata(&metadata, &[]) else {
        return false;
    };
    let rule = normalized
        .typed_alert_rules()
        .unwrap_or_default()
        .iter()
        .find(|rule| rule.id == id && rule.start_time == rule.end_time);
    let Some(rule) = rule else { return false };
    let time = [crossing.scheduled_seconds as f64];
    let terminals = [crossing.departure.clone(), crossing.arrival.clone()];
    has_alert_rule_subscription(
        Some(std::slice::from_ref(rule)),
        AlertRuleMatchInput {
            channel: Some(AlertSubscriptionChannel::SailingUpdates),
            current_time: AlertRuleCurrentTime::Omitted,
            departure_terminal_id: Some(&crossing.departure),
            departure_times: Some(&time),
            one_time_only: true,
            terminal_ids: &terminals,
        },
        &mut ScopeClock,
    )
    .unwrap_or(false)
}
