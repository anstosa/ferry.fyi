//! Durable authenticated Wave2Go receipt intake and background processing.

use super::{
    Reply,
    feature_auth::FeatureAuth,
    postgres::{Lease, Pool, ReadinessDatabase},
    ticket_pdf::{Failure, MAX_CODES, MAX_PAGES, Parser, collect},
    ticket_pdf_store,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use hyper::{Request, StatusCode, body::Incoming, header};
use ring::hmac;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, io,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
    time::{Instant, timeout, timeout_at},
};
use tokio_postgres::{Row, types::ToSql};

pub(super) const PATH: &str = "/api/integrations/ticket-email";
pub(super) const ERASE_PATH: &str = "/api/integrations/ticket-email/erase";
pub(super) const ENABLE_PATH: &str = "/api/user/tickets/email/enable";
pub(super) const DEV_ERASE_PATH: &str = "/api/user/tickets/email/erase";
pub(super) const RECONCILE_PATH: &str = "/api/admin/ticket-email/resolve";
const MAILBOX: &str = "tickets@ferry.fyi";
const WAVE2GO: &str = "wave2go@wsdot.wa.gov";
const MAX_MAIL: usize = 20 * 1024 * 1024;
const MAX_CLASSIFIER_OUTPUT: usize = (MAX_MAIL * 4 / 3) + 65_536;
// reserve one unresolved provider lookup per bounded polling interval
const NEXT_STATUS_SQL: &str = r#"
            WITH candidate AS (
                SELECT d.sequence FROM ticket_email_deliveries d
                JOIN ticket_email_inbox i ON i.sequence=d.sequence
                JOIN ticket_email_mailboxes m ON m.key=i.mailbox
                WHERE d.attempt IS NOT NULL AND d.next_at<=clock_timestamp()
                  AND d.state IN ('accepted','unknown','send_started')
                  AND NOT m.suppressed AND m.address IS NOT NULL AND i.generation=m.generation
                ORDER BY d.next_at,d.sequence LIMIT 1 FOR UPDATE OF d SKIP LOCKED
            )
            UPDATE ticket_email_deliveries d SET next_at=clock_timestamp()+interval '1 minute'
            FROM candidate c,ticket_email_inbox i,ticket_email_mailboxes m
            WHERE d.sequence=c.sequence AND i.sequence=d.sequence AND m.key=i.mailbox
              AND NOT m.suppressed AND m.address IS NOT NULL AND i.generation=m.generation
            RETURNING d.sequence,d.attempt,d.provider_id,m.address
        "#;
const SQL_TIME: Duration = Duration::from_secs(4);
const RECEIVE_TIME: Duration = Duration::from_secs(12);
const CLASSIFIER_TIME: Duration = Duration::from_secs(5);

struct MailDecoded {
    codes: Vec<String>,
    partial: bool,
}

/// Keep only codes the protected receipt import can append to a wallet.
fn importable(code: &str) -> bool {
    (12..=64).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_digit())
}

/// Project a decoded wallet reference to the plain number a receipt import may append.
fn import_code(saved: &str) -> Option<&str> {
    // wave2go prints ticket numbers as qr codes; their bare digits are the same ticket
    let code = saved.strip_prefix("qr:").unwrap_or(saved);
    importable(code).then_some(code)
}

#[derive(Deserialize)]
struct Classified {
    kind: Kind,
    author: String,
    mailbox: String,
    semantic: String,
    order: String,
    auth: Authentication,
    pdfs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Direct,
    Forwarded,
}

#[derive(Deserialize)]
struct Authentication {
    version: u16,
    authserv_id: String,
    aligned_from_domain: String,
    dmarc: String,
}

/// Keep the deployment, long-lived development and disposable scopes separate.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Profile {
    Production { scheduler: bool },
    Development,
    Fixture,
    Disabled,
}

impl Profile {
    /// Require sole scheduler custody in deployed and long-lived development modes.
    fn allows(
        self,
        receive: bool,
        process: bool,
        send: bool,
        worker: bool,
        qualified: bool,
    ) -> bool {
        match self {
            Self::Production { scheduler } => {
                (!worker || (scheduler && qualified)) && (!(receive || process || send) || worker)
            }
            Self::Development => worker && !send,
            Self::Fixture => !send && (!process || worker),
            Self::Disabled => false,
        }
    }
}

pub(super) struct Runtime {
    pool: Pool,
    render_pool: Pool,
    render_slot: Semaphore,
    render_paused: bool,
    receive: bool,
    process: bool,
    send: bool,
    worker: bool,
    last_claim: AtomicU64,
    last_bootstrap: AtomicU64,
    last_retention: AtomicU64,
    secret: Option<hmac::Key>,
    replay: hmac::Key,
    classifier: Option<PathBuf>,
    parser: Option<Parser>,
    profile: Profile,
    development_owner: std::sync::OnceLock<super::live_scheduler::MailAdmission>,
    outbound: Option<super::ticket_email_forwardemail::Provider>,
    collectors: Semaphore,
    claim_spacing: Duration,
}

