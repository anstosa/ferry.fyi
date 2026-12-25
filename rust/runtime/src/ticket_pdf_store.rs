//! Bound accepted receipt custody inside caller-owned intake transactions.

use tokio_postgres::Client;

const MAIL_HOLD: [i64; 3] = [24 * 1024 * 1024, 24, 10];
const GLOBAL_LIMIT: [i64; 3] = [4 * 1024 * 1024 * 1024, 32_768, 8_192];
const OWNER_LIMIT: [i64; 3] = [128 * 1024 * 1024, 256, 128];
const MAX_PRIOR_HOLDS: i64 = GLOBAL_LIMIT[0] / MAIL_HOLD[0];
const QUOTA_LOCK: &str = "SELECT pg_advisory_xact_lock(1179011401, 82)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StoreError {
    Quota,
    Unavailable,
}

/// Hide query and customer details from caller-visible errors.
impl From<tokio_postgres::Error> for StoreError {
    // project every database failure to a stable opaque outcome
    fn from(_: tokio_postgres::Error) -> Self {
        Self::Unavailable
    }
}

/// Serialize only capacity increases after taking the caller's ownership locks.
async fn lock_quota(client: &Client) -> Result<(), StoreError> {
    client.query_one(QUOTA_LOCK, &[]).await?;
    Ok(())
}

/// Reject new intake until every previously accepted live receipt has a hold.
async fn require_prepared_cohort(client: &Client) -> Result<(), StoreError> {
    let missing: bool = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM ticket_email_inbox
              WHERE NOT pdf_image_hold AND raw IS NOT NULL
              AND import_state IN ('queued','processing'))",
            &[],
        )
        .await?
        .try_get(0)?;
    // preserve accepted custody instead of consuming its capacity with new work
    if missing {
        return Err(StoreError::Unavailable);
    }
    Ok(())
}

/// Sum any remaining legacy page counters and holds at the owner and global boundaries.
async fn require_room(client: &Client, mailbox: &str, extra: [i64; 3]) -> Result<(), StoreError> {
    let row = client
        .query_one(
            "WITH documents AS (
                SELECT coalesce(sum(total_bytes),0) AS bytes,
                    coalesce(sum(page_count),0) AS pages, count(*) AS docs,
                    coalesce(sum(total_bytes) FILTER (WHERE owned),0) AS owner_bytes,
                    coalesce(sum(page_count) FILTER (WHERE owned),0) AS owner_pages,
                    count(*) FILTER (WHERE owned) AS owner_docs
                FROM (
                    SELECT total_bytes,page_count,
                        mailbox=$1 AS owned
                    FROM ticket_pdf_documents
                ) d
             ), holds AS (
                SELECT count(*) AS global_count, count(*) FILTER (WHERE mailbox=$1) AS owner_count
                FROM ticket_email_inbox WHERE pdf_image_hold
             )
             SELECT bytes, pages, docs, owner_bytes, owner_pages, owner_docs,
                global_count, owner_count FROM documents CROSS JOIN holds",
            &[&mailbox],
        )
        .await?;
    let holds: i64 = row.try_get(6)?;
    let owner_holds: i64 = row.try_get(7)?;
    // enforce bytes, pages and document ceilings simultaneously
    for (index, prospective) in extra.into_iter().enumerate() {
        let committed: i64 = row.try_get(index)?;
        let owner_committed: i64 = row.try_get(index + 3)?;
        // a hold protects the worst-case image output of one receipt
        if committed + MAIL_HOLD[index] * holds + prospective > GLOBAL_LIMIT[index]
            || owner_committed + MAIL_HOLD[index] * owner_holds + prospective > OWNER_LIMIT[index]
        {
            return Err(StoreError::Quota);
        }
    }
    Ok(())
}

