//! Held prepared SQL reads for one owner-selected Ferry user support profile.

use std::{future::Future, task::Poll};

use crate::jobs::alert_metadata_normalization::AlertMetadataJsonObject;

/// Read settings and current notification readiness without exposing a destination.
pub const ADMIN_USER_SUPPORT_SETTINGS_SQL: &str = r#"
SELECT u."appMetadata", u."favoriteRouteIds", u.subject, u."createdAt", u."updatedAt",
  EXISTS (
    SELECT 1 FROM "NotificationInstallations" i
    WHERE i.subject = u.subject AND i."providerProject" = $2
      AND i."expiresAt" > statement_timestamp()
      AND i."targetKind" = 'fcm-token' AND i."targetRejectedAt" IS NULL
  ) AS "hasReadyNotificationDevice"
FROM "UserSettings" u WHERE u.subject = $1;
"#;

/// Preserve every installed `LeaderboardProfile.findByPk` projection column.
pub const ADMIN_USER_SUPPORT_PROFILE_SQL: &str = r#"SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "subject", "useFullName", "verboseNotificationsEnabled", "createdAt", "updatedAt" FROM "LeaderboardProfiles" AS "LeaderboardProfile" WHERE "LeaderboardProfile"."subject" = $1;"#;

/// Preserve the installed total check-in count statement.
pub const ADMIN_USER_SUPPORT_TOTAL_SQL: &str = r#"SELECT count(*) AS "count" FROM "LeaderboardCheckins" AS "LeaderboardCheckin" WHERE "LeaderboardCheckin"."subject" = $1;"#;

/// Preserve the installed terminal check-in count statement.
pub const ADMIN_USER_SUPPORT_TERMINAL_SQL: &str = r#"SELECT count(*) AS "count" FROM "LeaderboardCheckins" AS "LeaderboardCheckin" WHERE "LeaderboardCheckin"."kind" = 'terminal' AND "LeaderboardCheckin"."subject" = $1;"#;

/// Preserve the installed vessel check-in count statement.
pub const ADMIN_USER_SUPPORT_VESSEL_SQL: &str = r#"SELECT count(*) AS "count" FROM "LeaderboardCheckins" AS "LeaderboardCheckin" WHERE "LeaderboardCheckin"."kind" = 'vessel' AND "LeaderboardCheckin"."subject" = $1;"#;

/// Preserve the installed terminal-presence count statement.
pub const ADMIN_USER_SUPPORT_PRESENCE_SQL: &str = r#"SELECT count(*) AS "count" FROM "LeaderboardTerminalPresences" AS "LeaderboardTerminalPresence" WHERE "LeaderboardTerminalPresence"."subject" = $1;"#;

/// Bind one exact Auth0 subject without interpolating it into SQL text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminUserSupportSubjectBind {
    pub subject: String,
}

/// Decode only source fields used by the support response.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportSettingsRow {
    pub app_metadata: AlertMetadataJsonObject,
    pub favorite_route_ids: Vec<String>,
    pub has_ready_notification_device: bool,
}

/// Decode only source fields used by the support response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminUserSupportProfileRow {
    pub automatic_checkins_enabled: bool,
    pub display_name: String,
    pub notifications_enabled: bool,
    pub opted_out: bool,
    pub use_full_name: bool,
    pub verbose_notifications_enabled: bool,
}

/// Retain the six source results after their independent reads settle.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportRows {
    pub settings: Option<AdminUserSupportSettingsRow>,
    pub profile: Option<AdminUserSupportProfileRow>,
    pub total: f64,
    pub terminal: f64,
    pub vessel: f64,
    pub terminal_presence_count: f64,
}

/// Keep each SQL branch distinguishable without exposing driver details.
#[derive(Debug, PartialEq)]
pub enum AdminUserSupportSqlError<E> {
    Settings(E),
    Profile(E),
    Total(E),
    Terminal(E),
    Vessel(E),
    Presence(E),
}