impl Runtime {
    /// configure only explicit qualified runtime capabilities
    pub(super) async fn configure(
        database: Option<&ReadinessDatabase>,
        profile: Profile,
        parser: Option<Parser>,
    ) -> io::Result<Option<Arc<Self>>> {
        let receive = flag("TICKET_EMAIL_RECEIVE_ENABLED")?;
        let process = flag("TICKET_EMAIL_PROCESS_ENABLED")?;
        let render_paused = flag("TICKET_EMAIL_RENDER_PAUSED")?;
        let send = flag("TICKET_EMAIL_SEND_ENABLED")?;
        let worker = flag("TICKET_EMAIL_SCHEDULER_ACK")?;
        let deployed = matches!(profile, Profile::Production { .. });
        // skip every credential and effect when disabled
        if !(receive
            || process
            || send
            || worker
            || (deployed && env::var_os("TICKET_EMAIL_REPLAY_SECRET").is_some()))
        {
            return Ok(None);
        }
        let invalid = || io::Error::other("invalid ticket email configuration");
        let db = database.ok_or_else(invalid)?;
        let qualified = deployed && worker && flag("TICKET_EMAIL_QUALIFIED")?;
        // never turn a development flag into live forwarding or disposable identity
        if !profile.allows(receive, process, send, worker, qualified)
            || (profile == Profile::Development
                && env::var_os("TICKET_EMAIL_FORWARD_EMAIL_PASSWORD").is_some())
        {
            return Err(invalid());
        }
        match profile {
            Profile::Development => db.verify_development_database().await?,
            Profile::Fixture => db.verify_fixture().await?,
            _ => {}
        }
        let replay = secret("TICKET_EMAIL_REPLAY_SECRET")?;
        let secret = receive
            .then(|| secret("TICKET_EMAIL_INGRESS_SECRET"))
            .transpose()?;
        // only use an installed absolute executable and a fixed provider origin
        let classifier = (receive || (process && !render_paused))
            .then(|| {
                env::var_os("TICKET_EMAIL_CLASSIFIER")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute() && path.is_file())
                    .ok_or_else(invalid)
            })
            .transpose()?;
        let parser = (process && !render_paused)
            .then(|| parser.ok_or_else(invalid))
            .transpose()?;
        let outbound = (deployed
            && worker
            && (send || env::var_os("TICKET_EMAIL_FORWARD_EMAIL_PASSWORD").is_some()))
        .then(super::ticket_email_forwardemail::Provider::configure)
        .transpose()?;
        let claims_per_minute = env::var("TICKET_EMAIL_CLAIMS_PER_MINUTE")
            .unwrap_or_else(|_| "6".to_owned())
            .parse::<u32>()
            .ok()
            .filter(|value| (1..=30).contains(value))
            .ok_or_else(invalid)?;
        Ok(Some(Arc::new(Self {
            pool: db.pool(4),
            render_pool: db.pool(1),
            render_slot: Semaphore::new(1),
            render_paused,
            receive,
            process,
            send,
            worker,
            last_claim: AtomicU64::new(0),
            last_bootstrap: AtomicU64::new(0),
            last_retention: AtomicU64::new(0),
            secret,
            replay,
            classifier,
            parser,
            profile,
            development_owner: std::sync::OnceLock::new(),
            outbound,
            collectors: Semaphore::new(2),
            // reserve the old provider-call ceiling for two full uniqueness observations
            claim_spacing: claim_period(claims_per_minute),
        })))
    }

    /// Attach exactly one local scheduler's read-only owner status.
    pub(super) fn install_development_owner(
        &self,
        owner: super::live_scheduler::MailAdmission,
    ) -> bool {
        self.development_worker() && self.development_owner.set(owner).is_ok()
    }

    /// Use only the observed dev scheduler generation while admitting local custody.
    fn local_admission_open(&self) -> bool {
        self.profile != Profile::Development
            || self
                .development_owner
                .get()
                .is_some_and(|owner| owner.ready())
    }

    /// Observe physical development custody independently of new-mail admission flags.
    pub(super) fn custody_ready(&self) -> bool {
        self.development_worker() && self.local_admission_open()
    }

    /// authenticate and bound one raw SMTP service request before reading any body
    pub(super) async fn receive(&self, request: &Request<()>, body: Incoming) -> Reply {
        // no disabled acknowledgement or arbitrary public send endpoint
        if !self.receive || !self.local_admission_open() {
            return reply(StatusCode::SERVICE_UNAVAILABLE);
        }
        let Some(key) = self.secret.as_ref() else {
            return reply(StatusCode::SERVICE_UNAVAILABLE);
        };
        let headers = request.headers();
        let token = single(headers, "x-ferry-ticket-email-secret");
        // authenticate with the dedicated Worker secret rather than user credentials
        if headers.contains_key(header::ORIGIN)
            || headers.contains_key(header::AUTHORIZATION)
            || !token.is_some_and(|value| {
                hmac::verify(
                    key,
                    b"ticket-email-ingress",
                    hmac::sign(
                        &hmac::Key::new(hmac::HMAC_SHA256, value.as_bytes()),
                        b"ticket-email-ingress",
                    )
                    .as_ref(),
                )
                .is_ok()
            })
        {
            return reply(StatusCode::UNAUTHORIZED);
        }
        // validate exact service headers and identity encoding
        if single(headers, "x-ferry-ticket-email-version") != Some("1")
            || single(headers, "x-ferry-ticket-email-to") != Some(MAILBOX)
            || !single(headers, "x-ferry-ticket-email-from").is_some_and(valid_address)
            || single(headers, "content-type") != Some("message/rfc822")
            || (headers.contains_key(header::CONTENT_ENCODING)
                && single(headers, "content-encoding") != Some("identity"))
        {
            return reply(StatusCode::UNPROCESSABLE_ENTITY);
        }
        let declared =
            single(headers, "content-length").and_then(|value| value.parse::<usize>().ok());
        // disallow zero and mismatched duplicate framing
        if headers.contains_key(header::CONTENT_LENGTH) && declared.is_none() {
            return reply(StatusCode::BAD_REQUEST);
        }
        let limit = declared.unwrap_or(MAX_MAIL);
        // reject sizes before reading or reserving
        if !(1..=MAX_MAIL).contains(&limit) {
            return reply(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let Ok(_permit) = self.collectors.try_acquire() else {
            return reply(StatusCode::SERVICE_UNAVAILABLE);
        };
        let Ok(Some(reservation)) = self.reserve(limit).await else {
            return reply(StatusCode::SERVICE_UNAVAILABLE);
        };
        let outcome = self
            .receive_reserved(reservation, limit, declared, body)
            .await;
        // a dropped handler also recovers through the database reservation deadline
        let _ = self
            .execute(
                "DELETE FROM ticket_email_reservations WHERE sequence=$1",
                &[&reservation],
            )
            .await;
        reply(outcome)
    }

    /// settle admission independently of provider lookup or PDF parsing
    async fn receive_reserved(
        &self,
        reservation: i64,
        limit: usize,
        declared: Option<usize>,
        body: Incoming,
    ) -> StatusCode {
        let deadline = Instant::now() + RECEIVE_TIME;
        let raw = match collect(body, limit, deadline).await {
            Ok(raw) if !raw.is_empty() && declared.is_none_or(|size| size == raw.len()) => raw,
            Ok(_) | Err(Failure::Invalid) => return StatusCode::PAYLOAD_TOO_LARGE,
            Err(Failure::Temporary) => return StatusCode::SERVICE_UNAVAILABLE,
        };
        let meta = match self.classify(&raw, true).await {
            Ok(meta) => meta,
            Err(Failure::Invalid) => return StatusCode::UNPROCESSABLE_ENTITY,
            Err(Failure::Temporary) => return StatusCode::SERVICE_UNAVAILABLE,
        };
        // reject a buffered upload if the development owner has since stopped
        if !self.local_admission_open() {
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        let mailbox = self.mailbox_key(&meta.mailbox);
        let semantic = self.semantic_key(&mailbox, &meta.semantic);
        let direct = matches!(meta.kind, Kind::Direct);
        match self
            .accept(
                reservation,
                &mailbox,
                &semantic,
                &meta.mailbox,
                &raw,
                direct,
            )
            .await
        {
            Ok(true) => StatusCode::ACCEPTED,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    /// apply one scoped erase capability without accepting a mailbox input
    pub(super) async fn erase(&self, request: &Request<()>, body: Incoming) -> Reply {
        // a compact browser confirmation is explicitly separate from raw ingestion
        if single(request.headers(), "content-type") != Some("application/x-www-form-urlencoded") {
            return reply(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let Ok(bytes) = collect(body, 128, Instant::now() + Duration::from_secs(2)).await else {
            return reply(StatusCode::BAD_REQUEST);
        };
        let Some(token) = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| text.strip_prefix("token="))
            .filter(|text| valid_hex(text, 64))
        else {
            return reply(StatusCode::BAD_REQUEST);
        };
        let digest = self.hash(b"erase-v1", token.as_bytes());
        let result = self.redeem_erase(&digest).await;
        // do not expose mailbox or bearer existence through response data
        match result {
            Ok(_) => reply(StatusCode::NO_CONTENT),
            Err(_) => reply(StatusCode::SERVICE_UNAVAILABLE),
        }
    }

    /// redeem the one-time capability after revalidating under its mailbox generation lock
    async fn redeem_erase(&self, digest: &str) -> Result<(), Failure> {
        let lease = self.begin().await?;
        let token = self
            .statement(
                &lease,
                "SELECT mailbox FROM ticket_email_erase_tokens WHERE digest=$1",
                &[&digest],
            )
            .await?;
        let Some(token) = token.first() else {
            return Ok(());
        };
        let mailbox: String = token.get(0);
        self.statement(
            &lease,
            "SELECT 1 FROM ticket_email_mailboxes WHERE key=$1 FOR UPDATE",
            &[&mailbox],
        )
        .await?;
        let consumed = self
            .statement(
                &lease,
                r#"
            DELETE FROM ticket_email_erase_tokens WHERE digest=$1 AND mailbox=$2
             AND expires_at>clock_timestamp() RETURNING digest
        "#,
                &[&digest, &mailbox],
            )
            .await?;
        // each erase deletes every former generation token while holding this same lock
        if !consumed.is_empty() {
            self.statement(
                &lease,
                "SELECT ferry_erase_ticket_email_mailbox($1)",
                &[&mailbox],
            )
            .await?;
        }
        self.commit(lease).await
    }

    /// fence a verified mailbox inside the already authorized deletion transaction
    pub(super) async fn fence_account_deletion(
        &self,
        lease: &Lease,
        auth: &FeatureAuth,
        subject: &str,
    ) -> Result<(), ()> {
        let Some(address) = Self::verified_address(auth, subject).await? else {
            return Ok(());
        };
        self.fence_verified_mailbox(lease, subject, &address)
            .await
            .map(|_| ())
    }

    /// Read one unique verified mailbox before accepting a mailbox-scoped request.
    async fn verified_address(auth: &FeatureAuth, subject: &str) -> Result<Option<String>, ()> {
        let Some(address) = auth
            .ticket_email_subject_address(subject)
            .await
            .map_err(|_| ())?
        else {
            return Ok(None);
        };
        // a multiply-owned identity cannot mutate another account's mailbox
        let verified = auth
            .ticket_email_verified_subject(&address)
            .await
            .map_err(|_| ())?;
        Ok((verified.as_deref() == Some(subject)).then_some(address))
    }

    /// Erase only a verified mailbox while the caller holds the account lock.
    async fn fence_verified_mailbox(
        &self,
        lease: &Lease,
        subject: &str,
        address: &str,
    ) -> Result<bool, ()> {
        let key = self.mailbox_key(address);
        self.statement(
            lease,
            "INSERT INTO ticket_email_mailboxes(key,address) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            &[&key, &address],
        )
        .await
        .map_err(|_| ())?;
        let scope=self.statement(lease,"SELECT 1 FROM ticket_email_mailboxes WHERE key=$1 AND (subject IS NULL OR subject=$2) FOR UPDATE",&[&key,&subject]).await.map_err(|_|())?;
        // the mailbox has no conflicting committed owner
        if scope.is_empty() {
            return Ok(false);
        }
        self.statement(
            lease,
            "SELECT ferry_erase_ticket_email_mailbox($1)",
            &[&key],
        )
        .await
        .map_err(|_| ())?;
        Ok(true)
    }

    /// Erase development mailbox custody without changing a shared Auth0 identity.
    pub(super) async fn erase_development_verified(
        &self,
        auth: &FeatureAuth,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
    ) -> Result<bool, ()> {
        // production has its separate capability and account erasure owners
        if !self.development_worker() {
            return Err(());
        }
        let subject = user.subject();
        let Some(address) = Self::verified_address(auth, subject).await? else {
            return Ok(false);
        };
        let Some(lease) = self.lock_current_session(auth, user).await? else {
            return Ok(false);
        };
        // recheck verification under the same subject lock as wallet mutation
        if !auth
            .ticket_email_verified_profile(subject, &address)
            .await
            .map_err(|_| ())?
        {
            return Ok(false);
        }
        let result = self
            .fence_verified_mailbox(&lease, subject, &address)
            .await?;
        self.commit(lease).await.map_err(|_| ())?;
        Ok(result)
    }

    /// Lock the current signed account and reject a session revoked during authorization.
    async fn lock_current_session(
        &self,
        auth: &FeatureAuth,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
    ) -> Result<Option<Lease>, ()> {
        let subject = user.subject();
        let digest = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, auth.revocation_secret()),
            subject.as_bytes(),
        );
        let digest = digest.as_ref().try_into().map_err(|_| ())?;
        let (first, second) =
            ferry_application::http::application_revocation::subject_authorization_lock_keys(
                digest,
            );
        let lease = self.begin().await.map_err(|_| ())?;
        self.statement(
            &lease,
            "SELECT pg_advisory_xact_lock($1,$2)",
            &[&first, &second],
        )
        .await
        .map_err(|_| ())?;
        let revocation_key =
            ferry_application::persistence::admin_session_revocation_sql::subject_hash_key(digest);
        let revocation_key = std::str::from_utf8(&revocation_key).map_err(|_| ())?;
        let issued = user.issued_at_seconds();
        let revoked=self.statement(&lease,
            r#"SELECT 1 FROM "AdminSessionRevocations" WHERE "subjectHash"=$1 AND "expiresAt">clock_timestamp() AND extract(epoch FROM "revokedAfter")::double precision >= $2"#,
            &[&revocation_key,&issued]).await.map_err(|_|())?;
        Ok(revoked.is_empty().then_some(lease))
    }

    /// Reopen only the current verified mailbox without exposing erased receipts.
    pub(super) async fn enable_verified(
        &self,
        auth: &FeatureAuth,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
    ) -> Result<bool, ()> {
        let subject = user.subject();
        let Some(address) = Self::verified_address(auth, subject).await? else {
            return Ok(false);
        };
        let key = self.mailbox_key(&address);
        let Some(lease) = self.lock_current_session(auth, user).await? else {
            return Ok(false);
        };
        // refresh provider identity after taking the same account deletion lock
        if !auth
            .ticket_email_verified_profile(subject, &address)
            .await
            .map_err(|_| ())?
        {
            return Ok(false);
        }
        self.statement(
            &lease,
            r#"
            UPDATE ticket_email_mailboxes SET address=$2,subject=$3,suppressed=false,
             generation=generation+1,claim_after=clock_timestamp(),
             fence=GREATEST(fence,(SELECT last_value FROM ticket_email_acceptance))
            WHERE key=$1 AND suppressed AND subject IS NULL
        "#,
            &[&key, &address, &subject],
        )
        .await
        .map_err(|_| ())?;
        self.commit(lease).await.map_err(|_| ())?;
        Ok(true)
    }

    /// settle an unknown attempt with an opaque audited operator evidence reference
    pub(super) async fn resolve_unknown(
        &self,
        owner: &str,
        value: serde_json::Value,
    ) -> Result<bool, StatusCode> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Resolution {
            attempt: String,
            evidence: String,
            outcome: String,
            confirmation: String,
        }
        let body: Resolution =
            serde_json::from_value(value).map_err(|_| StatusCode::BAD_REQUEST)?;
        let state = match (body.outcome.as_str(), body.confirmation.as_str()) {
            ("delivered", "RESOLVE TICKET EMAIL") => "delivered",
            ("failed", "RESOLVE TICKET EMAIL") => "failed",
            ("resend", "RESEND MAY DUPLICATE RECEIPT") => "pending",
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        // accept no recipient, message body or provider credentials in this owner command
        if !valid_hex(&body.attempt, 64)
            || body.evidence.is_empty()
            || body.evidence.len() > 96
            || !body
                .evidence
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".:_-".contains(&byte))
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
        let lease = self.begin().await.map_err(unavailable)?;
        let rows = self
            .statement(
                &lease,
                r#"
            SELECT i.mailbox, i.sequence FROM ticket_email_deliveries d
            JOIN ticket_email_inbox i USING(sequence) WHERE d.attempt=$1 AND d.state='unknown'
        "#,
                &[&body.attempt],
            )
            .await
            .map_err(unavailable)?;
        let Some(row) = rows.first() else {
            return Ok(false);
        };
        let mailbox: String = row.get(0);
        let sequence: i64 = row.get(1);
        self.statement(
            &lease,
            "SELECT 1 FROM ticket_email_mailboxes WHERE key=$1 FOR UPDATE",
            &[&mailbox],
        )
        .await
        .map_err(unavailable)?;
        let settled = self
            .statement(
                &lease,
                r#"
            UPDATE ticket_email_deliveries d SET state=$3,
              next_at=clock_timestamp(),updated_at=clock_timestamp()
            FROM ticket_email_inbox i JOIN ticket_email_mailboxes m ON m.key=i.mailbox
            WHERE d.sequence=$1 AND i.sequence=d.sequence AND d.attempt=$2
              AND d.state='unknown' AND m.generation=i.generation AND NOT m.suppressed
              AND ($3<>'pending' OR i.raw IS NOT NULL)
            RETURNING d.sequence
        "#,
                &[&sequence, &body.attempt, &state],
            )
            .await
            .map_err(unavailable)?;
        // generation, raw availability and the original attempt must still be current
        if settled.is_empty() {
            return Ok(false);
        }
        let audit = self.hash(
            b"owner-resolution",
            format!("{owner}:{}:{}:{state}", body.attempt, body.evidence).as_bytes(),
        );
        self.statement(
            &lease,
            "INSERT INTO ticket_email_events (id) VALUES($1)",
            &[&format!("operator:{audit}")],
        )
        .await
        .map_err(unavailable)?;
        self.commit(lease).await.map_err(unavailable)?;
        eprintln!(
            "ticket email operator resolution attempt={} state={state} audit={audit}",
            body.attempt
        );
        Ok(true)
    }

    /// expose the separately acknowledged worker capability
    pub(super) fn worker_enabled(&self) -> bool {
        self.worker
    }

    /// Permit development scheduling only on the non-delivering development owner.
    pub(super) fn development_worker(&self) -> bool {
        self.profile == Profile::Development && self.worker && !self.send && self.outbound.is_none()
    }

    /// reserve one provider budget unit across scheduler and authenticated bootstrap
    fn claim_budget(&self, now: u64) -> bool {
        let prior = self.last_claim.load(Ordering::Relaxed);
        now.saturating_sub(prior) >= self.claim_spacing.as_secs()
            && self
                .last_claim
                .compare_exchange(prior, now, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
    }

    /// accelerate a verified first account visit within the same background request budget
    pub(super) async fn bootstrap(&self, auth: &FeatureAuth, subject: &str) {
        // do not query providers or the mailbox store while imports are paused
        if !self.process {
            return;
        }
        // include pool checkout and pending-mail preflight in the optional budget
        let _ = timeout(
            Duration::from_millis(500),
            self.bootstrap_pending(auth, subject)
        )
        .await;
    }

    /// accelerate pending mail only while the caller's optional budget remains
    async fn bootstrap_pending(&self, auth: &FeatureAuth, subject: &str) {
        let Some(now) = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_secs())
        else {
            return;
        };
        // avoid provider lookups when no compact tickets await signup
        let Ok(rows) = self
            .query("SELECT EXISTS(SELECT 1 FROM ticket_email_pending)", &[])
            .await
        else {
            return;
        };
        let prior = self.last_bootstrap.load(Ordering::Relaxed);
        // cap optional bootstraps to a quarter of the combined provider budget
        if !rows[0].get::<_, bool>(0)
            || now.saturating_sub(prior) < self.claim_spacing.as_secs().saturating_mul(3)
            || self
                .last_bootstrap
                .compare_exchange(prior, now, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        let request = async {
            let Some(address) = auth
                .ticket_email_subject_address(subject)
                .await
                .map_err(|_| Failure::Temporary)?
            else {
                return Ok(());
            };
            // scope the optional lookup to the verified authenticated subject
            let subjects = auth
                .ticket_email_verified_subjects(&address)
                .await
                .map_err(|_| Failure::Temporary)?;
            if !subjects.iter().any(|verified| verified == subject) {
                return Ok(());
            }
            let key = self.mailbox_key(&address);
            let rows=self.query(r#"
                SELECT m.generation FROM ticket_email_mailboxes m WHERE m.key=$1
                    AND NOT m.suppressed AND EXISTS (
                      SELECT 1 FROM ticket_email_pending p WHERE p.mailbox=m.key AND p.generation=m.generation)
            "#,&[&key]).await?;
            // an empty selected mailbox does not create storage
            if let Some(row) = rows.first() {
                self.claim(auth, &subjects, &key, row.get(0), &address)
                    .await?;
            }
            Ok::<(), Failure>(())
        };
        // the durable sweep remains authoritative after an optional failure
        let _ = request.await;
    }

    /// run bounded independent work inside an admitted scheduler pulse
    pub(super) async fn tick(&self, auth: &FeatureAuth, admission: &AtomicBool) -> Result<(), ()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ())?
            .as_secs();
        let claim = async {
            // spend the identity budget only inside a scheduler owner
            if !self.process || !admission.load(Ordering::Acquire) || !self.claim_budget(now) {
                return Ok(());
            }
            self.claim_next(auth).await.map_err(|_| ())
        };
        let send = async {
            let Some(provider) = self
                .outbound
                .as_ref()
                .filter(|_| admission.load(Ordering::Acquire))
            else {
                return Ok(());
            };
            let sent = if self.send && provider.permits_sending() {
                self.send_one(provider, admission).await
            } else {
                Ok(())
            };
            // reconcile independently unless alias authorization is temporarily paused
            if admission.load(Ordering::Acquire) && provider.permits_sending() {
                self.reconcile(provider).await.map_err(|_| ())?;
            }
            sent.map_err(|_| ())
        };
        let retention = async {
            // keep the clock active across independent parse and send pauses
            if !admission.load(Ordering::Acquire)
                || now.saturating_sub(self.last_retention.load(Ordering::Relaxed)) < 60
            {
                return Ok(());
            }
            self.last_retention.store(now, Ordering::Relaxed);
            self.retention().await.map_err(|_| ())
        };
        let (claim, send, retention) = futures_util::future::join3(claim, send, retention).await;
        claim.and(send).and(retention)
    }

    /// Run one long render independently of recurring mail maintenance.
    pub(super) async fn render_tick(&self, admission: &AtomicBool) -> Result<(), ()> {
        // a pause narrows rendering without closing verified claims or privacy actions
        if !self.process || self.render_paused || !admission.load(Ordering::Acquire) {
            return Ok(());
        }
        let Ok(_permit) = self.render_slot.try_acquire() else {
            return Ok(());
        };
        timeout(
            Duration::from_secs(180),
            self.process_one_admitted(admission),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
    }

    /// bound leases and provider operations before sealing the pool
    pub(super) async fn close(&self) {
        futures_util::future::join(self.pool.close(), self.render_pool.close()).await;
    }

    /// hash namespace data with the configured long-lived replay key
    fn hash(&self, namespace: &[u8], value: &[u8]) -> String {
        let mut context = hmac::Context::with_key(&self.replay);
        context.update(namespace);
        context.update(b"\0");
        context.update(value);
        hex(context.sign().as_ref())
    }

    /// identify a mailbox without keeping its address in tombstones
    fn mailbox_key(&self, mailbox: &str) -> String {
        self.hash(b"mailbox-v1", mailbox.as_bytes())
    }

    /// identify known replay independently of mutable transport headers
    fn semantic_key(&self, mailbox: &str, material: &str) -> String {
        self.hash(b"receipt-v1", format!("{mailbox}:{material}").as_bytes())
    }

    /// invoke only the fixed MIME stage without provider credentials
    async fn classify(&self, raw: &[u8], metadata_only: bool) -> Result<Classified, Failure> {
        let path = self.classifier.as_deref().ok_or(Failure::Temporary)?;
        let mut command = Command::new(path);
        command
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // the acknowledgement path cannot read PDF internals or emit PDF bytes
        if metadata_only {
            command.arg("--metadata-only");
        }
        let mut child = command.spawn().map_err(|_| Failure::Temporary)?;
        let mut stdin = child.stdin.take().ok_or(Failure::Temporary)?;
        let stdout = child.stdout.take().ok_or(Failure::Temporary)?;
        let mut stdout = stdout.take((MAX_CLASSIFIER_OUTPUT + 1) as u64);
        let mut data = Vec::new();
        let operation = async {
            // write and read concurrently so neither pipe can deadlock
            let (written, read) = futures_util::future::join(
                async move {
                    let result = stdin.write_all(raw).await;
                    // dropping the pipe delivers eof to the parser's bounded read
                    drop(stdin);
                    result
                },
                stdout.read_to_end(&mut data),
            )
            .await;
            // close the read end if the parser tried writing beyond its output limit
            drop(stdout);
            let status = child.wait().await.map_err(|_| Failure::Temporary)?;
            // the vetted classifier reserves status two for invalid input
            if status.code() == Some(2) {
                return Err(Failure::Invalid);
            }
            // other failures are temporary and never acknowledge input
            if !status.success()
                || written.is_err()
                || read.is_err()
                || data.len() > MAX_CLASSIFIER_OUTPUT
            {
                return Err(Failure::Temporary);
            }
            let mut result: Classified =
                serde_json::from_slice(&data).map_err(|_| Failure::Temporary)?;
            result.validate(metadata_only)?;
            Ok(result)
        };
        timeout(CLASSIFIER_TIME, operation)
            .await
            .map_err(|_| Failure::Temporary)?
    }

    /// reserve aggregate raw work capacity under one database mutex
    async fn reserve(&self, size: usize) -> Result<Option<i64>, Failure> {
        let lease = self.begin().await?;
        self.statement(&lease, "SELECT pg_advisory_xact_lock(1179011401, 81)", &[])
            .await?;
        self.statement(
            &lease,
            "DELETE FROM ticket_email_reservations WHERE expires_at<=clock_timestamp()",
            &[],
        )
        .await?;
        let size = i32::try_from(size).map_err(|_| Failure::Invalid)?;
        let rows = self.statement(&lease, r#"
            INSERT INTO ticket_email_reservations(bytes,expires_at)
            SELECT $1::integer,clock_timestamp()+interval '30 seconds'
            WHERE (SELECT count(*) FROM ticket_email_reservations)<2
            AND (SELECT coalesce(sum(bytes),0) FROM ticket_email_reservations)
                +(SELECT coalesce(sum(octet_length(raw)),0) FROM ticket_email_inbox WHERE raw IS NOT NULL)
                +$1::integer<=1073741824
            AND (SELECT count(*) FROM ticket_email_reservations)
                +(SELECT count(*) FROM ticket_email_inbox WHERE raw IS NOT NULL)<1000
            AND (SELECT count(*) FROM ticket_email_pending)
                +(SELECT coalesce(sum(pending_slots),0) FROM ticket_email_inbox)
                +(SELECT count(*)*1000 FROM ticket_email_reservations)+1000<=100000
            RETURNING sequence
        "#, &[&size]).await?;
        let sequence = rows.first().map(|row| row.get(0));
        self.commit(lease).await?;
        Ok(sequence)
    }

    /// accept a durable independent import and delivery job or known duplicate
    async fn accept(
        &self,
        sequence: i64,
        mailbox: &str,
        semantic: &str,
        address: &str,
        raw: &[u8],
        direct: bool,
    ) -> Result<bool, Failure> {
        let lease = self.begin().await?;
        self.statement(&lease, "SELECT pg_advisory_xact_lock(1179011401, 81)", &[])
            .await?;
        let valid = self.statement(&lease, "SELECT 1 FROM ticket_email_reservations WHERE sequence=$1 AND expires_at>clock_timestamp() AND bytes >= $2 FOR UPDATE", &[&sequence,&(raw.len() as i32)]).await?;
        // never commit material after a reservation expired
        if valid.is_empty() {
            return Ok(false);
        }
        // preserve one delivery intent even if the same buyer first forwarded the receipt
        let scoped = format!("{semantic}:{}", if direct { "direct" } else { "forward" });
        let opposite = format!("{semantic}:{}", if direct { "forward" } else { "direct" });
        let replay = self
            .statement(
                &lease,
                r#"
            SELECT 1 FROM ticket_email_inbox WHERE semantic=$1
            OR (semantic IN ($2,$3) AND import_state='erased')
        "#,
                &[&scoped, &opposite, &semantic],
            )
            .await?;
        // a known erased semantic identity is acknowledged without recreating anything
        if !replay.is_empty() {
            self.commit(lease).await?;
            return Ok(true);
        }
        self.statement(&lease,
            "INSERT INTO ticket_email_mailboxes (key,address) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            &[&mailbox,&address]).await?;
        let rows = self.statement(&lease,
            "SELECT generation,address,suppressed,fence FROM ticket_email_mailboxes WHERE key=$1 FOR UPDATE",
            &[&mailbox]).await?;
        let row = rows.first().ok_or(Failure::Temporary)?;
        // privacy suppression intentionally never recovers discarded incoming data
        if row.get::<_, bool>(2) || sequence <= row.get::<_, i64>(3) {
            self.commit(lease).await?;
            return Ok(false);
        }
        // verify canonical identity before durable acceptance
        if row.get::<_, Option<String>>(1).as_deref() != Some(address) {
            return Err(Failure::Temporary);
        }
        let room=self.statement(&lease,r#"
            SELECT (SELECT count(*) FROM ticket_email_pending WHERE mailbox=$1)
              +(SELECT coalesce(sum(pending_slots),0) FROM ticket_email_inbox WHERE mailbox=$1)+$2<=1000
        "#,&[&mailbox,&(MAX_CODES as i64)]).await?;
        // when a mailbox is full SMTP retries rather than evicting accepted records
        if !room[0].get::<_, bool>(0) {
            return Ok(false);
        }
        let generation: i64 = row.get(0);
        ticket_pdf_store::reserve_email(lease.client(), mailbox)
            .await
            .map_err(|_| Failure::Temporary)?;
        // reserve the receipt's worst-case decoded codes until it settles
        self.statement(&lease,"INSERT INTO ticket_email_inbox(sequence,mailbox,generation,semantic,raw,pending_slots,pdf_image_hold) VALUES ($1,$2,$3,$4,$5,$6,true)",&[&sequence,&mailbox,&generation,&scoped,&raw,&(MAX_CODES as i32)]).await?;
        // only direct receipts can produce customer delivery jobs
        if direct {
            self.statement(
                &lease,
                "INSERT INTO ticket_email_deliveries(sequence) VALUES ($1)",
                &[&sequence],
            )
            .await?;
        }
        self.statement(
            &lease,
            "DELETE FROM ticket_email_reservations WHERE sequence=$1",
            &[&sequence],
        )
        .await?;
        // do not commit new dev custody after observing loss of the retention owner
        if !self.local_admission_open() {
            return Err(Failure::Temporary);
        }
        self.commit(lease).await?;
        Ok(true)
    }

    /// Exercise the same code publisher only inside the disposable fixture lane.
    async fn process_one(&self) -> Result<(), Failure> {
        self.process_one_admitted(&AtomicBool::new(true)).await
    }

    /// Prepare old accepted capacity within a separate bounded phase before a render attempt.
    async fn prepare_images(&self, admission: &AtomicBool) -> Result<(), Failure> {
        let lease = self
            .render_pool
            .checkout()
            .await
            .ok_or(Failure::Temporary)?;
        let missing=self.statement(&lease,"SELECT EXISTS(SELECT 1 FROM ticket_email_inbox WHERE raw IS NOT NULL AND import_state IN ('queued','processing') AND NOT pdf_image_hold)",&[]).await?;
        // reserve the prior cohort only when needed instead of locking maintenance every tick
        if missing[0].get::<_, bool>(0) {
            lease.client().batch_execute("BEGIN; SET LOCAL lock_timeout='3s'; SET LOCAL statement_timeout='3s'; SET LOCAL idle_in_transaction_session_timeout='10s'").await.map_err(|_|Failure::Temporary)?;
            ticket_pdf_store::prepare_prior_cohort(lease.client())
                .await
                .map_err(|_| Failure::Temporary)?;
            // only the current physical owner may commit a capacity transition
            if !admission.load(Ordering::Acquire) {
                return Err(Failure::Temporary);
            }
            lease
                .client()
                .batch_execute("COMMIT")
                .await
                .map_err(|_| Failure::Temporary)?;
        }
        self.render_pool.release(lease);
        Ok(())
    }

    /// Protect all preaccepted custody before selecting one bounded decode attempt.
    async fn process_one_admitted(&self, admission: &AtomicBool) -> Result<(), Failure> {
        let receipt_deadline = Instant::now() + Duration::from_secs(180);
        timeout(Duration::from_secs(4), self.prepare_images(admission))
            .await
            .map_err(|_| Failure::Temporary)??;
        let lease = self
            .render_pool
            .checkout()
            .await
            .ok_or(Failure::Temporary)?;
        // lease checkout may have yielded while the physical generation was revoked
        if !admission.load(Ordering::Acquire) {
            return Err(Failure::Temporary);
        }
        let jobs = self
            .statement(
                &lease,
                r#"
            UPDATE ticket_email_inbox SET import_state='processing',attempts=attempts+1,
              next_at=clock_timestamp()+interval '5 minutes'
            WHERE sequence=(SELECT sequence FROM ticket_email_inbox
              WHERE raw IS NOT NULL AND pdf_image_hold AND next_at<=clock_timestamp()
               AND import_state IN ('queued','processing')
              ORDER BY next_at,sequence LIMIT 1 FOR UPDATE SKIP LOCKED)
            RETURNING sequence,generation,mailbox,semantic,raw,attempts
        "#,
                &[],
            )
            .await?;
        self.render_pool.release(lease);
        let Some(job) = jobs.first() else {
            return Ok(());
        };
        let sequence: i64 = job.get(0);
        let generation: i64 = job.get(1);
        let mailbox: String = job.get(2);
        let semantic: String = job.get(3);
        let raw: Vec<u8> = job.get(4);
        let attempt: i32 = job.get(5);
        let result = self
            .decode_mail(
                &mailbox,
                &semantic,
                &raw,
                receipt_deadline - Duration::from_secs(10),
            )
            .await;
        let (codes, partial, retry) = match result {
            Ok(value) => (value.codes, value.partial, false),
            Err(Failure::Temporary) => (Vec::new(), false, true),
            Err(Failure::Invalid) => (Vec::new(), false, false),
        };
        // cancellation never turns completed decoding into permission to publish
        if !admission.load(Ordering::Acquire) {
            return Err(Failure::Temporary);
        }
        timeout(Duration::from_secs(10), async {
        let lease=self.render_pool.checkout().await.ok_or(Failure::Temporary)?;
        lease.client().batch_execute("BEGIN; SET LOCAL statement_timeout='3s'; SET LOCAL idle_in_transaction_session_timeout='10s'").await.map_err(|_|Failure::Temporary)?;
        let current=self.statement(&lease,"SELECT 1 FROM ticket_email_mailboxes WHERE key=$1 AND generation=$2 AND NOT suppressed FOR UPDATE",&[&mailbox,&generation]).await?;
        // mailbox erasure or a successor generation wins over stale work
        if current.is_empty() { return Ok(()); }
        let current=self.statement(&lease,"SELECT 1 FROM ticket_email_inbox WHERE sequence=$1 AND attempts=$2 AND import_state='processing' AND raw IS NOT NULL AND pdf_image_hold AND next_at>clock_timestamp() FOR UPDATE",&[&sequence,&attempt]).await?;
        // an expired or replaced attempt cannot publish new codes
        if current.is_empty() { return Ok(()); }
        // a retried receipt republishes the same codes without duplicating earlier ones
        if !codes.is_empty() {
            self.statement(&lease,"INSERT INTO ticket_email_pending(mailbox,generation,code,source) SELECT $1,$2,code,$3 FROM unnest($4::text[]) AS code ON CONFLICT DO NOTHING",&[&mailbox,&generation,&sequence,&codes]).await?;
        }
        let state=if retry {"queued"} else if codes.is_empty() {"unsupported"} else if partial {"partial"} else {"complete"};
        self.statement(&lease,r#"
            UPDATE ticket_email_inbox SET import_state=$2,pending_slots=0,pdf_image_hold=$3,
                settled_at=CASE WHEN $3 THEN NULL ELSE clock_timestamp() END,
                next_at=clock_timestamp()+interval '5 minutes' WHERE sequence=$1
        "#,&[&sequence,&state,&retry]).await?;
        self.statement(&lease,"UPDATE ticket_email_mailboxes SET claim_after=LEAST(claim_after,clock_timestamp()) WHERE key=$1",&[&mailbox]).await?;
        // an already submitted commit is reconciled through durable attempt state on retry
        if !admission.load(Ordering::Acquire) { return Err(Failure::Temporary); }
        lease.client().batch_execute("COMMIT").await.map_err(|_|Failure::Temporary)?;
        self.render_pool.release(lease);
        Ok(())
        }).await.map_err(|_|Failure::Temporary)?
    }

    /// Decode frozen receipt attachments into importable ticket codes.
    async fn decode_mail(
        &self,
        mailbox: &str,
        semantic: &str,
        raw: &[u8],
        render_deadline: Instant,
    ) -> Result<MailDecoded, Failure> {
        let classified = self.classify(raw, false).await?;
        let key = self.semantic_key(mailbox, &classified.semantic);
        let direct = matches!(classified.kind, Kind::Direct);
        let scoped = format!("{key}:{}", if direct { "direct" } else { "forward" });
        // source identity and ownership are fixed at authenticated durable intake
        if self.mailbox_key(&classified.mailbox) != mailbox
            || (scoped != semantic && key != semantic)
        {
            return Err(Failure::Invalid);
        }
        let parser = self.parser.as_ref().ok_or(Failure::Temporary)?;
        let mut result = MailDecoded {
            codes: Vec::new(),
            partial: false,
        };
        let mut seen = BTreeSet::new();
        let mut attachments = Vec::new();
        // decode each unique attachment once while retaining source order
        for encoded in classified.pdfs {
            let bytes = STANDARD.decode(encoded).map_err(|_| Failure::Invalid)?;
            let digest: [u8; 32] = Sha256::digest(&bytes).into();
            if seen.insert(digest) {
                attachments.push(Bytes::from(bytes));
            }
        }
        let mut pages = 0usize;
        // one receipt shares a page budget and the code slots reserved at intake
        for bytes in attachments {
            let remaining_pages = 24usize.saturating_sub(pages).min(MAX_PAGES);
            let remaining_codes = MAX_CODES.saturating_sub(result.codes.len());
            if remaining_pages == 0 || remaining_codes == 0 {
                result.partial = true;
                continue;
            }
            // preserve the finalization window instead of starting an impossible next round
            if Instant::now() + Duration::from_secs(15) > render_deadline {
                return Err(Failure::Temporary);
            }
            match timeout_at(
                render_deadline,
                parser.decode(bytes, remaining_pages, remaining_codes),
            )
            .await
            .map_err(|_| Failure::Temporary)?
            {
                Ok(decoded) => {
                    pages += decoded.pages;
                    result.partial |= decoded.partial;
                    // qr links and other formats cannot become protected receipt imports
                    for saved in decoded.codes {
                        match import_code(&saved) {
                            None => result.partial = true,
                            Some(code) if !result.codes.iter().any(|known| known == code) => {
                                result.codes.push(code.to_owned());
                            }
                            Some(_) => {}
                        }
                    }
                }
                Err(Failure::Invalid) => result.partial = true,
                Err(Failure::Temporary) => return Err(Failure::Temporary),
            }
        }
        Ok(result)
    }

    /// resolve one due mailbox without blocking newer eligible work
    async fn claim_next(&self, auth: &FeatureAuth) -> Result<(), Failure> {
        let rows = self.query(r#"
            UPDATE ticket_email_mailboxes AS m SET claim_after=clock_timestamp()+interval '5 minutes'
            WHERE m.key=(SELECT due.key FROM ticket_email_mailboxes AS due
                WHERE NOT due.suppressed AND due.address IS NOT NULL AND due.claim_after<=clock_timestamp()
                AND EXISTS(SELECT 1 FROM ticket_email_pending p JOIN ticket_email_inbox i ON i.sequence=p.source WHERE p.mailbox=due.key AND p.generation=due.generation AND i.import_state NOT IN ('queued','processing'))
                ORDER BY due.claim_after,due.key LIMIT 1 FOR UPDATE SKIP LOCKED)
            RETURNING m.key,m.address,m.generation
        "#, &[]).await?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        let key: String = row.get(0);
        let address: String = row.get(1);
        let generation: i64 = row.get(2);
        let subjects = auth
            .ticket_email_verified_subjects(&address)
            .await
            .map_err(|_| Failure::Temporary)?;
        self.claim(auth, &subjects, &key, generation, &address)
            .await
    }

    /// commit a verified generation claim inside the account deletion fence
    async fn claim(
        &self,
        auth: &FeatureAuth,
        subjects: &[String],
        key: &str,
        generation: i64,
        address: &str,
    ) -> Result<(), Failure> {
        use ferry_application::http::application_revocation::subject_authorization_lock_keys;
        let Some(owner) = subjects.first() else {
            return Ok(());
        };
        let mut locks = Vec::with_capacity(subjects.len());
        for subject in subjects {
            let digest = hmac::sign(
                &hmac::Key::new(hmac::HMAC_SHA256, auth.revocation_secret()),
                subject.as_bytes(),
            );
            let digest = digest.as_ref().try_into().map_err(|_| Failure::Temporary)?;
            locks.push(subject_authorization_lock_keys(digest));
        }
        // take every account fence in one global order so concurrent claims cannot deadlock
        locks.sort_unstable();
        locks.dedup();
        let lease = self.begin().await?;
        for (first, second) in &locks {
            self.statement(
                &lease,
                "SELECT pg_advisory_xact_lock($1,$2)",
                &[first, second],
            )
            .await?;
        }
        let current = self
            .statement(
                &lease,
                r#"
            SELECT 1 FROM ticket_email_mailboxes
            WHERE key=$1 AND generation=$2 AND address=$3 AND NOT suppressed
                AND (subject IS NULL OR subject=ANY($4)) FOR UPDATE
        "#,
                &[&key, &generation, &address, &subjects],
            )
            .await?;
        // do not overwrite a previous ownership projection
        if current.is_empty() {
            return Ok(());
        }
        let eligible=self.statement(&lease,r#"SELECT EXISTS(SELECT 1 FROM ticket_email_pending p JOIN ticket_email_inbox i ON i.sequence=p.source WHERE p.mailbox=$1 AND p.generation=$2 AND i.import_state NOT IN ('queued','processing'))"#,&[&key,&generation]).await?;
        // empty stale scopes do not create a settings anchor or bind a mailbox
        if !eligible[0].get::<_, bool>(0) {
            return Ok(());
        }
        let verified = timeout(
            Duration::from_secs(5),
            auth.ticket_email_verified_subjects(address),
        )
        .await
        .map_err(|_| Failure::Temporary)?
        .map_err(|_| Failure::Temporary)?;
        // the locked accounts must still be exactly the verified owners of this mailbox
        if verified != subjects {
            return Ok(());
        }
        // the canonical lookup already includes fresh profile verification
        let proof_deadline = Instant::now() + Duration::from_secs(2);
        timeout_at(proof_deadline, async {
        let rows = self
            .statement(
                &lease,
                r#"
            SELECT p.code,p.source FROM ticket_email_pending p JOIN ticket_email_inbox i ON i.sequence=p.source
            WHERE p.mailbox=$1 AND p.generation=$2 AND i.import_state NOT IN ('queued','processing') AND p.source IN (SELECT DISTINCT legacy.source FROM ticket_email_pending legacy JOIN ticket_email_inbox origin ON origin.sequence=legacy.source WHERE legacy.mailbox=$1 AND legacy.generation=$2 AND origin.import_state NOT IN ('queued','processing') ORDER BY legacy.source LIMIT 16) ORDER BY p.source,p.code
        "#,
                &[&key, &generation],
            )
            .await?;
        let mut groups = std::collections::BTreeMap::<i64, Vec<String>>::new();
        // retain independent replay identifiers per receipt
        for row in rows {
            groups.entry(row.get(1)).or_default().push(row.get(0));
        }
        let claimed_sources:Vec<i64>=groups.keys().copied().collect();
        // execute bounded receipt groups under each receipt's own replay identifier
        for (source, codes) in groups {
            let op = format!("email-{source}");
            // every verified login for this address receives the same tickets
            for subject in subjects {
                lease
                    .bounded(
                        Instant::now() + SQL_TIME,
                        super::ticket_wallet::append_email_wallet(
                            lease.client(),
                            subject,
                            &op,
                            &codes,
                        ),
                    )
                    .await
                    .map_err(|_| Failure::Temporary)?;
            }
        }
        self.statement(
            &lease,
            "DELETE FROM ticket_email_pending p USING ticket_email_inbox i WHERE p.mailbox=$1 AND p.generation=$2 AND p.source=ANY($3::bigint[]) AND i.sequence=p.source AND i.import_state NOT IN ('queued','processing')",
            &[&key, &generation, &claimed_sources],
        )
        .await?;
        self.statement(
            &lease,
            // keep an existing owner among the verified logins, otherwise bind the first
            "UPDATE ticket_email_mailboxes SET subject=CASE WHEN subject=ANY($4) THEN subject ELSE $2 END,claim_after=CASE WHEN EXISTS(SELECT 1 FROM ticket_email_pending p WHERE p.mailbox=$1) THEN LEAST(claim_after,clock_timestamp()+$3::double precision*interval '1 second') ELSE claim_after END WHERE key=$1",
            &[&key, owner, &self.claim_spacing.as_secs_f64(), &subjects],
        )
        .await?;
        // a provider observation must still be fresh when commit is submitted
        if Instant::now()>=proof_deadline { return Err(Failure::Temporary); }
        self.commit(lease).await
        }).await.map_err(|_|Failure::Temporary)?
    }

    /// remove raw material only after recording truthful branch dispositions
    async fn retention(&self) -> Result<(), Failure> {
        self.execute(
            r#"
            UPDATE ticket_email_deliveries SET state='unknown',updated_at=clock_timestamp()
             WHERE state='send_started' AND next_at<=clock_timestamp()
        "#,
            &[],
        )
        .await?;
        let overdue = self
            .query(
                r#"
            SELECT count(*) FROM ticket_email_deliveries
             WHERE state='unknown' AND updated_at<=clock_timestamp()-interval '15 minutes'
        "#,
                &[],
            )
            .await?;
        // reveal only aggregate unresolved send state
        if overdue[0].get::<_, i64>(0) > 0 {
            eprintln!("ticket email unknown send reconciliation overdue");
        }
        let deadline_alert = self.query(r#"
            SELECT count(*) FROM ticket_email_inbox i
            LEFT JOIN ticket_email_deliveries d ON d.sequence=i.sequence
            WHERE i.raw IS NOT NULL AND i.accepted_at <= clock_timestamp()-interval '29 days'
                AND (i.import_state IN ('queued','processing') OR d.state IN ('pending','prepared','send_started','unknown','accepted'))
        "#,&[]).await?;
        // export only aggregate failure evidence
        if deadline_alert[0].get::<_, i64>(0) > 0 {
            eprintln!("ticket email raw deadlines nearing expiry");
        }
        let lease = self.begin().await?;
        // order mailbox-independent maintenance as inbox then delivery
        self.statement(&lease,r#"
            WITH expired AS (
              UPDATE ticket_email_inbox SET raw=NULL,pdf_image_hold=false,
                  import_state=CASE WHEN import_state IN ('queued','processing') THEN 'import_unresolved_expired' ELSE import_state END,
                  pending_slots=0,settled_at=coalesce(settled_at,clock_timestamp())
              WHERE raw IS NOT NULL AND accepted_at<=clock_timestamp()-interval '30 days'
              RETURNING sequence
            )
            UPDATE ticket_email_deliveries SET state='delivery_unresolved_expired',updated_at=clock_timestamp()
              FROM expired WHERE ticket_email_deliveries.sequence=expired.sequence
              AND state IN ('pending','prepared','send_started','unknown','accepted')
        "#,&[]).await?;
        self.statement(
            &lease,
            r#"
            UPDATE ticket_email_inbox i SET raw=NULL,pdf_image_hold=false
              WHERE raw IS NOT NULL AND settled_at<=clock_timestamp()-interval '7 days'
              AND NOT EXISTS (SELECT 1 FROM ticket_email_deliveries d WHERE d.sequence=i.sequence
                AND (d.state IN ('pending','prepared','send_started','unknown','accepted')
                     OR d.updated_at>clock_timestamp()-interval '7 days'))
        "#,
            &[],
        )
        .await?;
        self.statement(&lease,"DELETE FROM ticket_email_events WHERE recorded_at<=clock_timestamp()-interval '30 days'",&[]).await?;
        self.statement(
            &lease,
            "DELETE FROM ticket_email_erase_tokens WHERE expires_at<=clock_timestamp()",
            &[],
        )
        .await?;
        self.commit(lease).await
    }

    /// prepare and authorize at most one original receipt send
    async fn send_one(
        &self,
        provider: &super::ticket_email_forwardemail::Provider,
        admission: &AtomicBool,
    ) -> Result<(), Failure> {
        use super::ticket_email_forwardemail::SendResult;
        use ring::rand::{SecureRandom, SystemRandom};
        // repair ambiguous attempts without restarting a network effect
        let unknown = self
            .execute(
                r#"
            UPDATE ticket_email_deliveries SET state='unknown',updated_at=clock_timestamp()
              WHERE state='send_started' AND next_at<=clock_timestamp()
        "#,
                &[],
            )
            .await?;
        // surface unknown state without account or message data
        if unknown > 0 {
            eprintln!("ticket email send outcome unresolved");
        }
        let mut random = [0; 32];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| Failure::Temporary)?;
        let attempt = hex(&random);
        let rows = self
            .query(
                r#"
            UPDATE ticket_email_deliveries AS d SET state='prepared',attempt=$1,
              next_at=clock_timestamp()+interval '30 seconds',attempts=attempts+1,
              updated_at=clock_timestamp()
            WHERE d.sequence=(SELECT sequence FROM ticket_email_deliveries
                WHERE state IN ('pending','prepared') AND next_at<=clock_timestamp()
                ORDER BY next_at,sequence LIMIT 1 FOR UPDATE SKIP LOCKED)
            RETURNING d.sequence
        "#,
                &[&attempt],
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        let sequence: i64 = row.get(0);
        let lease = self.begin().await?;
        let rows = self
            .statement(
                &lease,
                r#"
           SELECT m.key,m.address,m.subject,i.generation
           FROM ticket_email_inbox i JOIN ticket_email_mailboxes m ON m.key=i.mailbox
           WHERE i.sequence=$1 AND i.generation=m.generation AND i.raw IS NOT NULL
             AND i.accepted_at>clock_timestamp()-interval '30 days' AND NOT m.suppressed
           FOR UPDATE OF m
        "#,
                &[&sequence],
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        let key: String = row.get(0);
        let address: String = row.get(1);
        let subject: Option<String> = row.get(2);
        let generation: i64 = row.get(3);
        let original = self
            .statement(
                &lease,
                r#"
            SELECT raw FROM ticket_email_inbox
            WHERE sequence=$1 AND generation=$2 AND raw IS NOT NULL
              AND accepted_at>clock_timestamp()-interval '30 days' FOR UPDATE
        "#,
                &[&sequence, &generation],
            )
            .await?;
        let Some(original) = original.first() else {
            return Ok(());
        };
        let raw: Vec<u8> = original.get(0);
        // never construct a message to a non-routable destination
        if !valid_address(&address) || address.eq_ignore_ascii_case(MAILBOX) {
            return Err(Failure::Invalid);
        }
        // reuse a valid erase capability across messages rather than invalidating earlier mail
        let mut erase = [0; 32];
        SystemRandom::new()
            .fill(&mut erase)
            .map_err(|_| Failure::Temporary)?;
        let erase = hex(&erase);
        let erase_digest = self.hash(b"erase-v1", erase.as_bytes());
        // only unmatched mail carries the mailbox-only erasure capability
        let erase_link = if subject.is_none() {
            self.statement(&lease,"INSERT INTO ticket_email_erase_tokens(digest,mailbox,expires_at) VALUES ($1,$2,clock_timestamp()+interval '30 days')",&[&erase_digest,&key]).await?;
            Some(erase.as_str())
        } else {
            None
        };
        let message =
            super::ticket_email_forwardemail::original_receipt(&address, &raw, erase_link)
                .ok_or(Failure::Invalid)?;
        // never authorize a send after the physical scheduler gate closes
        if !admission.load(Ordering::Acquire) {
            return Ok(());
        }
        let started = self
            .statement(
                &lease,
                r#"
            UPDATE ticket_email_deliveries SET state='send_started',
              updated_at=clock_timestamp(),next_at=clock_timestamp()+interval '45 seconds'
              WHERE sequence=$1 AND state='prepared' AND attempt=$2
              RETURNING sequence
        "#,
                &[&sequence, &attempt],
            )
            .await?;
        // the mailbox and prepared attempt must still own the effect
        if started.is_empty() {
            return Ok(());
        }
        self.commit(lease).await?;
        // leave a possibly authorized attempt unknown if admission closes before transport
        if !admission.load(Ordering::Acquire) {
            return Ok(());
        }
        let result = provider.send(&address, &attempt, message).await;
        let (state, provider_id) = match result {
            SendResult::Accepted(id) => ("accepted", Some(id)),
            SendResult::Rejected => ("failed", None),
            SendResult::Retry => ("pending", None),
            SendResult::Unknown => ("unknown", None),
        };
        // late api completions cannot downgrade event or erase settlements
        self.execute(
            r#"
            UPDATE ticket_email_deliveries SET state=$3,provider_id=$4,
              updated_at=clock_timestamp(),next_at=clock_timestamp()+interval '5 minutes'
              WHERE sequence=$1 AND attempt=$2 AND state='send_started'
        "#,
            &[&sequence, &attempt, &state, &provider_id],
        )
        .await?;
        Ok(())
    }

    /// poll one alias-owned provider record without resubmitting unknown mail
    async fn reconcile(
        &self,
        provider: &super::ticket_email_forwardemail::Provider,
    ) -> Result<(), Failure> {
        let rows = self.query(NEXT_STATUS_SQL, &[]).await?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        let sequence: i64 = row.get(0);
        let attempt: String = row.get(1);
        let provider_id: Option<String> = row.get(2);
        let address: String = row.get(3);
        let delivery = provider
            .status(provider_id.as_deref(), &attempt, &address)
            .await
            .map_err(|_| Failure::Temporary)?;
        // absence never proves that a submission was rejected
        let Some(delivery) = delivery else {
            return Ok(());
        };
        self.record_delivery_status(sequence, &attempt, &delivery)
            .await
    }

    /// record only a matching live attempt after authenticated provider lookup
    async fn record_delivery_status(
        &self,
        sequence: i64,
        attempt: &str,
        delivery: &super::ticket_email_forwardemail::Delivery,
    ) -> Result<(), Failure> {
        // keep provider state inside the closed local disposition set
        if !matches!(delivery.state, "accepted" | "delivered" | "failed") {
            return Err(Failure::Invalid);
        }
        self.execute(
            r#"
            UPDATE ticket_email_deliveries d SET state=$3,provider_id=$4,
              updated_at=CASE WHEN d.state<>$3 THEN clock_timestamp() ELSE d.updated_at END
            FROM ticket_email_inbox i,ticket_email_mailboxes m
            WHERE d.sequence=$1 AND d.attempt=$2 AND i.sequence=d.sequence AND m.key=i.mailbox
              AND NOT m.suppressed AND i.generation=m.generation
              AND (d.provider_id IS NULL OR d.provider_id=$4)
              AND (d.state IN ('send_started','accepted','unknown')
                OR (d.state='delivered' AND $3='failed'))
        "#,
            &[&sequence, &attempt, &delivery.state, &delivery.provider_id],
        )
        .await?;
        Ok(())
    }

    /// check out a physical session under one bounded deadline
    async fn lease(&self) -> Result<Lease, Failure> {
        timeout(SQL_TIME, self.pool.checkout())
            .await
            .map_err(|_| Failure::Temporary)?
            .ok_or(Failure::Temporary)
    }

    /// start a transaction on a single physical session
    async fn begin(&self) -> Result<Lease, Failure> {
        let lease = self.lease().await?;
        lease.bounded(Instant::now()+SQL_TIME,lease.client().batch_execute(
            "BEGIN; SET LOCAL lock_timeout='3s'; SET LOCAL statement_timeout='3s'; SET LOCAL idle_in_transaction_session_timeout='8s'"))
            .await.map_err(|_|Failure::Temporary)?;
        Ok(lease)
    }

    /// commit once and recycle only a certain physical session
    async fn commit(&self, lease: Lease) -> Result<(), Failure> {
        lease
            .bounded(
                Instant::now() + SQL_TIME,
                lease.client().batch_execute("COMMIT"),
            )
            .await
            .map_err(|_| Failure::Temporary)?;
        self.pool.release(lease);
        Ok(())
    }

    /// run a bounded statement inside the transaction owner's physical session
    async fn statement(
        &self,
        lease: &Lease,
        sql: &str,
        args: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, Failure> {
        lease
            .bounded(Instant::now() + SQL_TIME, lease.client().query(sql, args))
            .await
            .map_err(|_| Failure::Temporary)
    }

    /// reuse a session only after a known standalone query result
    async fn query(&self, sql: &str, args: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Failure> {
        let lease = self.lease().await?;
        let rows = self.statement(&lease, sql, args).await?;
        self.pool.release(lease);
        Ok(rows)
    }

    /// execute a bounded standalone change without retaining driver diagnostics
    async fn execute(&self, sql: &str, args: &[&(dyn ToSql + Sync)]) -> Result<u64, Failure> {
        let lease = self.lease().await?;
        let count = lease
            .bounded(Instant::now() + SQL_TIME, lease.client().execute(sql, args))
            .await
            .map_err(|_| Failure::Temporary)?;
        self.pool.release(lease);
        Ok(count)
    }
}

impl Classified {
    /// enforce the frozen mailbox and alignment policy outside the MIME helper
    fn validate(&mut self, metadata_only: bool) -> Result<(), Failure> {
        self.author = canonical_address(&self.author).ok_or(Failure::Invalid)?;
        self.mailbox = canonical_address(&self.mailbox).ok_or(Failure::Invalid)?;
        let (_, domain) = self.author.rsplit_once('@').ok_or(Failure::Invalid)?;
        // require one trusted auth record and an exact receipt identity
        if self.auth.version != 1
            || self.auth.authserv_id != "mx.cloudflare.net"
            || self.auth.dmarc != "pass"
            || !self.auth.aligned_from_domain.eq_ignore_ascii_case(domain)
            || !valid_hex(&self.semantic, 64)
            || self.order.is_empty()
            || self.order.len() > 64
            || self.mailbox.eq_ignore_ascii_case(MAILBOX)
            || self.pdfs.len() > 10
            || (metadata_only && !self.pdfs.is_empty())
            || (!metadata_only && self.pdfs.is_empty())
        {
            return Err(Failure::Invalid);
        }
        match self.kind {
            Kind::Direct if self.author.eq_ignore_ascii_case(WAVE2GO) => Ok(()),
            Kind::Forwarded
                if self.author == self.mailbox && !self.author.eq_ignore_ascii_case(WAVE2GO) =>
            {
                Ok(())
            }
            _ => Err(Failure::Invalid),
        }
    }
}

/// retain only one textual transport header
fn single<'a>(headers: &'a hyper::HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// return only status and no-store policy from the SMTP transport
pub(super) fn reply(status: StatusCode) -> Reply {
    let mut res = super::refusal(status, true);
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res.headers_mut()
        .insert("x-robots-tag", header::HeaderValue::from_static("noindex"));
    res
}

/// Preserve the old provider-call ceiling after rounding to scheduler ticks.
fn claim_period(rate: u32) -> Duration {
    let previous_ticks = (80 / u64::from(rate)).div_ceil(3).max(1);
    Duration::from_secs((previous_ticks * 4).div_ceil(3) * 3)
}

/// avoid unqualified truthy aliases for every activation gate
fn flag(name: &str) -> io::Result<bool> {
    match env::var(name).as_deref() {
        Ok("1") => Ok(true),
        Ok("0") | Err(env::VarError::NotPresent) => Ok(false),
        _ => Err(io::Error::other("invalid ticket email gate")),
    }
}

/// load an adequately scoped secret without exposing its value
fn secret(name: &str) -> io::Result<hmac::Key> {
    let value = env::var(name)
        .ok()
        .filter(|value| {
            (32..=512).contains(&value.len()) && value.bytes().all(|value| value.is_ascii_graphic())
        })
        .ok_or_else(|| io::Error::other("missing ticket email secret"))?;
    Ok(hmac::Key::new(hmac::HMAC_SHA256, value.as_bytes()))
}

/// accept only one conservative ascii mailbox with an exact local part
pub(super) fn canonical_address(input: &str) -> Option<String> {
    let (local, domain) = input.rsplit_once('@')?;
    // bound the mailbox wire value and dot-atom routing syntax
    if input.len() > 254
        || local.len() > 64
        || local.is_empty()
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&byte))
        || !domain.contains('.')
        || !domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return None;
    }
    Some(format!("{local}@{}", domain.to_ascii_lowercase()))
}

/// validate an already separated mailbox string
fn valid_address(input: &str) -> bool {
    canonical_address(input).is_some()
}

/// validate fixed-length lowercase hexadecimal values
fn valid_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// encode opaque replay and attempt identifiers
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    // output names never contain unsanitized input
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// process one already SMTP-admitted synthetic receipt through the isolated parser
pub(super) async fn process_disposable(db: &ReadinessDatabase) -> io::Result<()> {
    db.verify_fixture().await?;
    let value = disposable_parser(db)?;
    let outcome = value.process_one().await;
    value.close().await;
    outcome.map_err(|_| io::Error::other("disposable ticket email parser flow failed"))
}

/// recover pending codes only against the disposable verified identity provider
pub(super) async fn claim_disposable(
    db: &ReadinessDatabase,
    auth: &FeatureAuth,
    erase: bool,
) -> io::Result<()> {
    db.verify_fixture().await?;
    let value = disposable_parser(db)?;
    let outcome = if erase {
        async {
            let lease = value.begin().await.map_err(|_| ())?;
            let subject = "auth0|fixture-ticket-owner";
            // retain the shared account lock in the same fixture transaction as unclaimed erasure
            let digest = hmac::sign(
                &hmac::Key::new(hmac::HMAC_SHA256, auth.revocation_secret()),
                subject.as_bytes(),
            );
            let digest = digest.as_ref().try_into().map_err(|_| ())?;
            let (first, second) =
                ferry_application::http::application_revocation::subject_authorization_lock_keys(
                    digest,
                );
            value
                .statement(
                    &lease,
                    "SELECT pg_advisory_xact_lock($1,$2)",
                    &[&first, &second],
                )
                .await
                .map_err(|_| ())?;
            value.fence_account_deletion(&lease, auth, subject).await?;
            value.commit(lease).await.map_err(|_| ())
        }
        .await
    } else {
        value.claim_next(auth).await.map_err(|_| ())
    };
    value.close().await;
    outcome.map_err(|_| io::Error::other("disposable ticket email identity flow failed"))
}

/// construct a parser-only fixture without any AWS or identity capability
fn disposable_parser(db: &ReadinessDatabase) -> io::Result<Runtime> {
    let classifier = env::var_os("TICKET_EMAIL_CLASSIFIER")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
        .ok_or_else(|| io::Error::other("missing disposable ticket email classifier"))?;
    Ok(Runtime {
        pool: db.pool(4),
        render_pool: db.pool(1),
        render_slot: Semaphore::new(1),
        render_paused: false,
        receive: false,
        process: true,
        send: false,
        worker: false,
        last_claim: AtomicU64::new(0),
        last_bootstrap: AtomicU64::new(0),
        last_retention: AtomicU64::new(0),
        secret: None,
        replay: secret("TICKET_EMAIL_REPLAY_SECRET")?,
        classifier: Some(classifier),
        parser: Parser::configure("TICKET_EMAIL_PDF_URL", false)?,
        profile: Profile::Fixture,
        development_owner: std::sync::OnceLock::new(),
        outbound: None,
        collectors: Semaphore::new(2),
        claim_spacing: Duration::from_secs(30),
    })
}

/// exercise only a marked disposable mail schema without external effects
pub(super) async fn verify_disposable(db: &ReadinessDatabase) -> io::Result<()> {
    db.verify_fixture().await?;
    let runtime = Runtime {
        pool: db.pool(4),
        render_pool: db.pool(1),
        render_slot: Semaphore::new(1),
        render_paused: false,
        receive: false,
        process: false,
        send: false,
        worker: false,
        last_claim: AtomicU64::new(0),
        last_bootstrap: AtomicU64::new(0),
        last_retention: AtomicU64::new(0),
        secret: None,
        replay: hmac::Key::new(hmac::HMAC_SHA256, &[42; 32]),
        classifier: None,
        parser: None,
        profile: Profile::Fixture,
        development_owner: std::sync::OnceLock::new(),
        outbound: None,
        collectors: Semaphore::new(2),
        claim_spacing: Duration::from_secs(30),
    };
    let exercised=async {
        let address="Fixture@example.test";
        let key=runtime.mailbox_key(address);
        let first=runtime.reserve(430_000).await?.ok_or(Failure::Temporary)?;
        let second=runtime.reserve(430_000).await?.ok_or(Failure::Temporary)?;
        // aggregate head reservations cannot exceed two collectors
        if runtime.reserve(430_000).await?.is_some() {return Err(Failure::Invalid);}
        let original=vec![b'a';420_000];
        let material=runtime.semantic_key(&key,&"a".repeat(64));
        // a prior forward must never suppress the first direct delivery intent
        if !runtime.accept(first,&key,&material,address,&original,false).await?
           || !runtime.accept(second,&key,&material,address,b"direct receipt",true).await?
        {return Err(Failure::Invalid);}
        let counts=runtime.query("SELECT (SELECT count(*) FROM ticket_email_inbox),(SELECT count(*) FROM ticket_email_deliveries)",&[]).await?;
        // exactly one delivery and separate accepted original bytes are committed
        if counts[0].get::<_,i64>(0)!=2 || counts[0].get::<_,i64>(1)!=1 {return Err(Failure::Invalid);}
        runtime.execute("UPDATE ticket_email_inbox SET accepted_at=clock_timestamp()-interval '31 days' WHERE sequence=$1",&[&second]).await?;
        runtime.retention().await?;
        let state=runtime.query("SELECT i.raw IS NULL,i.import_state,d.state FROM ticket_email_inbox i JOIN ticket_email_deliveries d USING(sequence) WHERE i.sequence=$1",&[&second]).await?;
        // purging unfinished payload must terminalize both branches
        if !state[0].get::<_,bool>(0)||state[0].get::<_,&str>(1)!="import_unresolved_expired"
            ||state[0].get::<_,&str>(2)!="delivery_unresolved_expired"
        {return Err(Failure::Invalid);}
        let token=runtime.hash(b"erase-v1",b"fixture");
        runtime.execute("INSERT INTO ticket_email_erase_tokens VALUES ($1,$2,clock_timestamp()+interval '1 minute')",&[&token,&key]).await?;
        let (first_redeem,second_redeem)=futures_util::future::join(runtime.redeem_erase(&token),runtime.redeem_erase(&token)).await;
        first_redeem?;
        second_redeem?;
        let suppressed=runtime.query("SELECT suppressed,address IS NULL,generation FROM ticket_email_mailboxes WHERE key=$1",&[&key]).await?;
        // consume the capability once even when a second redemption waits on the mailbox lock
        if !suppressed[0].get::<_,bool>(0)||!suppressed[0].get::<_,bool>(1)||suppressed[0].get::<_,i64>(2)!=2 {return Err(Failure::Invalid);}
        // simulate the state update of the independently verified re-enable command
        runtime.execute("UPDATE ticket_email_mailboxes SET suppressed=false,address=$2,generation=generation+1 WHERE key=$1",&[&key,&address]).await?;
        let replay_sequence=runtime.reserve(1024).await?.ok_or(Failure::Temporary)?;
        let new_sequence=runtime.reserve(1024).await?.ok_or(Failure::Temporary)?;
        let new_material=runtime.semantic_key(&key,&"b".repeat(64));
        // a known replay and stale erase token cannot suppress fresh generation work
        runtime.redeem_erase(&token).await?;
        if !runtime.accept(replay_sequence,&key,&material,address,b"yet another transit variant",true).await?
            || !runtime.accept(new_sequence,&key,&new_material,address,b"new fixture receipt",true).await?
        {return Err(Failure::Invalid);}
        let current=runtime.query("SELECT count(*) FROM ticket_email_inbox WHERE raw IS NOT NULL",&[]).await?;
        // only the new generation receipt is now held
        if current[0].get::<_,i64>(0)!=1 {return Err(Failure::Invalid);}
        // reserve the same lookup query used by the physical polling adapter
        let attempt="d".repeat(64);
        runtime.execute("UPDATE ticket_email_deliveries SET state='unknown',attempt=$2,next_at=clock_timestamp()-interval '1 second' WHERE sequence=$1",&[&new_sequence,&attempt]).await?;
        let candidates=runtime.query(NEXT_STATUS_SQL,&[]).await?;
        if candidates.len()!=1 || candidates[0].get::<_,i64>(0)!=new_sequence
          || candidates[0].get::<_,String>(1)!=attempt || candidates[0].get::<_,Option<String>>(2).is_some()
          || candidates[0].get::<_,String>(3)!=address || !runtime.query(NEXT_STATUS_SQL,&[]).await?.is_empty()
          {return Err(Failure::Invalid);}
        let delivery=super::ticket_email_forwardemail::Delivery{provider_id:"fixture-provider-id".to_owned(),state:"accepted"};
        runtime.record_delivery_status(new_sequence,&attempt,&delivery).await?;
        let delivered=super::ticket_email_forwardemail::Delivery{provider_id:delivery.provider_id.clone(),state:"delivered"};
        runtime.record_delivery_status(new_sequence,&attempt,&delivered).await?;
        runtime.record_delivery_status(new_sequence,&attempt,&delivery).await?;
        let settled=runtime.query("SELECT state,provider_id FROM ticket_email_deliveries WHERE sequence=$1",&[&new_sequence]).await?;
        // queued evidence cannot downgrade confirmed recipient-server acceptance
        if settled[0].get::<_,&str>(0)!="delivered" || settled[0].get::<_,&str>(1)!="fixture-provider-id" {return Err(Failure::Invalid);}
        runtime.execute("UPDATE ticket_email_deliveries SET state='accepted',updated_at=clock_timestamp()-interval '8 days' WHERE sequence=$1",&[&new_sequence]).await?;
        runtime.execute("UPDATE ticket_email_inbox SET import_state='complete',pdf_image_hold=false,settled_at=clock_timestamp()-interval '8 days',accepted_at=clock_timestamp()-interval '10 days' WHERE sequence=$1",&[&new_sequence]).await?;
        runtime.retention().await?;
        let held=runtime.query("SELECT raw IS NOT NULL FROM ticket_email_inbox WHERE sequence=$1",&[&new_sequence]).await?;
        // deferred provider acceptance remains unresolved even after ordinary purge age
        if !held[0].get::<_,bool>(0) {return Err(Failure::Invalid);}
        runtime.execute("UPDATE ticket_email_inbox SET accepted_at=clock_timestamp()-interval '31 days' WHERE sequence=$1",&[&new_sequence]).await?;
        runtime.retention().await?;
        let expired=runtime.query("SELECT d.state,i.raw IS NULL FROM ticket_email_deliveries d JOIN ticket_email_inbox i USING(sequence) WHERE sequence=$1",&[&new_sequence]).await?;
        // an absent or deferred provider record cannot cause endless polling or a resend
        if expired[0].get::<_,&str>(0)!="delivery_unresolved_expired" || !expired[0].get::<_,bool>(1) {return Err(Failure::Invalid);}
        let lease=runtime.begin().await?;
        runtime.statement(&lease,"SELECT ferry_erase_ticket_email_mailbox($1)",&[&key]).await?;
        runtime.commit(lease).await?;
        runtime.record_delivery_status(new_sequence,&attempt,&delivered).await?;
        let erased=runtime.query("SELECT state FROM ticket_email_deliveries WHERE sequence=$1",&[&new_sequence]).await?;
        // late lookup completion cannot resurrect erased custody
        if erased[0].get::<_,&str>(0)!="erased" {return Err(Failure::Invalid);}
        Ok(())
    }.await;
    runtime.close().await;
    exercised
        .map_err(|_| io::Error::other("disposable ticket email persistence verification failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Two fresh observations must preserve the old rounded provider-call budget.
    #[test]
    fn fresh_uniqueness_preserves_provider_budget() {
        // compare every supported rate using the actual three-second scheduler pulse
        for rate in 1..=30 {
            let previous = (80 / u64::from(rate)).div_ceil(3).max(1) * 3;
            assert!(claim_period(rate).as_secs() * 3 >= previous * 4);
        }
    }

    #[test]
    /// Development custody never grants sending or borrows a fixture profile.
    fn mail_profiles_do_not_share_send_authority() {
        assert!(Profile::Development.allows(true, true, false, true, false));
        assert!(Profile::Development.allows(false, false, false, true, false));
        assert!(!Profile::Development.allows(true, true, false, false, true));
        assert!(!Profile::Development.allows(true, true, true, true, true));
        assert!(Profile::Fixture.allows(true, false, false, false, false));
        assert!(!Profile::Fixture.allows(true, true, true, true, true));
        assert!(!Profile::Disabled.allows(true, true, false, true, true));
        assert!(!Profile::Production { scheduler: false }.allows(true, true, true, true, true));
        assert!(!Profile::Production { scheduler: true }.allows(true, true, true, true, false));
        assert!(Profile::Production { scheduler: true }.allows(true, true, true, true, true));
    }

    #[test]
    /// Numeric qr tickets import as their plain number while qr links stay excluded.
    fn receipt_imports_numeric_qr_as_its_number() {
        assert_eq!(
            import_code("1110002223334445556667"),
            Some("1110002223334445556667")
        );
        assert_eq!(
            import_code("qr:1110002223334445556667"),
            Some("1110002223334445556667")
        );
        assert_eq!(
            import_code("qr:https%3A%2F%2Fexample.test%2Ft%3FVisualID%3D42"),
            None
        );
        assert_eq!(import_code("qr:12345"), None);
        assert_eq!(import_code("qr:"), None);
        assert_eq!(import_code("QR:1110002223334445556667"), None);
    }

    /// generate only synthetic provider routing evidence
    fn receipt(kind: &str, author: &str, mailbox: &str, domain: &str) -> Classified {
        serde_json::from_value(json!({"kind":kind,"author":author,"mailbox":mailbox,"semantic":"a".repeat(64),
            "order":"fixture-order","pdfs":[], "auth":{"version":1,"authserv_id":"mx.cloudflare.net","aligned_from_domain":domain,"dmarc":"pass"}})).unwrap()
    }

    #[test]
    /// separate direct receipt ownership from authenticated forwarded authors
    fn routing_requires_aligned_author_and_exact_mailbox() {
        assert!(
            receipt(
                "direct",
                "Wave2Go@wsdot.wa.gov",
                "Customer@example.test",
                "wsdot.wa.gov"
            )
            .validate(true)
            .is_ok()
        );
        assert!(
            receipt(
                "forwarded",
                "Customer@example.test",
                "Customer@example.test",
                "example.test"
            )
            .validate(true)
            .is_ok()
        );
        assert_eq!(
            receipt(
                "forwarded",
                "Customer@example.test",
                "Other@example.test",
                "example.test"
            )
            .validate(true),
            Err(Failure::Invalid)
        );
        assert_eq!(
            receipt(
                "direct",
                "Spoof@example.test",
                "Customer@example.test",
                "example.test"
            )
            .validate(true),
            Err(Failure::Invalid)
        );
        assert_eq!(
            receipt(
                "direct",
                "Wave2Go@wsdot.wa.gov",
                "Customer@example.test",
                "other.test"
            )
            .validate(true),
            Err(Failure::Invalid)
        );
        assert_eq!(
            receipt("direct", "Wave2Go@wsdot.wa.gov", MAILBOX, "wsdot.wa.gov").validate(true),
            Err(Failure::Invalid)
        );
    }

    #[test]
    /// preserve local part while normalizing domain case
    fn addresses_are_single_conservative_mailboxes() {
        assert_eq!(
            canonical_address("Customer+ferry@Example.test").as_deref(),
            Some("Customer+ferry@example.test")
        );
        // reject ambiguous list syntax and control characters
        for address in [
            "A <a@example.test>",
            "a@example.test,b@example.test",
            "a..b@example.test",
            "a\r\n@example.test",
            "a@-mail.test",
        ] {
            assert!(canonical_address(address).is_none());
        }
    }
}
