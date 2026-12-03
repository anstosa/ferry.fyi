//! Source-owned anonymous ad event accounting and persisted click navigation.

use std::future::Future;

/// Preserve the source row lock and strict expiration predicate.
pub const CLAIM_EXPOSURE_SQL: &str = r#"SELECT "businessDate", "businessHour", "campaignId", "clickClaimed", "expiresAt", "opportunityClaimed", "placementKey", "servable", "servedClaimed", "tokenHash", "viewableClaimed", "createdAt", "updatedAt" FROM "AdMeasurementExposures" AS "AdMeasurementExposure" WHERE "AdMeasurementExposure"."expiresAt" > $1 AND "AdMeasurementExposure"."tokenHash" = $2 FOR UPDATE;"#;
/// Atomically increment the source hourly and daily opportunity counters.
pub const INCREMENT_PLACEMENT_SQL: &str = r#"WITH hourly AS (
       INSERT INTO "AdPlacementHourlyMetrics"
         ("businessDate", "businessHour", "placementKey", "opportunityCount")
       VALUES ($1, $2, $3, 1)
       ON CONFLICT ("businessDate", "businessHour", "placementKey") DO UPDATE
       SET "opportunityCount" = "AdPlacementHourlyMetrics"."opportunityCount" + 1
       RETURNING 1
     )
     INSERT INTO "AdPlacementDailyMetrics"
      ("businessDate", "placementKey", "opportunityCount")
     VALUES ($1, $3, 1)
     ON CONFLICT ("businessDate", "placementKey") DO UPDATE
     SET "opportunityCount" = "AdPlacementDailyMetrics"."opportunityCount" + 1"#;
/// Increment the exact source daily campaign counters.
pub const INCREMENT_CAMPAIGN_SQL: &str = r#"INSERT INTO "AdCampaignDailyMetrics"
      ("businessDate", "campaignId", "opportunityCount", "servedCount", "viewableCount", "clickCount")
     VALUES ($1, $2, $3, $4, $5, $6)
     ON CONFLICT ("businessDate", "campaignId") DO UPDATE SET
       "opportunityCount" = "AdCampaignDailyMetrics"."opportunityCount" + EXCLUDED."opportunityCount",
       "servedCount" = "AdCampaignDailyMetrics"."servedCount" + EXCLUDED."servedCount",
       "viewableCount" = "AdCampaignDailyMetrics"."viewableCount" + EXCLUDED."viewableCount",
       "clickCount" = "AdCampaignDailyMetrics"."clickCount" + EXCLUDED."clickCount""#;
/// Read the immutable persisted campaign destination before the measurement transaction.
pub const CLICK_DESTINATION_SQL: &str =
    r#"SELECT "id", "targetUrl" FROM "AdCampaigns" AS "AdCampaign" WHERE "AdCampaign"."id" = $1;"#;

/// Non-string events can pass the controller's String(event) gate but fail strict source comparisons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimEvent {
    Opportunity,
    Served,
    Viewable,
    Click,
    Other,
}

