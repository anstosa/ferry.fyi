//! Keep notification authority in bounded installation and trip transactions.

use super::{
    fare_sql::PgDate,
    native_sql::Uuid,
    notification_delivery,
    postgres::{Lease, Pool, ReadinessDatabase},
};
use ferry_application::{
    http::{
        application_auth::AuthorizedUser, application_revocation::subject_authorization_lock_keys,
    },
    persistence::{
        admin_session_revocation_sql::{
            ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, READ_BY_SUBJECT_HASH_FOR_UPDATE, subject_hash_key,
        },
        supporter_management_admission::UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL,
    },
};
use ring::hmac;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{
    Row,
    types::{FromSql, ToSql},
};

const LIMIT: Duration = Duration::from_secs(4);
const ACTION: &str = NOTIFICATION_REGISTRATION_PROOF_TYPE;
const READY: &str =
    r#"id,"expiresAt","tokenRevision","bindingRevision",subject,platform,"providerProject",target,"targetRejectedAt""#;

pub(super) use ferry_application::contract::generated_notifications::NotificationRequestError as Error;
use ferry_application::contract::generated_notifications::{
    NOTIFICATION_ACCOUNT_DEVICE_LIMIT, NOTIFICATION_ACCOUNT_IDLE_MS,
    NOTIFICATION_ANONYMOUS_IDLE_MS, NOTIFICATION_PROOF_LIFETIME_MS,
    NOTIFICATION_REGISTRATION_PROOF_TYPE, NOTIFICATION_TRIP_MAX_LIFETIME_MS,
    NotificationInstallationResponse, NotificationReadyInstallation as Ready, NotificationReadyInstallationStatus,
    NotificationTripResponse as TripReady, NotificationTripResponseStatus, NotificationTripState,
};

pub(super) struct Crossing {
    pub(super) service_date: String,
    pub(super) departure: String,
    pub(super) arrival: String,
    pub(super) vessel: String,
    pub(super) scheduled_seconds: u64,
    pub(super) departed_seconds: u64,
    pub(super) source_millis: u64,
}

pub(super) struct Challenge<'a> {
    pub(super) id: &'a Uuid,
    pub(super) capability_digest: &'a str,
    pub(super) nonce_digest: &'a str,
    pub(super) platform: &'a str,
    pub(super) target: &'a str,
    pub(super) project: &'a str,
    pub(super) expected_installation: Option<&'a Uuid>,
    pub(super) expected: Option<i32>,
}

pub(super) enum ChallengeAdmission {
    Pending,
    Send(SystemTime),
    Refused(Error, SystemTime)
}

pub(super) struct Database {
    pool: Pool,
    subject_key: Option<hmac::Key>,
    project: Option<String>,
}

impl Database {
    /// reuse the existing account authority for installation attachment
    pub(super) fn new(
        database: &ReadinessDatabase,
        secret: Option<&[u8]>,
        project: Option<&str>,
    ) -> Self {
        Self {
            pool: database.pool(4),
            project: project.map(str::to_owned),
            subject_key: secret
                .filter(|secret| !secret.is_empty())
                .map(|secret| hmac::Key::new(hmac::HMAC_SHA256, secret)),
        }
    }