/// Reserve one receipt's processing hold before the same transaction acknowledges raw mail.
pub(super) async fn reserve_email(client: &Client, mailbox: &str) -> Result<(), StoreError> {
    lock_quota(client).await?;
    require_prepared_cohort(client).await?;
    require_room(client, mailbox, MAIL_HOLD).await
}

/// Protect every pre-upgrade receipt before enabling new acceptance or rendering.
pub(super) async fn prepare_prior_cohort(client: &Client) -> Result<(), StoreError> {
    // use the same admission mutex as the native raw-receipt writer
    client
        .query_one("SELECT pg_advisory_xact_lock(1179011401, 81)", &[])
        .await?;
    let count: i64 = client
        .query_one(
            "SELECT count(*) FROM ticket_email_inbox
             WHERE raw IS NOT NULL AND import_state IN ('queued','processing')",
            &[],
        )
        .await?
        .try_get(0)?;
    // refuse an oversized cohort before taking any mailbox or inbox row locks
    if count > MAX_PRIOR_HOLDS {
        return Err(StoreError::Quota);
    }
    // stable mailbox then inbox order matches canonical erasure
    client
        .query(
            "SELECT m.key FROM ticket_email_mailboxes m
             WHERE EXISTS (SELECT 1 FROM ticket_email_inbox i WHERE i.mailbox=m.key
               AND i.raw IS NOT NULL AND i.import_state IN ('queued','processing'))
             ORDER BY m.key FOR UPDATE OF m",
            &[],
        )
        .await?;
    client
        .query(
            "SELECT i.sequence FROM ticket_email_inbox i
             WHERE raw IS NOT NULL AND import_state IN ('queued','processing')
             ORDER BY mailbox, sequence FOR UPDATE",
            &[],
        )
        .await?;
    lock_quota(client).await?;
    // count the entire cohort as held to prove capacity before adding any hold
    let room: bool = client
        .query_one(
            "WITH holds AS (
                 SELECT mailbox,count(*) AS n FROM ticket_email_inbox
                 WHERE raw IS NOT NULL AND import_state IN ('queued','processing')
                 GROUP BY mailbox
             ), documents AS (
                 SELECT mailbox,sum(total_bytes) AS bytes,sum(page_count) AS pages,count(*) AS docs
                 FROM ticket_pdf_documents GROUP BY mailbox
             ), global AS (
                 SELECT (SELECT coalesce(sum(n),0)::bigint FROM holds) AS n,
                     (SELECT coalesce(sum(bytes),0)::bigint FROM documents) AS bytes,
                     (SELECT coalesce(sum(pages),0)::bigint FROM documents) AS pages,
                     (SELECT coalesce(sum(docs),0)::bigint FROM documents) AS docs
             )
             SELECT bytes+n*$1 <= $4 AND pages+n*$2 <= $5 AND docs+n*$3 <= $6
                AND NOT EXISTS (
                    SELECT FROM holds h LEFT JOIN documents d USING (mailbox)
                    WHERE coalesce(d.bytes,0)+h.n*$1 > $7
                       OR coalesce(d.pages,0)+h.n*$2 > $8
                       OR coalesce(d.docs,0)+h.n*$3 > $9
                ) FROM global",
            &[
                &MAIL_HOLD[0],
                &MAIL_HOLD[1],
                &MAIL_HOLD[2],
                &GLOBAL_LIMIT[0],
                &GLOBAL_LIMIT[1],
                &GLOBAL_LIMIT[2],
                &OWNER_LIMIT[0],
                &OWNER_LIMIT[1],
                &OWNER_LIMIT[2],
            ],
        )
        .await?
        .try_get(0)?;
    // never use raw expiry or a partial reservation as proof of sufficient room
    if !room {
        return Err(StoreError::Quota);
    }
    client
        .execute(
            "UPDATE ticket_email_inbox SET pdf_image_hold=true
             WHERE NOT pdf_image_hold AND raw IS NOT NULL
             AND import_state IN ('queued','processing')",
            &[],
        )
        .await?;
    require_prepared_cohort(client).await
}