/// Keep the exact locked exposure row for event decisions and the source dirty update.
pub struct ClaimExposure {
    pub business_date: String,
    pub business_hour: i16,
    pub campaign_id: Option<String>,
    pub click_claimed: bool,
    pub opportunity_claimed: bool,
    pub placement_key: String,
    pub servable: bool,
    pub served_claimed: bool,
    pub token_hash: String,
    pub viewable_claimed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CampaignIncrement {
    pub business_date: String,
    pub campaign_id: String,
    pub opportunity: u8,
    pub served: u8,
    pub viewable: u8,
    pub click: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClaimField {
    Opportunity,
    Click,
    Served,
    Viewable,
}

impl ClaimField {
    /// Return only fixed quoted source column names.
    const fn column(self) -> &'static str {
        match self {
            Self::Opportunity => r#""opportunityClaimed""#,
            Self::Click => r#""clickClaimed""#,
            Self::Served => r#""servedClaimed""#,
            Self::Viewable => r#""viewableClaimed""#,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct ClaimUpdate {
    pub sql: String,
    pub true_values: usize,
    pub model_time_millis: i64,
    pub token_hash: String,
}

/// Render dirty fields in source object insertion order, followed by Sequelize updatedAt.
fn update_sql(fields: &[ClaimField], time: i64, hash: String) -> ClaimUpdate {
    use std::fmt::Write;
    let mut sql = String::from(r#"UPDATE "AdMeasurementExposures" SET "#);
    // each dirty flag is true and never interpolated into SQL
    for (index, field) in fields.iter().enumerate() {
        write!(sql, "{}=${},", field.column(), index + 1).expect("String writes");
    }
    write!(
        sql,
        r#""updatedAt"=${} WHERE "tokenHash" = ${}"#,
        fields.len() + 1,
        fields.len() + 2
    )
    .expect("String writes");
    ClaimUpdate {
        sql,
        true_values: fields.len(),
        model_time_millis: time,
        token_hash: hash,
    }
}

/// Hold the complete event transaction on one admitted connection.
pub trait AdClaimTransaction: Send {
    type Error: Send;

    /// Hash the actual submitted exposure token through the future native crypto port.
    fn token_hash(&mut self, token: &str) -> Result<String, Self::Error>;

    /// Read one matching, nonexpired, locked model.
    fn lock_exposure<'a>(
        &'a mut self,
        sql: &'static str,
        now_millis: i64,
        hash: &'a str,
    ) -> impl Future<Output = Result<Option<ClaimExposure>, Self::Error>> + Send + 'a;

    /// Increment the stored exposure's placement buckets, not caller values.
    fn increment_placement<'a>(
        &'a mut self,
        sql: &'static str,
        business_date: &'a str,
        business_hour: i16,
        placement_key: &'a str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Apply one exact source campaign delta in the same transaction.
    fn increment_campaign(
        &mut self,
        sql: &'static str,
        increment: CampaignIncrement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Sample Sequelize model-managed time for every source instance update invocation.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Persist the exact dirty fields on the same locked model.
    fn update_claim(
        &mut self,
        update: ClaimUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Commit once without replay.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Retire ambiguous commit state without blind rollback.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Roll back callback failures.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Retire failed rollback state.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

#[derive(Debug, PartialEq)]
pub enum ClaimCallbackFailure<E> {
    IncoherentRow,
    Hash(E),
    Lock(E),
    Placement(E),
    Campaign(E),
    Update(E),
}
#[derive(Debug, PartialEq)]
pub enum ClaimRollback<E> {
    Complete,
    Failed { error: E, retirement: Result<(), E> },
}
#[derive(Debug, PartialEq)]
pub enum AdClaimError<E> {
    Begin(E),
    Callback {
        cause: ClaimCallbackFailure<E>,
        rollback: ClaimRollback<E>,
    },
    Commit {
        error: E,
        retirement: Result<(), E>,
    },
}

pub trait AdClaimTransport: Send {
    type Error: Send;
    type Transaction: AdClaimTransaction<Error = Self::Error>;

    /// Sample default Date before the source environment and prefix gates.
    fn source_now_millis(&mut self) -> i64;
    /// Preserve the exact raw environment string (only literal false disables).
    fn measurement_enabled_value(&mut self) -> Option<String>;
    /// Open one transaction; the driver retires a failed beginning.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
}

/// Persist one source event callback; an event can roll into served exactly once.
async fn claim_callback<T: AdClaimTransaction>(
    transaction: &mut T,
    token: &str,
    event: ClaimEvent,
    expected_campaign: Option<&str>,
    now: i64,
) -> Result<(), ClaimCallbackFailure<T::Error>> {
    let hash = transaction
        .token_hash(token)
        .map_err(ClaimCallbackFailure::Hash)?;
    let Some(exposure) = transaction
        .lock_exposure(CLAIM_EXPOSURE_SQL, now, &hash)
        .await
        .map_err(ClaimCallbackFailure::Lock)?
    else {
        return Ok(());
    };
    // the locked primary-key predicate must never return another exposure
    if exposure.token_hash != hash {
        return Err(ClaimCallbackFailure::IncoherentRow);
    }
    // only a nonempty expected campaign guards the locked row
    if expected_campaign
        .filter(|value| !value.is_empty())
        .is_some_and(|value| exposure.campaign_id.as_deref() != Some(value))
    {
        return Ok(());
    }
    let mut fields = Vec::new();
    if event == ClaimEvent::Opportunity {
        // repeated opportunities do not alter aggregates or flags
        if exposure.opportunity_claimed {
            return Ok(());
        }
        transaction
            .increment_placement(
                INCREMENT_PLACEMENT_SQL,
                &exposure.business_date,
                exposure.business_hour,
                &exposure.placement_key,
            )
            .await
            .map_err(ClaimCallbackFailure::Placement)?;
        // source increments a campaign opportunity even when not servable
        if let Some(id) = exposure.campaign_id.as_ref().filter(|id| !id.is_empty()) {
            transaction
                .increment_campaign(
                    INCREMENT_CAMPAIGN_SQL,
                    CampaignIncrement {
                        business_date: exposure.business_date.clone(),
                        campaign_id: id.clone(),
                        opportunity: 1,
                        served: 0,
                        viewable: 0,
                        click: 0,
                    },
                )
                .await
                .map_err(ClaimCallbackFailure::Campaign)?;
        }
        fields.push(ClaimField::Opportunity);
    } else {
        // all non-opportunity events require the locked servable campaign
        let Some(id) = exposure
            .campaign_id
            .as_ref()
            .filter(|id| exposure.servable && !id.is_empty())
        else {
            return Ok(());
        };
        let already_claimed = match event {
            ClaimEvent::Served => exposure.served_claimed,
            ClaimEvent::Viewable => exposure.viewable_claimed,
            _ => exposure.click_claimed,
        };
        if already_claimed {
            return Ok(());
        }
        let fill_served = !exposure.served_claimed;
        transaction
            .increment_campaign(
                INCREMENT_CAMPAIGN_SQL,
                CampaignIncrement {
                    business_date: exposure.business_date.clone(),
                    campaign_id: id.clone(),
                    opportunity: 0,
                    served: u8::from(fill_served),
                    viewable: u8::from(event == ClaimEvent::Viewable),
                    click: u8::from(event == ClaimEvent::Click),
                },
            )
            .await
            .map_err(ClaimCallbackFailure::Campaign)?;
        // keep object spread order and omit unchanged Sequelize fields
        if event == ClaimEvent::Click {
            fields.push(ClaimField::Click);
        }
        if fill_served {
            fields.push(ClaimField::Served);
        }
        if event == ClaimEvent::Viewable {
            fields.push(ClaimField::Viewable);
        }
    }
    // Sequelize save samples its model clock even when no fields are dirty
    let model_time = transaction.model_timestamp_millis();
    // an admitted non-string event can increment zero deltas with no dirty flags
    if !fields.is_empty() {
        let update = update_sql(&fields, model_time, exposure.token_hash);
        transaction
            .update_claim(update)
            .await
            .map_err(ClaimCallbackFailure::Update)?;
    }
    Ok(())
}

/// Execute one source claim under the environment guard and exact transaction lifecycle.
pub async fn claim_ad_exposure<T: AdClaimTransport>(
    transport: &mut T,
    token: &str,
    event: ClaimEvent,
    expected_campaign: Option<&str>,
) -> Result<(), AdClaimError<T::Error>> {
    let now = transport.source_now_millis();
    // the kill switch compares literally, then the prefix guard short-circuits
    if transport.measurement_enabled_value().as_deref() == Some("false")
        || !token.starts_with("adx_")
    {
        return Ok(());
    }
    let mut transaction = transport.begin().await.map_err(AdClaimError::Begin)?;
    // retain precommit rollback terminal independently from the source error
    if let Err(cause) = claim_callback(&mut transaction, token, event, expected_campaign, now).await
    {
        let rollback = match transaction.rollback().await {
            Ok(()) => ClaimRollback::Complete,
            Err(error) => ClaimRollback::Failed {
                error,
                retirement: transaction.discard_failed_rollback().await,
            },
        };
        return Err(AdClaimError::Callback { cause, rollback });
    }
    // commit ambiguity is never interpreted as safe to replay
    if let Err(error) = transaction.commit().await {
        return Err(AdClaimError::Commit {
            error,
            retirement: transaction.discard_failed_commit().await,
        });
    }
    Ok(())
}

pub trait AdClickTransport: AdClaimTransport {
    /// Read only the exact source persisted destination columns.
    fn destination<'a>(
        &'a mut self,
        sql: &'static str,
        campaign: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'a;
    /// Retain the informational measurement failure and its transaction terminal without exposing submitted token.
    fn warn_measurement_failure(&mut self, error: &AdClaimError<Self::Error>);
}

/// Match the source's UUID-shaped campaign identifier without normalizing case.
fn valid_campaign_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    // all fixed positions must be hyphens and all others hexadecimal
    bytes.iter().enumerate().all(|(index, value)| match index {
        8 | 13 | 18 | 23 => *value == b'-',
        14 => (b'1'..=b'5').contains(value),
        19 => matches!(value.to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b'),
        _ => value.is_ascii_hexdigit(),
    })
}

/// Resolve the persisted URL before measuring; measurement failure never changes navigation.
pub async fn resolve_ad_click<T: AdClickTransport>(
    transport: &mut T,
    campaign: &str,
    token: &str,
) -> Result<Option<String>, T::Error> {
    // invalid UUIDs do not touch storage or measurement
    if !valid_campaign_id(campaign) {
        return Ok(None);
    }
    let Some(destination) = transport
        .destination(CLICK_DESTINATION_SQL, campaign)
        .await?
        .filter(|url| url.starts_with("https://"))
    else {
        return Ok(None);
    };
    // source explicitly continues navigation after any informational claim failure
    if let Err(error) = claim_ad_exposure(transport, token, ClaimEvent::Click, Some(campaign)).await
    {
        transport.warn_measurement_failure(&error);
    }
    Ok(Some(destination))
}

/// One source operation with only the validated route inputs retained in task custody.
pub enum AdAccountingOperation {
    Claim { token: String, event: ClaimEvent },
    ResolveClick { campaign: String, token: String },
}

/// Preserve independent accounting and navigation outcomes.
#[derive(Debug, PartialEq)]
pub enum AdAccountingOutcome<E> {
    Claim(Result<(), AdClaimError<E>>),
    ResolveClick(Result<Option<String>, E>),
}

pub trait AdAccountingTerminal<E>: Send {
    /// Publish the terminal result independently of response observation.
    fn retain_terminal(&mut self, result: &AdAccountingOutcome<E>);
}

pub trait AdAccountingTaskOwner {
    type Transport: AdClickTransport + 'static;
    type Terminal: AdAccountingTerminal<<Self::Transport as AdClaimTransport>::Error> + 'static;
    type Receipt: Future<Output = AdAccountingOutcome<<Self::Transport as AdClaimTransport>::Error>>
        + Send;

    /// Obtain the held transport without performing effects.
    fn transport(&self) -> Self::Transport;
    /// Reserve an independent terminal evidence owner.
    fn terminal(&self) -> Self::Terminal;
    /// Retain the admitted operation until terminal even if its observer drops.
    fn issue(
        &self,
        operation: impl Future<
            Output = AdAccountingOutcome<<Self::Transport as AdClaimTransport>::Error>,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one validated source operation into runtime custody.
pub fn start_ad_accounting<O: AdAccountingTaskOwner>(
    owner: &O,
    operation: AdAccountingOperation,
) -> O::Receipt {
    let mut transport = owner.transport();
    let mut terminal = owner.terminal();
    owner.issue(async move {
        let result = match operation {
            AdAccountingOperation::Claim { token, event } => AdAccountingOutcome::Claim(
                claim_ad_exposure(&mut transport, &token, event, None).await,
            ),
            AdAccountingOperation::ResolveClick { campaign, token } => {
                AdAccountingOutcome::ResolveClick(
                    resolve_ad_click(&mut transport, &campaign, &token).await,
                )
            }
        };
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "ad_exposure_claim_tests.rs"]
mod tests;
