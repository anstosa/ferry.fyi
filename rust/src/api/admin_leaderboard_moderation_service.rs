//! database-neutral leaderboard moderation service and exact query projections

extern crate alloc;

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

use super::admin_leaderboard_moderation::{
    AdminLeaderboardCheckin, AdminLeaderboardDeleteResult, AdminLeaderboardEntityKind,
    AdminLeaderboardHiddenResult, AdminLeaderboardMetrics, AdminLeaderboardProfile,
    AdminLeaderboardResetResult, AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
    AdminLeaderboardTerminalPresence,
};

/// exact selected check-in columns and source order
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardCheckinAttribute {
    Id,
    EntityId,
    Kind,
    OccurredAt,
    SailingId,
}

/// exact selected terminal-presence columns and source order
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardPresenceAttribute {
    TerminalId,
    LastCreditedAt,
    ExitedAt,
}

/// exact check-in ordering fields
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardCheckinOrderField {
    OccurredAt,
    Id,
}

/// sole current terminal-presence ordering field
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardPresenceOrderField {
    TerminalId,
}

/// database order direction
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardOrderDirection {
    Ascending,
    Descending,
}

/// exact check-in count selector vocabulary
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AdminLeaderboardCheckinCountQuery<'query> {
    Kind(AdminLeaderboardEntityKind),
    Subject(&'query str),
    DistinctSubject,
    NonEmptySubject,
}

/// exact opted-out profile metric query
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileCountQuery {
    pub opted_out: bool,
}

/// exact subject profile primary-key query
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileByPkQuery<'query> {
    pub subject: &'query str,
}

/// exact subject check-in page query
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdminLeaderboardCheckinsQuery<'query> {
    pub attributes: [AdminLeaderboardCheckinAttribute; 5],
    pub limit: f64,
    pub offset: f64,
    pub order: [(
        AdminLeaderboardCheckinOrderField,
        AdminLeaderboardOrderDirection,
    ); 2],
    pub subject: &'query str,
}

/// exact subject terminal-presence query
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardPresencesQuery<'query> {
    pub attributes: [AdminLeaderboardPresenceAttribute; 3],
    pub order: [(
        AdminLeaderboardPresenceOrderField,
        AdminLeaderboardOrderDirection,
    ); 1],
    pub subject: &'query str,
}

/// persisted profile fields read by the service
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardStoredProfile {
    pub display_name: String,
    pub notifications_enabled: bool,
    pub opted_out: bool,
    pub subject: String,
    pub use_full_name: bool,
    pub verbose_notifications_enabled: bool,
}

/// persisted check-in fields after the database Date ISO adapter
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardStoredCheckin {
    pub entity_id: String,
    pub id: i64,
    pub kind: AdminLeaderboardEntityKind,
    pub occurred_at_iso: String,
    pub sailing_id: Option<String>,
}

/// persisted terminal-presence fields after the database Date ISO adapter
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardStoredPresence {
    pub exited_at_iso: Option<String>,
    pub last_credited_at_iso: Option<String>,
    pub terminal_id: String,
}

/// exact profile find-or-create query inside a transaction
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileFindOrCreate<'query> {
    pub defaults_subject: &'query str,
    pub where_subject: &'query str,
}

/// exact loaded-profile instance update
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileUpdate {
    pub opted_out: bool,
}

/// exact check-in deletion selector
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardCheckinDestroy<'query> {
    Id(&'query str),
    Subject(&'query str),
}

/// exact terminal-presence deletion selector
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardPresenceDestroy<'query> {
    pub subject: &'query str,
}

/// typed read and transaction effects with no live database dependency
///
/// Read adapters must let issued queries settle after consumer drop, and date
/// fields must carry the exact JavaScript `Date.toISOString()` spelling.
pub trait AdminLeaderboardModerationServiceEffects {
    type Error: Send;
    type Transaction: Send;

    /// read one subject profile by its exact primary key
    fn find_profile_by_pk<'effect>(
        &'effect self,
        query: AdminLeaderboardProfileByPkQuery<'effect>,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'effect;

    /// count check-ins through one exact selector
    fn count_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinCountQuery<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect;

    /// read the exact ordered subject check-in page
    fn find_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinsQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send + 'effect;

    /// read the exact ordered subject terminal-presence projection
    fn find_terminal_presences<'effect>(
        &'effect self,
        query: AdminLeaderboardPresencesQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send + 'effect;