    /// expose only this environment's project to possession confirmation
    pub(super) fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// retire idle notification database connections at shutdown
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// bind all dependent effects to one bounded database transaction
    pub(super) async fn begin(&self) -> Result<Transaction<'_>, Error> {
        let deadline = Instant::now() + LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| Error::Unavailable)?;
        Ok(Transaction {
            owner: self,
            lease,
            deadline,
        })
    }

    /// commit the scoped proof budget and challenge before opening any provider effect
    pub(super) async fn create_challenge(
        &self,
        proof: &Challenge<'_>,
        address: &str,
    ) -> Result<ChallengeAdmission, Error> {
        let tx = self.begin().await?;
        let now = UNIX_EPOCH + Duration::from_millis(millis(SystemTime::now())?);
        let existing = match tx.lock_installation(proof.capability_digest, None).await {
            Ok(row) => Some(row),
            Err(Error::NotFound) => None,
            Err(error) => return Err(error),
        };
        // never send a new proof to any still-quarantined destination
        if tx.target_is_quarantined(proof.project, proof.target).await? {
            return Err(Error::Conflict);
        }
        tx.mutate(r#"DELETE FROM "NotificationRegistrationChallenges"
            WHERE "expiresAt"<=$1 AND ("capabilityDigest"=$2 OR ("providerProject"=$3 AND target=$4))"#,
            &[&now,&proof.capability_digest,&proof.project,&proof.target]).await?;
        let pending = tx.query(r#"SELECT id,"capabilityDigest","providerProject",platform,target,
                 "installationId","expectedTokenRevision","expiresAt","consumedAt",failure
            FROM "NotificationRegistrationChallenges"
            WHERE "capabilityDigest"=$1 OR ("providerProject"=$2 AND target=$3)"#,
            &[&proof.capability_digest,&proof.project,&proof.target]).await?;
        let installation = match (&existing, proof.expected_installation, proof.expected) {
            (Some(row), Some(id), Some(revision))
                if get::<Uuid>(row, "id")?.text() == id.text()
                    && get::<i32>(row, "tokenRevision")? == revision
                    && revision < i32::MAX
                    && get::<String>(row, "platform")? == proof.platform
                    && get::<String>(row, "providerProject")? == proof.project => Some(Some(get::<Uuid>(row, "id")?)),
            (None, None, None) => Some(None),
            _ => None
        };
        // reuse only the exact live rotation or the consumed receipt of the same attempt
        for row in &pending {
            if get::<Uuid>(row, "id")?.text() == proof.id.text()
                && get::<String>(row, "capabilityDigest")? == proof.capability_digest
                && get::<String>(row, "providerProject")? == proof.project
                && get::<String>(row, "platform")? == proof.platform
                && get::<String>(row, "target")? == proof.target
                && get::<Option<Uuid>>(row, "installationId")?.as_ref().map(Uuid::text)
                    == proof.expected_installation.map(Uuid::text)
                && get::<Option<i32>>(row, "expectedTokenRevision")? == proof.expected
            {
                // consumed attempts may reconcile after the token revision has advanced once
                if installation.is_none() && get::<Option<SystemTime>>(row, "consumedAt")?.is_none() {
                    return Err(Error::Conflict);
                }
                let result = match get::<Option<String>>(row, "failure")?.as_deref() {
                    Some("paused") => ChallengeAdmission::Refused(Error::Paused, get(row, "expiresAt")?),
                    Some("unavailable") => ChallengeAdmission::Refused(Error::Unavailable, get(row, "expiresAt")?),
                    None => ChallengeAdmission::Pending,
                    _ => return Err(Error::Unavailable)
                };
                tx.finish("COMMIT").await?;
                return Ok(result);
            }
        }
        let installation = installation.ok_or(Error::Conflict)?;
        // a new attempt must prove a different replacement target
        if let Some(row) = existing.as_ref()
            && get::<String>(row, "target")? == proof.target
        {
            return Err(Error::Conflict);
        }
        // enforce the capability and destination cooldown
        if !pending.is_empty() {
            return Err(Error::RateLimited);
        }
        let key = self.subject_key.as_ref().ok_or(Error::Unavailable)?;
        let label = format!("notification-registration-ip-v1:{address}");
        let ip = format!("v1:{}", hex(hmac::sign(key, label.as_bytes()).as_ref()));
        let window = UNIX_EPOCH + Duration::from_secs(millis(now)? / 60_000 * 60);
        // acquire the shared global window before the address window
        for (kind, principal, limit) in [("account", "global", 60_i32), ("ip", ip.as_str(), 5)] {
            if tx
                .query(
                    UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL,
                    &[&ACTION, &kind, &principal, &window, &limit],
                )
                .await?
                .is_empty()
            {
                return Err(Error::RateLimited);
            }
        }
        let expires = now + Duration::from_millis(NOTIFICATION_PROOF_LIFETIME_MS);
        let inserted = tx
            .mutate(
                r#"INSERT INTO "NotificationRegistrationChallenges"
            (id,"capabilityDigest","nonceDigest",platform,"providerProject","targetKind",target,
             "installationId","expectedTokenRevision","createdAt","updatedAt","expiresAt")
            VALUES ($1,$2,$3,$4,$5,'fcm-token',$6,$7,$8,$9,$9,$10) ON CONFLICT DO NOTHING"#,
                &[
                    proof.id,
                    &proof.capability_digest,
                    &proof.nonce_digest,
                    &proof.platform,
                    &proof.project,
                    &proof.target,
                    &installation,
                    &proof.expected,
                    &now,
                    &expires,
                ],
            )
            .await?;
        // refuse active duplicates without submitting a second setup notification
        if inserted != 1 {
            tx.finish("ROLLBACK").await?;
            return Err(Error::Conflict);
        }
        tx.finish("COMMIT").await?;
        Ok(ChallengeAdmission::Send(expires))
    }

    /// retain the cooldown and exact typed response unless possession already won
    pub(super) async fn record_proof_failure(
        &self,
        proof: &Challenge<'_>,
        error: Error
    ) -> Result<Option<SystemTime>, Error> {
        let tx = self.begin().await?;
        let rows = tx.query(r#"UPDATE "NotificationRegistrationChallenges" SET failure=$5,"updatedAt"=now()
           WHERE id=$1 AND "capabilityDigest"=$2 AND "providerProject"=$3 AND "nonceDigest"=$4
            AND "consumedAt" IS NULL AND "expiresAt">clock_timestamp() AND failure IS NULL
           RETURNING "expiresAt""#, &[proof.id,&proof.capability_digest,&proof.project,&proof.nonce_digest,&error.as_str()]).await?;
        let deadline = rows.first().map(|row| get(row, "expiresAt")).transpose()?;
        tx.finish("COMMIT").await?;
        Ok(deadline)
    }

    /// check the exact pending proof and its current rotation while still within the deadline
    pub(super) async fn hold_current_proof(
        &self,
        id: &Uuid,
        project: &str,
        target: &str,
        nonce_digest: &str,
        expires: SystemTime,
    ) -> Result<Option<ProofGuard<'_>>, Error> {
        let tx = self.begin().await?;
        // lock the capability and any destination owner before the challenge
        tx.query(r#"SELECT i.id FROM "NotificationInstallations" i
            INNER JOIN "NotificationRegistrationChallenges" c ON c."capabilityDigest"=i."capabilityDigest"
              OR (c."providerProject"=i."providerProject" AND c.target=i.target)
            WHERE c.id=$1 ORDER BY i.id FOR SHARE OF i"#, &[id]).await?;
        // a competing capability cannot use a rejected destination as proof transport
        if tx.target_is_quarantined(project, target).await? {
            tx.finish("COMMIT").await?;
            return Ok(None);
        }
        let rows = tx.query(r#"SELECT 1 FROM "NotificationRegistrationChallenges" c
            LEFT JOIN "NotificationInstallations" i ON i.id=c."installationId"
            WHERE c.id=$1 AND c."providerProject"=$2 AND c.target=$3 AND c."nonceDigest"=$4
              AND c."expiresAt"=$5 AND c."expiresAt">clock_timestamp() AND c."consumedAt" IS NULL AND c.failure IS NULL
              AND ((c."installationId" IS NULL AND NOT EXISTS (
                SELECT 1 FROM "NotificationInstallations" v WHERE v."capabilityDigest"=c."capabilityDigest"
                  AND v."providerProject"=c."providerProject" AND v."expiresAt">clock_timestamp()))
                OR (i."tokenRevision"=c."expectedTokenRevision" AND i."capabilityDigest"=c."capabilityDigest"
                  AND i."expiresAt">clock_timestamp())) FOR SHARE OF c"#,
            &[id,&project,&target,&nonce_digest,&expires]).await?;
        // retain both locks until the physical attempt settles
        if rows.is_empty() {
            tx.finish("COMMIT").await?;
            return Ok(None);
        }
        Ok(Some(ProofGuard(tx)))
    }

    /// consume both possession credentials and update only the authorized target
    pub(super) async fn confirm(
        &self,
        id: &Uuid,
        capability: &str,
        nonce_digest: &str,
        project: &str,
    ) -> Result<Ready, Error> {
        let tx = self.begin().await?;
        let proof = tx
            .query(
                r#"SELECT target FROM "NotificationRegistrationChallenges"
            WHERE id=$1 AND "capabilityDigest"=$2 AND "nonceDigest"=$3 AND "providerProject"=$4
              AND "consumedAt" IS NULL AND "expiresAt">clock_timestamp()"#,
                &[id, &capability, &nonce_digest, &project],
            )
            .await?;
        let target: String = get(proof.first().ok_or(Error::NotFound)?, "target")?;
        let scope = r#"SELECT id,subject FROM "NotificationInstallations"
            WHERE "capabilityDigest"=$1 OR ("providerProject"=$2 AND target=$3) ORDER BY id"#;
        let args: &[&(dyn ToSql + Sync)] = &[&capability, &project, &target];
        let before = identities(tx.query(scope, args).await?)?;
        tx.lock_subjects(before.iter().filter_map(|(_, subject)| subject.as_deref()))
            .await?;
        let after = identities(tx.query(&format!("{scope} FOR UPDATE"), args).await?)?;
        // refuse a scope move without acquiring another subject lock out of order
        if before != after {
            return Err(Error::Conflict);
        }
        // a proof already sent cannot displace a subsequently quarantined destination
        if tx.target_is_quarantined(project, &target).await? {
            return Err(Error::Conflict);
        }
        let proof = tx
            .query(
                r#"UPDATE "NotificationRegistrationChallenges"
            SET "consumedAt"=statement_timestamp(),failure=NULL,"updatedAt"=statement_timestamp()
            WHERE id=$1 AND "capabilityDigest"=$2 AND "nonceDigest"=$3 AND "providerProject"=$4
              AND "consumedAt" IS NULL AND "expiresAt">statement_timestamp()
            RETURNING platform,"installationId","expectedTokenRevision""#,
                &[id, &capability, &nonce_digest, &project],
            )
            .await?;
        let proof = proof.first().ok_or(Error::NotFound)?;
        let platform: String = get(proof, "platform")?;
        let old: Option<Uuid> = get(proof, "installationId")?;
        let current = tx.installation(capability, false, false).await?;
        match (&old, current) {
            (Some(old), Some(row))
                if old.text() == get::<Uuid>(&row, "id")?.text()
                    && Some(get::<i32>(&row, "tokenRevision")?)
                        == get(proof, "expectedTokenRevision")?
                    && get::<i32>(&row, "tokenRevision")? < i32::MAX
                    && get::<String>(&row, "target")? != target =>
            {
                ()
            }
            (None, None) => {
                // retire the expired installation before replacing its capability
                tx.mutate(
                    r#"DELETE FROM "NotificationInstallations" WHERE "capabilityDigest"=$1"#,
                    &[&capability],
                )
                .await?;
            }
            _ => return Err(Error::Conflict),
        }
        tx.mutate(
            r#"DELETE FROM "NotificationInstallations"
            WHERE "providerProject"=$1 AND target=$2 AND ($3::uuid IS NULL OR id<>$3)"#,
            &[&project, &target, &old],
        )
        .await?;
        let now = SystemTime::now();
        let row = match old {
            Some(old) => {
                let sql = format!(
                    r#"UPDATE "NotificationInstallations" SET target=$2,
                    "targetRejectedAt"=NULL,
                    "tokenRevision"="tokenRevision"+1,"lastSeenAt"=$3,"updatedAt"=$3,
                    "expiresAt"=$4 WHERE id=$1 RETURNING {READY}"#
                );
                let expires = expiry(
                    now,
                    after
                        .iter()
                        .any(|(id, subject)| id == &old.text() && subject.is_some()),
                );
                let rows = tx.query(&sql, &[&old, &target, &now, &expires]).await?;
                let revision = get(rows.first().ok_or(Error::Conflict)?, "tokenRevision")?;
                notification_delivery::rotate_phase_targets(&tx, &old, revision).await?;
                rows
            }
            None => {
                let sql = format!(
                    r#"INSERT INTO "NotificationInstallations"
                    ("capabilityDigest",platform,"providerProject","targetKind",target,"lastSeenAt","expiresAt")
                    VALUES ($1,$2,$3,'fcm-token',$4,$5,$6)
                    ON CONFLICT DO NOTHING RETURNING {READY}"#
                );
                tx.query(
                    &sql,
                    &[
                        &capability,
                        &platform,
                        &project,
                        &target,
                        &now,
                        &expiry(now, false),
                    ],
                )
                .await?
            }
        };
        let result = ready(row.first().ok_or(Error::Conflict)?)?;
        let generation = Uuid::parse(&result.installation_id).map_err(|_| Error::Unavailable)?;
        tx.mutate(r#"UPDATE "NotificationRegistrationChallenges" SET "confirmedInstallationId"=$2 WHERE id=$1"#,
            &[id, &generation]).await?;
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// let a committed receipt win a race with the initiating http response
    pub(super) async fn confirmed(
        &self,
        challenge: &Challenge<'_>,
    ) -> Result<Option<Ready>, Error> {
        let tx = self.begin().await?;
        let proof = tx
            .query(
                r#"SELECT "confirmedInstallationId" FROM "NotificationRegistrationChallenges"
                WHERE id=$1 AND "capabilityDigest"=$2 AND "providerProject"=$3 AND target=$4
                  AND "consumedAt" IS NOT NULL"#,
                &[
                    challenge.id,
                    &challenge.capability_digest,
                    &challenge.project,
                    &challenge.target,
                ],
            )
            .await?;
        let result = match proof.first() {
            Some(proof) => {
                let generation = get::<Option<Uuid>>(proof, "confirmedInstallationId")?.ok_or(Error::Conflict)?;
                let row = match tx.lock_installation(challenge.capability_digest, None).await {
                    Err(Error::NotFound) => return Err(Error::Conflict),
                    result => result?
                };
                let token_revision = challenge.expected.unwrap_or_default().checked_add(1).ok_or(Error::Conflict)?;
                // a consumed attempt cannot reconcile to another device or token revision
                if get::<Uuid>(&row, "id")?.text() != generation.text()
                    || get::<i32>(&row, "tokenRevision")? != token_revision
                    || get::<String>(&row, "providerProject")? != challenge.project
                    || get::<String>(&row, "target")? != challenge.target
                    || get::<Option<SystemTime>>(&row, "targetRejectedAt")?.is_some()
                {
                    return Err(Error::Conflict);
                }
                Some(ready(&row)?)
            }
            None => None,
        };
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// return the status of the caller's live capability only
    pub(super) async fn get(&self, capability: &str) -> Result<NotificationInstallationResponse, Error> {
        let tx = self.begin().await?;
        let result = match tx.installation(capability, false, false).await? {
            Some(row) => installation_status(&row)?,
            None => NotificationInstallationResponse::Unregistered
        };
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// renew or revoke a destination using its exact token revision
    pub(super) async fn set_target(
        &self,
        capability: &str,
        generation: &Uuid,
        expected: i32,
        target: Option<&str>,
    ) -> Result<Option<Ready>, Error> {
        let tx = self.begin().await?;
        let row = match tx
            .lock_installation_scope(capability, None, target.is_none())
            .await
        {
            Ok(row) => row,
            Err(Error::NotFound) if target.is_none() => {
                tx.finish("COMMIT").await?;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let id: Uuid = get(&row, "id")?;
        // a stale client cannot renew or revoke another generation or revision
        if id.text() != generation.text() || expected != get::<i32>(&row, "tokenRevision")? {
            return Err(Error::Conflict);
        }
        let result = match target {
            Some(target) => {
                // a quarantined revision cannot extend idle custody
                if get::<Option<SystemTime>>(&row, "targetRejectedAt")?.is_some() {
                    return Err(Error::NotFound);
                }
                // a different target needs an independent proof
                if get::<String>(&row, "target")? != target {
                    return Err(Error::Conflict);
                }
                Some(
                    tx.renew_installation(&id, get::<Option<String>>(&row, "subject")?.is_some())
                        .await?,
                )
            }
            None => {
                tx.mutate(
                    r#"DELETE FROM "NotificationInstallations" WHERE id=$1"#,
                    &[&id],
                )
                .await?;
                None
            }
        };
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// attach one currently authorized subject or detach the expected binding
    pub(super) async fn change_binding(
        &self,
        capability: &str,
        generation: &Uuid,
        expected: i32,
        user: Option<&AuthorizedUser<'_>>,
    ) -> Result<Option<Ready>, Error> {
        let tx = self.begin().await?;
        let row = match tx
            .lock_installation_scope(
                capability,
                user.map(AuthorizedUser::subject),
                user.is_none(),
            )
            .await
        {
            Ok(row) => row,
            Err(Error::NotFound) if user.is_none() => {
                tx.finish("COMMIT").await?;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let old: Option<String> = get(&row, "subject")?;
        let id: Uuid = get(&row, "id")?;
        let revision: i32 = get(&row, "bindingRevision")?;
        // account operations cannot cross an installation replacement
        if id.text() != generation.text() {
            return Err(Error::Conflict);
        }
        // a later unbound revision proves a prior empty-binding fence already settled
        if user.is_none() && old.is_none() && revision > expected {
            tx.finish("COMMIT").await?;
            return Ok(None);
        }
        // account mutations use binding generation independent of target rotation
        if expected != revision {
            return Err(Error::Conflict);
        }
        // revision increments cannot wrap the supported token domain
        if expected == i32::MAX && (user.is_none() || old.as_deref() != user.map(AuthorizedUser::subject)) {
            return Err(Error::Conflict);
        }
        let result = match user {
            Some(user) => {
                // only a ready destination may be newly attached or renewed
                if get::<Option<SystemTime>>(&row, "targetRejectedAt")?.is_some() {
                    return Err(Error::NotFound);
                }
                tx.check_watermark(user).await?;
                // require a committed detach before switching accounts
                if let Some(old) = &old {
                    return if old == user.subject() {
                        let result = tx.renew_installation(&id, true).await?;
                        tx.finish("COMMIT").await?;
                        Ok(Some(result))
                    } else {
                        Err(Error::Conflict)
                    };
                }
                let count = tx
                    .query(
                        r#"SELECT count(*) AS count FROM "NotificationInstallations"
                    WHERE subject=$1 AND "expiresAt">clock_timestamp() AND "providerProject"=$2"#,
                        &[&user.subject(), &self.project],
                    )
                    .await?;
                // the subject lock serializes every account attachment against this cap
                if get::<i64>(&count[0], "count")? >= NOTIFICATION_ACCOUNT_DEVICE_LIMIT as i64 {
                    return Err(Error::DeviceLimit);
                }
                tx.mutate(
                    r#"INSERT INTO "UserSettings"
                    (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
                    VALUES ($1,'{}'::jsonb,'[]'::jsonb,now(),now()) ON CONFLICT DO NOTHING"#,
                    &[&user.subject()],
                )
                .await?;
                let sql = format!(
                    r#"UPDATE "NotificationInstallations" SET subject=$2,
                    "bindingRevision"="bindingRevision"+1,"lastSeenAt"=$3,
                    "expiresAt"=$4,"updatedAt"=$3
                    WHERE id=$1 RETURNING {READY}"#
                );
                let now = SystemTime::now();
                Some(ready(
                    tx.query(&sql, &[&id, &user.subject(), &now, &expiry(now, true)])
                        .await?
                        .first()
                        .ok_or(Error::NotFound)?,
                )?)
            }
            None => {
                // fence a delayed initial bind and preserve any separate automatic trip
                tx.mutate(
                    DETACH_DEVICE_SQL,
                    &[&id, &(NOTIFICATION_ANONYMOUS_IDLE_MS as f64)]
                ).await?;
                None
            }
        };
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// persist one live crossing without capturing rider location
    pub(super) async fn start_trip(
        &self,
        capability: &str,
        generation: &Uuid,
        crossing: &Crossing,
    ) -> Result<TripReady, Error> {
        let tx = self.begin().await?;
        let row = tx.lock_installation(capability, None).await?;
        let device: Uuid = get(&row, "id")?;
        // a delayed detector cannot enroll a replacement device under the same capability
        if device.text() != generation.text() {
            return Err(Error::Conflict);
        }
        // keep an existing trip stoppable without enrolling or extending a rejected target
        if get::<Option<SystemTime>>(&row, "targetRejectedAt")?.is_some() {
            return Err(Error::NotFound);
        }
        let departed = UNIX_EPOCH + Duration::from_secs(crossing.departed_seconds);
        let revision = get(&row, "tokenRevision")?;
        let expires = departed + Duration::from_millis(NOTIFICATION_TRIP_MAX_LIFETIME_MS);
        let observed = UNIX_EPOCH + Duration::from_millis(crossing.source_millis);
        // reject a status that aged out while waiting for the installation
        if SystemTime::now()
            .duration_since(observed)
            .unwrap_or_default()
            > Duration::from_secs(180)
            || expires <= SystemTime::now()
            || observed < departed
            || observed >= expires
        {
            return Err(Error::TripUnavailable);
        }
        let key = format!(
            "{}:{}:{}:{}",
            crossing.service_date, crossing.departure, crossing.arrival, crossing.scheduled_seconds
        );
        // the actor sample may have been superseded while waiting for device custody
        let source = tx.query(r#"SELECT EXISTS (
          SELECT 1 FROM "NotificationTripSourceEvidence" e WHERE e."expiresAt">clock_timestamp()
            AND ((e.kind='cancelled' AND e.key=$1) OR
                 (e.kind='newer' AND e.key=$2 AND e."sourceAt">$3))) AS superseded"#,
            &[&key,&crossing.vessel,&departed]).await?;
        if get::<bool>(source.first().ok_or(Error::Unavailable)?, "superseded")? {
            return Err(Error::TripUnavailable);
        }
        tx.renew_installation(&device, get::<Option<String>>(&row, "subject")?.is_some())
            .await?;
        let existing = tx
            .query(
                r#"SELECT id,"expiresAt","crossingKey","departedAt",state,"vesselId"
            FROM "NotificationCurrentTrips" WHERE "installationId"=$1
              AND (state='active' OR ("crossingKey"=$2 AND "departedAt"=$3 AND state='arrived'))
              ORDER BY id FOR UPDATE"#,
                &[&device, &key, &departed],
            )
            .await?;
        // keep repeat enrollment tied to the original trip and expiry
        for row in &existing {
            let previous: SystemTime = get(row, "departedAt")?;
            // completed crossing evidence must never reopen delivery
            if get::<String>(row, "state")? == NotificationTripState::Arrived.as_str() {
                return Err(Error::TripUnavailable);
            }
            if get::<SystemTime>(row, "expiresAt")? <= SystemTime::now() {
                continue;
            }
            if get::<String>(row, "crossingKey")? == key
                && previous == departed
                && get::<String>(row, "vesselId")? == crossing.vessel
            {
                let trip: Uuid = get(row, "id")?;
                tx.mutate(
                    r#"UPDATE "NotificationCurrentTrips"
                    SET "lastUnderwaySourceAt"=GREATEST("lastUnderwaySourceAt",$2),"updatedAt"=now()
                    WHERE id=$1"#,
                    &[&trip, &observed],
                )
                .await?;
                let result = trip_ready(row)?;
                tx.finish("COMMIT").await?;
                return Ok(result);
            }
            // delayed evidence cannot replace a newer trip
            if previous >= departed {
                return Err(Error::TripUnavailable);
            }
            // hold a qualified old arrival even if expansion has not seen this device
            notification_delivery::preserve_staged_arrival(
                &tx, &device, revision, &get(row, "id")?, &get::<String>(row, "crossingKey")?
            ).await?;
        }
        tx.mutate(
            r#"DELETE FROM "NotificationCurrentTrips"
            WHERE "installationId"=$1 AND state='active'"#,
            &[&device],
        )
        .await?;
        let date = PgDate::parse(&crossing.service_date).map_err(|_| Error::TripUnavailable)?;
        let scheduled = UNIX_EPOCH + Duration::from_secs(crossing.scheduled_seconds);
        let rows = tx.query(r#"INSERT INTO "NotificationCurrentTrips"
            ("installationId","crossingKey","serviceDate","scheduledDepartureAt","vesselId",
             "departureTerminalId","arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id,"expiresAt""#,
            &[&device,&key,&date,&scheduled,&crossing.vessel,&crossing.departure,
              &crossing.arrival,&departed,&observed,&expires]).await?;
        let result = trip_ready(rows.first().ok_or(Error::Unavailable)?)?;
        tx.finish("COMMIT").await?;
        Ok(result)
    }

    /// remove only the specific temporary trip identified by its owning device
    pub(super) async fn stop_trip(&self, capability: &str, trip: &Uuid) -> Result<(), Error> {
        let tx = self.begin().await?;
        let row = match tx.lock_installation_scope(capability, None, true).await {
            Ok(row) => row,
            Err(Error::NotFound) => return tx.finish("COMMIT").await,
            Err(error) => return Err(error),
        };
        let device: Uuid = get(&row, "id")?;
        tx.mutate(
            r#"DELETE FROM "NotificationCurrentTrips" WHERE id=$1 AND "installationId"=$2"#,
            &[trip, &device],
        )
        .await?;
        tx.finish("COMMIT").await
    }
}

/// apply the configured anonymous or account idle lifetime
fn expiry(now: SystemTime, bound: bool) -> SystemTime {
    let lifetime = if bound {
        NOTIFICATION_ACCOUNT_IDLE_MS
    } else {
        NOTIFICATION_ANONYMOUS_IDLE_MS
    };
    now + Duration::from_millis(lifetime)
}

const DETACH_DEVICE_SQL: &str = r#"WITH detached AS (
    UPDATE "NotificationInstallations" SET subject=NULL,"bindingRevision"="bindingRevision"+1,
      "expiresAt"=LEAST("expiresAt","lastSeenAt"+($2::double precision * INTERVAL '1 millisecond')),
      "updatedAt"=statement_timestamp() WHERE id=$1 RETURNING id
)
DELETE FROM "NotificationDeliveryOrigins" o USING "NotificationDeliveryIntents" n, detached d
 WHERE o."intentId"=n.id AND n."installationId"=d.id"#;

pub(super) const REVOKE_SUBJECT_SQL: &str = r#"WITH locked AS (
    SELECT id FROM "NotificationInstallations" WHERE subject=$1 ORDER BY id FOR UPDATE
), detached AS (
    UPDATE "NotificationInstallations" i SET subject=NULL,"bindingRevision"=i."bindingRevision"+1,
      "expiresAt"=LEAST(i."expiresAt",i."lastSeenAt"+($2::double precision * INTERVAL '1 millisecond')),
      "updatedAt"=statement_timestamp() FROM locked l WHERE i.id=l.id RETURNING i.id
)
DELETE FROM "NotificationDeliveryOrigins" o USING "NotificationDeliveryIntents" n, detached d
 WHERE o."intentId"=n.id AND n."installationId"=d.id"#;

// hold current proof authority only for one physical provider attempt
pub(super) struct ProofGuard<'a>(Transaction<'a>);

impl ProofGuard<'_> {
    /// release the proof locks before any pause or retry
    pub(super) async fn release(mut self) {
        self.0.deadline = Instant::now() + LIMIT;
        let _ = self.0.finish("COMMIT").await;
    }
}

pub(super) struct Transaction<'a> {
    owner: &'a Database,
    lease: Lease,
    deadline: Instant,
}

impl Transaction<'_> {
    /// detect a live quarantined destination independently of the requesting capability
    async fn target_is_quarantined(&self, project: &str, target: &str) -> Result<bool, Error> {
        let rows = self.query(r#"SELECT 1 FROM "NotificationInstallations"
            WHERE "providerProject"=$1 AND target=$2
              AND "targetRejectedAt" IS NOT NULL AND "expiresAt">clock_timestamp()"#,
            &[&project, &target]).await?;
        Ok(!rows.is_empty())
    }

    /// keep all queries on the retained connection and deadline
    pub(super) async fn query(&self, sql: &str, args: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Error> {
        self.lease
            .bounded(self.deadline, self.lease.client().query(sql, args))
            .await
            .map_err(|_| Error::Unavailable)
    }

    /// renew a ready installation without changing either device revision
    async fn renew_installation(&self, id: &Uuid, bound: bool) -> Result<Ready, Error> {
        let now = SystemTime::now();
        let sql = format!(
            r#"UPDATE "NotificationInstallations"
            SET "expiresAt"=$3,"lastSeenAt"=$2,"updatedAt"=$2 WHERE id=$1 RETURNING {READY}"#
        );
        let rows = self.query(&sql, &[id, &now, &expiry(now, bound)]).await?;
        ready(rows.first().ok_or(Error::NotFound)?)
    }

    /// keep all mutations on the retained connection and deadline
    pub(super) async fn mutate(&self, sql: &str, args: &[&(dyn ToSql + Sync)]) -> Result<u64, Error> {
        self.lease
            .bounded(self.deadline, self.lease.client().execute(sql, args))
            .await
            .map_err(|_| Error::Unavailable)
    }

    /// recycle only after the database confirms the transaction terminal
    pub(super) async fn finish(self, command: &'static str) -> Result<(), Error> {
        self.lease
            .bounded(self.deadline, self.lease.client().batch_execute(command))
            .await
            .map_err(|_| Error::Unavailable)?;
        self.owner.pool.release(self.lease);
        Ok(())
    }

    /// read the one indexed installation scoped to the capability digest
    async fn installation(
        &self,
        capability: &str,
        lock: bool,
        expired: bool,
    ) -> Result<Option<Row>, Error> {
        let suffix = if lock { " FOR UPDATE" } else { "" };
        let freshness = if expired {
            ""
        } else {
            r#" AND "expiresAt">clock_timestamp() AND "providerProject"=$2"#
        };
        let args: &[&(dyn ToSql + Sync)] = if expired {
            &[&capability]
        } else {
            &[&capability, &self.owner.project]
        };
        Ok(self
            .query(
                &format!(
                    r#"SELECT {READY} FROM "NotificationInstallations"
            WHERE "capabilityDigest"=$1{freshness}{suffix}"#
                ),
                args,
            )
            .await?
            .pop())
    }

    /// acquire account advisory locks before taking the exact installation row
    async fn lock_installation(
        &self,
        capability: &str,
        new_subject: Option<&str>,
    ) -> Result<Row, Error> {
        self.lock_installation_scope(capability, new_subject, false)
            .await
    }

    /// recheck the capability against account custody after acquiring device authority
    async fn lock_installation_scope(
        &self,
        capability: &str,
        new_subject: Option<&str>,
        expired: bool,
    ) -> Result<Row, Error> {
        let observed = self
            .installation(capability, false, expired)
            .await?
            .ok_or(Error::NotFound)?;
        let subject: Option<String> = get(&observed, "subject")?;
        self.lock_subjects(subject.as_deref().into_iter().chain(new_subject))
            .await?;
        let locked = self
            .installation(capability, true, expired)
            .await?
            .ok_or(Error::NotFound)?;
        // refuse ownership changes between the optimistic read and locked read
        if subject != get::<Option<String>>(&locked, "subject")?
            || get::<Uuid>(&observed, "id")?.text() != get::<Uuid>(&locked, "id")?.text()
        {
            return Err(Error::Conflict);
        }
        Ok(locked)
    }

    /// acquire distinct advisory keys in a deterministic order
    pub(super) async fn lock_subjects<'a>(
        &self,
        subjects: impl Iterator<Item = &'a str>,
    ) -> Result<(), Error> {
        let mut subjects = subjects.collect::<Vec<_>>();
        subjects.sort_unstable();
        subjects.dedup();
        // share the same bytewise subject order with the node backend
        for subject in subjects {
            let digest = self.subject_digest(subject)?;
            let (first, second) = subject_authorization_lock_keys(&digest);
            self.query(ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, &[&first, &second])
                .await?;
        }
        Ok(())
    }

    /// defer contention without blocking other eligible delivery work
    pub(super) async fn try_lock_subject(&self, subject: &str) -> Result<bool, Error> {
        let digest = self.subject_digest(subject)?;
        let (first, second) = subject_authorization_lock_keys(&digest);
        let rows = self.query("SELECT pg_try_advisory_xact_lock($1,$2) AS locked", &[&first, &second]).await?;
        get(rows.first().ok_or(Error::Unavailable)?, "locked")
    }

    /// reserve a distinct bounded settlement clock after transport returns
    pub(super) fn renew_deadline(&mut self) {
        self.deadline = Instant::now() + LIMIT;
    }

    /// derive the existing keyed subject watermark identity
    fn subject_digest(&self, subject: &str) -> Result<[u8; 32], Error> {
        let key = self.owner.subject_key.as_ref().ok_or(Error::Unavailable)?;
        hmac::sign(key, subject.as_bytes())
            .as_ref()
            .try_into()
            .map_err(|_| Error::Unavailable)
    }

    /// reject a token revoked while waiting for the subject lock
    async fn check_watermark(&self, user: &AuthorizedUser<'_>) -> Result<(), Error> {
        let digest = self.subject_digest(user.subject())?;
        let key = subject_hash_key(&digest);
        let key = std::str::from_utf8(&key).map_err(|_| Error::Unavailable)?;
        let rows = self.query(READ_BY_SUBJECT_HASH_FOR_UPDATE, &[&key]).await?;
        // compare the inclusive cutoff only while the watermark remains active
        if let Some(row) = rows.first() {
            let expiry: SystemTime = row.try_get(0).map_err(|_| Error::Unavailable)?;
            let revoked: SystemTime = row.try_get(1).map_err(|_| Error::Unavailable)?;
            if expiry > SystemTime::now()
                && user.issued_at_seconds() * 1000.0 <= millis(revoked)? as f64
            {
                return Err(Error::Unauthorized);
            }
        }
        Ok(())
    }
}

/// capture exact installation identities to validate optimistic ownership
fn identities(rows: Vec<Row>) -> Result<Vec<(String, Option<String>)>, Error> {
    rows.iter()
        .map(|row| Ok((get::<Uuid>(row, "id")?.text(), get(row, "subject")?)))
        .collect()
}

/// project readiness without provider destination or account identity
fn ready(row: &Row) -> Result<Ready, Error> {
    Ok(Ready {
        installation_id: get::<Uuid>(row, "id")?.text(),
        expires_at_ms: millis(get(row, "expiresAt")?)?,
        token_revision: get(row, "tokenRevision")?,
        binding_revision: get(row, "bindingRevision")?,
        account_bound: get::<Option<String>>(row, "subject")?.is_some(),
        status: NotificationReadyInstallationStatus::Ready,
    })
}

/// distinguish quarantined destination readiness from retained capability ownership
fn installation_status(row: &Row) -> Result<NotificationInstallationResponse, Error> {
    let installation = ready(row)?;
    // report the same retained generation for a new target proof
    if get::<Option<SystemTime>>(row, "targetRejectedAt")?.is_some() {
        return Ok(NotificationInstallationResponse::TargetRejected {
            installation_id: installation.installation_id,
            expires_at_ms: installation.expires_at_ms,
            token_revision: installation.token_revision,
            binding_revision: installation.binding_revision,
            account_bound: installation.account_bound
        });
    }
    Ok(NotificationInstallationResponse::Ready(installation))
}

/// project only the temporary trip handle and its deadline
fn trip_ready(row: &Row) -> Result<TripReady, Error> {
    Ok(TripReady {
        trip_id: get::<Uuid>(row, "id")?.text(),
        expires_at_ms: millis(get(row, "expiresAt")?)?,
        status: NotificationTripResponseStatus::Active,
    })
}

/// redact any database projection failure
pub(super) fn get<T: for<'a> FromSql<'a>>(row: &Row, name: &str) -> Result<T, Error> {
    row.try_get(name).map_err(|_| Error::Unavailable)
}

/// convert a bounded timestamp into browser epoch milliseconds
pub(super) fn millis(time: SystemTime) -> Result<u64, Error> {
    u64::try_from(
        time.duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Unavailable)?
            .as_millis(),
    )
    .map_err(|_| Error::Unavailable)
}

/// persist only a digest of the installation capability or proof nonce
pub(super) fn digest(value: &str) -> String {
    hex(&Sha256::digest(value.as_bytes()))
}

/// encode a fixed binary digest for the text index
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    // each input byte has one lowercase encoding
    for byte in bytes {
        write!(&mut result, "{byte:02x}").expect("write to string");
    }
    result
}