/// One task-owner timestamped completion observed without taking task custody.
#[derive(Debug, PartialEq)]
pub struct AdminUserSupportSettled<T, E> {
    pub completion_sequence: u64,
    pub output: Result<T, E>,
}

/// One retained SQL receipt with owner-assigned monotonic completion order.
pub trait StartedAdminUserSupportRead {
    type Output;
    type Error;

    /// Observe the completed value and its unique owner-side sequence.
    fn settle(
        self,
    ) -> impl Future<Output = AdminUserSupportSettled<Self::Output, Self::Error>> + Send;
}

/// One independent SQL capability used by exactly one support read branch.
pub trait AdminUserSupportSqlTransport: Send {
    type Error: Send + 'static;

    /// Read the complete installed settings row and decode only support fields.
    fn read_settings(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportSettingsRow>, Self::Error>> + Send;

    /// Read the complete installed profile row and decode only support fields.
    fn read_profile(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportProfileRow>, Self::Error>> + Send;

    /// Read one installed aggregate count.
    fn read_count(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send;
}

/// Runtime custody starts and retains every SQL operation independently.
pub trait AdminUserSupportSqlTaskOwner {
    type Transport: AdminUserSupportSqlTransport + 'static;
    type Read<T: Send + 'static>: StartedAdminUserSupportRead<
            Output = T,
            Error = AdminUserSupportSqlError<
                <Self::Transport as AdminUserSupportSqlTransport>::Error,
            >,
        > + Send;

    /// Obtain one driver capability without checking out shared state early.
    fn transport(&mut self) -> Self::Transport;

    /// Transfer one actual read into retained execution custody.
    ///
    /// Every completed task receives one process-owner monotonic sequence before
    /// its observer can become ready; sequences must be unique across this group.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<
                T,
                AdminUserSupportSqlError<<Self::Transport as AdminUserSupportSqlTransport>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Read<T>;
}

/// Start all six source reads before observing any one receipt.
pub async fn read_admin_user_support<O: AdminUserSupportSqlTaskOwner>(
    owner: &mut O,
    subject: &str,
) -> Result<
    AdminUserSupportRows,
    AdminUserSupportSqlError<<O::Transport as AdminUserSupportSqlTransport>::Error>,
> {
    let mut settings_transport = owner.transport();
    let settings_bind = subject_bind(subject);
    let settings = owner.issue(async move {
        settings_transport
            .read_settings(ADMIN_USER_SUPPORT_SETTINGS_SQL, settings_bind)
            .await
            .map_err(AdminUserSupportSqlError::Settings)
    });

    let mut profile_transport = owner.transport();
    let profile_bind = subject_bind(subject);
    let profile = owner.issue(async move {
        profile_transport
            .read_profile(ADMIN_USER_SUPPORT_PROFILE_SQL, profile_bind)
            .await
            .map_err(AdminUserSupportSqlError::Profile)
    });

    let mut total_transport = owner.transport();
    let total_bind = subject_bind(subject);
    let total = owner.issue(async move {
        total_transport
            .read_count(ADMIN_USER_SUPPORT_TOTAL_SQL, total_bind)
            .await
            .map_err(AdminUserSupportSqlError::Total)
    });

    let mut terminal_transport = owner.transport();
    let terminal_bind = subject_bind(subject);
    let terminal = owner.issue(async move {
        terminal_transport
            .read_count(ADMIN_USER_SUPPORT_TERMINAL_SQL, terminal_bind)
            .await
            .map_err(AdminUserSupportSqlError::Terminal)
    });

    let mut vessel_transport = owner.transport();
    let vessel_bind = subject_bind(subject);
    let vessel = owner.issue(async move {
        vessel_transport
            .read_count(ADMIN_USER_SUPPORT_VESSEL_SQL, vessel_bind)
            .await
            .map_err(AdminUserSupportSqlError::Vessel)
    });

    let mut presence_transport = owner.transport();
    let presence_bind = subject_bind(subject);
    let presence = owner.issue(async move {
        presence_transport
            .read_count(ADMIN_USER_SUPPORT_PRESENCE_SQL, presence_bind)
            .await
            .map_err(AdminUserSupportSqlError::Presence)
    });

    let (settings, profile, total, terminal, vessel, terminal_presence_count) =
        join_six_started_reads(
            settings.settle(),
            profile.settle(),
            total.settle(),
            terminal.settle(),
            vessel.settle(),
            presence.settle(),
        )
        .await?;
    Ok(AdminUserSupportRows {
        settings,
        profile,
        total,
        terminal,
        vessel,
        terminal_presence_count,
    })
}

/// Copy one subject into a transport-owned bind.
fn subject_bind(subject: &str) -> AdminUserSupportSubjectBind {
    AdminUserSupportSubjectBind {
        subject: subject.to_owned(),
    }
}

/// Observe six retained receipts with `Promise.all` first-rejection behavior.
async fn join_six_started_reads<A, B, C, D, F, G, E>(
    first: impl Future<Output = AdminUserSupportSettled<A, E>>,
    second: impl Future<Output = AdminUserSupportSettled<B, E>>,
    third: impl Future<Output = AdminUserSupportSettled<C, E>>,
    fourth: impl Future<Output = AdminUserSupportSettled<D, E>>,
    fifth: impl Future<Output = AdminUserSupportSettled<F, E>>,
    sixth: impl Future<Output = AdminUserSupportSettled<G, E>>,
) -> Result<(A, B, C, D, F, G), E> {
    let mut first = std::pin::pin!(first);
    let mut second = std::pin::pin!(second);
    let mut third = std::pin::pin!(third);
    let mut fourth = std::pin::pin!(fourth);
    let mut fifth = std::pin::pin!(fifth);
    let mut sixth = std::pin::pin!(sixth);
    let mut first_output = None;
    let mut second_output = None;
    let mut third_output = None;
    let mut fourth_output = None;
    let mut fifth_output = None;
    let mut sixth_output = None;
    std::future::poll_fn(|context| {
        let mut first_error = None::<(u64, E)>;
        macro_rules! poll_branch {
            ($future:ident, $output:ident) => {
                // never poll one completed branch again
                if $output.is_none() {
                    match $future.as_mut().poll(context) {
                        Poll::Ready(AdminUserSupportSettled {
                            completion_sequence: _,
                            output: Ok(value),
                        }) => $output = Some(value),
                        Poll::Ready(AdminUserSupportSettled {
                            completion_sequence,
                            output: Err(error),
                        }) => {
                            // keep the first actual rejection among all ready observers
                            if first_error
                                .as_ref()
                                .is_none_or(|(sequence, _)| completion_sequence < *sequence)
                            {
                                first_error = Some((completion_sequence, error));
                            }
                        }
                        Poll::Pending => {}
                    }
                }
            };
        }
        poll_branch!(first, first_output);
        poll_branch!(second, second_output);
        poll_branch!(third, third_output);
        poll_branch!(fourth, fourth_output);
        poll_branch!(fifth, fifth_output);
        poll_branch!(sixth, sixth_output);
        // reject only after observing every receipt ready in this executor turn
        if let Some((_, error)) = first_error {
            return Poll::Ready(Err(error));
        }
        // publish only after every successful value is retained
        if first_output.is_some()
            && second_output.is_some()
            && third_output.is_some()
            && fourth_output.is_some()
            && fifth_output.is_some()
            && sixth_output.is_some()
        {
            return Poll::Ready(Ok((
                first_output.take().expect("checked first output"),
                second_output.take().expect("checked second output"),
                third_output.take().expect("checked third output"),
                fourth_output.take().expect("checked fourth output"),
                fifth_output.take().expect("checked fifth output"),
                sixth_output.take().expect("checked sixth output"),
            )));
        }
        Poll::Pending
    })
    .await
}