    /// count profiles through the exact opted-out selector
    fn count_profiles(
        &self,
        query: AdminLeaderboardProfileCountQuery,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send;

    /// begin one Sequelize-equivalent transaction
    fn begin_leaderboard_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// find or create the loaded profile instance inside the transaction
    fn find_or_create_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        query: AdminLeaderboardProfileFindOrCreate<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardStoredProfile, Self::Error>> + Send + 'effect;

    /// mutate the loaded profile instance and its local opted-out field
    fn update_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        profile: &'effect mut AdminLeaderboardStoredProfile,
        update: AdminLeaderboardProfileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// delete check-ins through one exact transaction selector
    fn destroy_checkins<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardCheckinDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect;

    /// delete subject terminal-presence rows inside the same transaction
    fn destroy_terminal_presences<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardPresenceDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect;

    /// commit one successful transaction callback
    fn commit_leaderboard_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// roll back a failed callback without replacing its original error
    fn rollback_leaderboard_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = ()> + Send;
}

/// read and project one exact subject through the source Promise.all boundary
pub async fn get_leaderboard_subject_state<E: AdminLeaderboardModerationServiceEffects>(
    request: AdminLeaderboardSubjectRequest<'_>,
    effects: &E,
) -> Result<AdminLeaderboardSubjectState, E::Error> {
    let safe_limit = javascript_min(
        javascript_max(javascript_floor(request.limit.unwrap_or(50.0)), 1.0),
        100.0,
    );
    let safe_offset = javascript_max(javascript_floor(request.offset.unwrap_or(0.0)), 0.0);
    // create all four source-order futures before the Promise-all barrier
    let profile = effects.find_profile_by_pk(AdminLeaderboardProfileByPkQuery {
        subject: request.subject,
    });
    let total_checkins =
        effects.count_checkins(AdminLeaderboardCheckinCountQuery::Subject(request.subject));
    let checkins = effects.find_checkins(AdminLeaderboardCheckinsQuery {
        attributes: [
            AdminLeaderboardCheckinAttribute::Id,
            AdminLeaderboardCheckinAttribute::EntityId,
            AdminLeaderboardCheckinAttribute::Kind,
            AdminLeaderboardCheckinAttribute::OccurredAt,
            AdminLeaderboardCheckinAttribute::SailingId,
        ],
        limit: safe_limit,
        offset: safe_offset,
        order: [
            (
                AdminLeaderboardCheckinOrderField::OccurredAt,
                AdminLeaderboardOrderDirection::Descending,
            ),
            (
                AdminLeaderboardCheckinOrderField::Id,
                AdminLeaderboardOrderDirection::Descending,
            ),
        ],
        subject: request.subject,
    });
    let presences = effects.find_terminal_presences(AdminLeaderboardPresencesQuery {
        attributes: [
            AdminLeaderboardPresenceAttribute::TerminalId,
            AdminLeaderboardPresenceAttribute::LastCreditedAt,
            AdminLeaderboardPresenceAttribute::ExitedAt,
        ],
        order: [(
            AdminLeaderboardPresenceOrderField::TerminalId,
            AdminLeaderboardOrderDirection::Ascending,
        )],
        subject: request.subject,
    });
    let (profile, checkins_total, checkins, terminal_presences) =
        join_four_results(profile, total_checkins, checkins, presences).await?;
    Ok(AdminLeaderboardSubjectState {
        checkins: checkins.into_iter().map(project_checkin).collect(),
        checkins_total,
        profile: profile.map(project_profile),
        terminal_presence: terminal_presences
            .into_iter()
            .map(project_presence)
            .collect(),
    })
}

/// read all four aggregate counts through one Promise-all boundary
pub async fn get_leaderboard_metrics<E: AdminLeaderboardModerationServiceEffects>(
    effects: &E,
) -> Result<AdminLeaderboardMetrics, E::Error> {
    // preserve array evaluation order before polling the barrier
    let terminal = effects.count_checkins(AdminLeaderboardCheckinCountQuery::Kind(
        AdminLeaderboardEntityKind::Terminal,
    ));
    let vessel = effects.count_checkins(AdminLeaderboardCheckinCountQuery::Kind(
        AdminLeaderboardEntityKind::Vessel,
    ));
    let participants = effects.count_checkins(AdminLeaderboardCheckinCountQuery::DistinctSubject);
    let opted_out = effects.count_profiles(AdminLeaderboardProfileCountQuery { opted_out: true });
    let (terminal_checkins, vessel_checkins, participants, opted_out_profiles) =
        join_four_results(terminal, vessel, participants, opted_out).await?;
    Ok(AdminLeaderboardMetrics {
        opted_out_profiles,
        participants,
        terminal_checkins,
        vessel_checkins,
    })
}

/// find or create and update one profile inside one transaction
pub async fn set_leaderboard_profile_hidden<E: AdminLeaderboardModerationServiceEffects>(
    subject: &str,
    hidden: bool,
    effects: &mut E,
) -> Result<AdminLeaderboardHiddenResult, E::Error> {
    let mut transaction = effects.begin_leaderboard_transaction().await?;
    let result = set_hidden_in_transaction(subject, hidden, &mut transaction, effects).await;
    // commit only a complete callback body
    match result {
        Ok(result) => {
            effects.commit_leaderboard_transaction(transaction).await?;
            Ok(result)
        }
        Err(error) => {
            effects.rollback_leaderboard_transaction(transaction).await;
            Err(error)
        }
    }
}

/// delete derived inputs and live presence inside one transaction
pub async fn reset_leaderboard_profile<E: AdminLeaderboardModerationServiceEffects>(
    subject: &str,
    effects: &mut E,
) -> Result<AdminLeaderboardResetResult, E::Error> {
    let mut transaction = effects.begin_leaderboard_transaction().await?;
    let result = reset_in_transaction(subject, &mut transaction, effects).await;
    // commit only after both ordered destroys succeed
    match result {
        Ok(result) => {
            effects.commit_leaderboard_transaction(transaction).await?;
            Ok(result)
        }
        Err(error) => {
            effects.rollback_leaderboard_transaction(transaction).await;
            Err(error)
        }
    }
}

/// delete one exact check-in repeat-safely inside one transaction
pub async fn delete_leaderboard_checkin<E: AdminLeaderboardModerationServiceEffects>(
    id: &str,
    effects: &mut E,
) -> Result<AdminLeaderboardDeleteResult, E::Error> {
    let mut transaction = effects.begin_leaderboard_transaction().await?;
    let result = effects
        .destroy_checkins(&mut transaction, AdminLeaderboardCheckinDestroy::Id(id))
        .await;
    // translate the destroy count only after a successful callback
    match result {
        Ok(deleted) => {
            effects.commit_leaderboard_transaction(transaction).await?;
            Ok(AdminLeaderboardDeleteResult {
                deleted: deleted > 0.0,
                id: id.into(),
            })
        }
        Err(error) => {
            effects.rollback_leaderboard_transaction(transaction).await;
            Err(error)
        }
    }
}

/// verify the retained canonical aggregate through the exact nonempty selector
pub async fn rebuild_leaderboard_aggregates<E: AdminLeaderboardModerationServiceEffects>(
    effects: &E,
) -> Result<(), E::Error> {
    effects
        .count_checkins(AdminLeaderboardCheckinCountQuery::NonEmptySubject)
        .await?;
    Ok(())
}

/// apply the source ensure-profile and loaded-instance update sequence
async fn set_hidden_in_transaction<E: AdminLeaderboardModerationServiceEffects>(
    subject: &str,
    hidden: bool,
    transaction: &mut E::Transaction,
    effects: &mut E,
) -> Result<AdminLeaderboardHiddenResult, E::Error> {
    let mut profile = effects
        .find_or_create_profile(
            transaction,
            AdminLeaderboardProfileFindOrCreate {
                defaults_subject: subject,
                where_subject: subject,
            },
        )
        .await?;
    effects
        .update_profile(
            transaction,
            &mut profile,
            AdminLeaderboardProfileUpdate { opted_out: hidden },
        )
        .await?;
    Ok(AdminLeaderboardHiddenResult {
        hidden: profile.opted_out,
        subject: subject.into(),
    })
}

/// preserve check-in deletion before terminal-presence deletion
async fn reset_in_transaction<E: AdminLeaderboardModerationServiceEffects>(
    subject: &str,
    transaction: &mut E::Transaction,
    effects: &mut E,
) -> Result<AdminLeaderboardResetResult, E::Error> {
    let deleted_checkins = effects
        .destroy_checkins(
            transaction,
            AdminLeaderboardCheckinDestroy::Subject(subject),
        )
        .await?;
    effects
        .destroy_terminal_presences(transaction, AdminLeaderboardPresenceDestroy { subject })
        .await?;
    Ok(AdminLeaderboardResetResult {
        deleted_checkins,
        subject: subject.into(),
    })
}

/// project only the five public owner-support profile fields
fn project_profile(row: AdminLeaderboardStoredProfile) -> AdminLeaderboardProfile {
    AdminLeaderboardProfile {
        display_name: row.display_name,
        notifications_enabled: row.notifications_enabled,
        opted_out: row.opted_out,
        use_full_name: row.use_full_name,
        verbose_notifications_enabled: row.verbose_notifications_enabled,
    }
}

/// stringify the integer id and retain the exact selected check-in fields
fn project_checkin(row: AdminLeaderboardStoredCheckin) -> AdminLeaderboardCheckin {
    AdminLeaderboardCheckin {
        entity_id: row.entity_id,
        id: row.id.to_string(),
        kind: row.kind,
        occurred_at: row.occurred_at_iso,
        sailing_id: row.sailing_id,
    }
}

/// project the selected current terminal-presence fields
fn project_presence(row: AdminLeaderboardStoredPresence) -> AdminLeaderboardTerminalPresence {
    AdminLeaderboardTerminalPresence {
        exited_at: row.exited_at_iso,
        last_credited_at: row.last_credited_at_iso,
        terminal_id: row.terminal_id,
    }
}

/// reproduce JavaScript Math.floor without a standard-library math dependency
fn javascript_floor(value: f64) -> f64 {
    const SIGN: u64 = 1 << 63;
    const EXPONENT_MASK: u64 = 0x7ff;
    let bits = value.to_bits();
    let biased_exponent = (bits >> 52) & EXPONENT_MASK;
    // preserve NaN, infinities, and signed zero unchanged
    if biased_exponent == EXPONENT_MASK || value == 0.0 {
        return value;
    }
    let exponent = biased_exponent as i32 - 1023;
    // every nonzero magnitude below one floors to zero or negative one
    if exponent < 0 {
        return if bits & SIGN == 0 { 0.0 } else { -1.0 };
    }
    // binary64 values at this magnitude have no fractional bits
    if exponent >= 52 {
        return value;
    }
    let fractional_mask = (1_u64 << (52 - exponent)) - 1;
    // already integral values retain their exact representation
    if bits & fractional_mask == 0 {
        return value;
    }
    let truncated = f64::from_bits(bits & !fractional_mask);
    // negative truncation moves one integer toward negative infinity
    if bits & SIGN == 0 {
        truncated
    } else {
        truncated - 1.0
    }
}

/// preserve JavaScript Math.max including NaN propagation and positive zero
fn javascript_max(left: f64, right: f64) -> f64 {
    // either NaN makes the source operation NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zero values select positive zero when either operand is positive
    if left == 0.0 && right == 0.0 {
        return 0.0;
    }
    // select the greater nonzero ordered value
    if left > right { left } else { right }
}

/// preserve JavaScript Math.min including NaN propagation and negative zero
fn javascript_min(left: f64, right: f64) -> f64 {
    // either NaN makes the source operation NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zero values select negative zero when either operand is negative
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // select the lesser nonzero ordered value
    if left < right { left } else { right }
}

/// poll four independent reads as one Promise-all-style barrier
async fn join_four_results<A, B, C, D, E>(
    first: impl Future<Output = Result<A, E>>,
    second: impl Future<Output = Result<B, E>>,
    third: impl Future<Output = Result<C, E>>,
    fourth: impl Future<Output = Result<D, E>>,
) -> Result<(A, B, C, D), E> {
    let mut first = pin!(first);
    let mut second = pin!(second);
    let mut third = pin!(third);
    let mut fourth = pin!(fourth);
    let mut one = None;
    let mut two = None;
    let mut three = None;
    let mut four = None;
    poll_fn(|context| {
        // poll every still-pending input before observing a rejection
        let first_poll = one.is_none().then(|| first.as_mut().poll(context));
        let second_poll = two.is_none().then(|| second.as_mut().poll(context));
        let third_poll = three.is_none().then(|| third.as_mut().poll(context));
        let fourth_poll = four.is_none().then(|| fourth.as_mut().poll(context));
        let mut rejection = None;
        // retain each fulfilled result in source order
        if let Some(Poll::Ready(result)) = first_poll {
            match result {
                Ok(value) => one = Some(value),
                Err(error) => rejection = Some(error),
            }
        }
        // retain the second fulfillment or first rejection
        if let Some(Poll::Ready(result)) = second_poll {
            match result {
                Ok(value) => two = Some(value),
                Err(error) if rejection.is_none() => rejection = Some(error),
                Err(_) => {}
            }
        }
        // retain the third fulfillment or first rejection
        if let Some(Poll::Ready(result)) = third_poll {
            match result {
                Ok(value) => three = Some(value),
                Err(error) if rejection.is_none() => rejection = Some(error),
                Err(_) => {}
            }
        }
        // retain the fourth fulfillment or first rejection
        if let Some(Poll::Ready(result)) = fourth_poll {
            match result {
                Ok(value) => four = Some(value),
                Err(error) if rejection.is_none() => rejection = Some(error),
                Err(_) => {}
            }
        }
        // reject after every sibling received this polling opportunity
        if let Some(error) = rejection {
            return Poll::Ready(Err(error));
        }
        match (one.take(), two.take(), three.take(), four.take()) {
            (Some(one), Some(two), Some(three), Some(four)) => {
                Poll::Ready(Ok((one, two, three, four)))
            }
            (waiting_one, waiting_two, waiting_three, waiting_four) => {
                one = waiting_one;
                two = waiting_two;
                three = waiting_three;
                four = waiting_four;
                Poll::Pending
            }
        }
    })
    .await
}
