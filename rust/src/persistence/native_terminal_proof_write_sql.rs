//! Prepared PostgreSQL writes for already locked native terminal proof state.

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_sql::{NativeEnrollmentModelClock, NativeEnrollmentSubject},
};

pub const UPDATE_NATIVE_TERMINAL_EXIT_SQL: &str = concat!(
    "UPDATE \"LeaderboardTerminalPresences\" SET ",
    "\"exitedAt\" = $1, \"lastObservedAt\" = $2, \"updatedAt\" = $3 ",
    "WHERE \"subject\" = $4 AND \"terminalId\" = $5 RETURNING \"id\""
);

pub const INSERT_NATIVE_TERMINAL_CHECKIN_SQL: &str = concat!(
    "INSERT INTO \"LeaderboardCheckins\" (",
    "\"subject\", \"kind\", \"entityId\", \"occurredAt\", \"sailingId\", ",
    "\"createdAt\", \"updatedAt\") VALUES (",
    "$1, 'terminal', $2, $3, NULL, $4, $4) RETURNING \"id\""
);

pub const UPDATE_NATIVE_TERMINAL_ENTRY_SQL: &str = concat!(
    "UPDATE \"LeaderboardTerminalPresences\" SET ",
    "\"exitedAt\" = $1, \"lastCreditedAt\" = $2, ",
    "\"lastObservedAt\" = $3, \"updatedAt\" = $4 ",
    "WHERE \"subject\" = $5 AND \"terminalId\" = $6 RETURNING \"id\""
);

/// Carry one opaque terminal identity without inventing a storage constraint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalProofTerminalId<'a>(&'a str);

impl<'a> NativeTerminalProofTerminalId<'a> {
    /// Preserve the terminal identifier already bound by the locked proof context.
    pub const fn new(value: &'a str) -> Self {
        Self(value)
    }

    /// Return the unchanged text bind.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Name the PostgreSQL type required for each terminal-proof bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWritePostgresType {
    Text,
    TimestampWithTimeZone,
}

/// Preserve semantic ownership and nullability for one positional bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWriteBind<'a> {
    Subject(&'a str),
    TerminalId(&'a str),
    EventAtMilliseconds(i64),
    NullableEventAtMilliseconds(Option<i64>),
    ModelCreatedAtMilliseconds(i64),
    ModelUpdatedAtMilliseconds(i64),
}

impl NativeTerminalProofWriteBind<'_> {
    /// Return the physical PostgreSQL column type for this bind.
    pub const fn postgres_type(self) -> NativeTerminalProofWritePostgresType {
        // text identities are the only non-timestamp values in these plans
        match self {
            Self::Subject(_) | Self::TerminalId(_) => NativeTerminalProofWritePostgresType::Text,
            Self::EventAtMilliseconds(_)
            | Self::NullableEventAtMilliseconds(_)
            | Self::ModelCreatedAtMilliseconds(_)
            | Self::ModelUpdatedAtMilliseconds(_) => {
                NativeTerminalProofWritePostgresType::TimestampWithTimeZone
            }
        }
    }
}

/// Require every prepared write to identify exactly one existing or inserted row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWriteRows {
    ExactlyOne,
}

impl NativeTerminalProofWriteRows {
    /// Accept only one returned primary key from the driver.
    pub const fn accepts(self, actual: usize) -> bool {
        // every plan returns a single PostgreSQL INTEGER identity
        match self {
            Self::ExactlyOne => actual == 1,
        }
    }
}

/// Prevent these writes from being routed outside the already held receipt transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWriteScope {
    CallerHeldReceiptTransaction,
}

/// Couple each exact statement to typed values supplied by the proof service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWritePlan<'a> {
    Exit {
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalProofTerminalId<'a>,
        exited_at: EnrollmentCleanupDateMilliseconds,
        last_observed_at: EnrollmentCleanupDateMilliseconds,
        model_clock: NativeEnrollmentModelClock,
    },
    Checkin {
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalProofTerminalId<'a>,
        occurred_at: EnrollmentCleanupDateMilliseconds,
        model_clock: NativeEnrollmentModelClock,
    },
    Entry {
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalProofTerminalId<'a>,
        exited_at: Option<EnrollmentCleanupDateMilliseconds>,
        last_credited_at: EnrollmentCleanupDateMilliseconds,
        last_observed_at: EnrollmentCleanupDateMilliseconds,
        model_clock: NativeEnrollmentModelClock,
    },
}

impl<'a> NativeTerminalProofWritePlan<'a> {
    /// Return the immutable prepared statement for this write phase.
    pub const fn statement(self) -> &'static str {
        // keep statement selection exhaustive across all proof effects
        match self {
            Self::Exit { .. } => UPDATE_NATIVE_TERMINAL_EXIT_SQL,
            Self::Checkin { .. } => INSERT_NATIVE_TERMINAL_CHECKIN_SQL,
            Self::Entry { .. } => UPDATE_NATIVE_TERMINAL_ENTRY_SQL,
        }
    }

    /// Return the exact typed binds in PostgreSQL placeholder order.
    pub fn binds(self) -> [Option<NativeTerminalProofWriteBind<'a>>; 6] {
        // pad shorter statements with absent values without allocating
        match self {
            Self::Exit {
                subject,
                terminal_id,
                exited_at,
                last_observed_at,
                model_clock,
            } => [
                Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                    exited_at.get(),
                )),
                Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                    last_observed_at.get(),
                )),
                Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                    model_clock.get(),
                )),
                Some(NativeTerminalProofWriteBind::Subject(subject.as_str())),
                Some(NativeTerminalProofWriteBind::TerminalId(
                    terminal_id.as_str(),
                )),
                None,
            ],
            Self::Checkin {
                subject,
                terminal_id,
                occurred_at,
                model_clock,
            } => [
                Some(NativeTerminalProofWriteBind::Subject(subject.as_str())),
                Some(NativeTerminalProofWriteBind::TerminalId(
                    terminal_id.as_str(),
                )),
                Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                    occurred_at.get(),
                )),
                Some(NativeTerminalProofWriteBind::ModelCreatedAtMilliseconds(
                    model_clock.get(),
                )),
                None,
                None,
            ],
            Self::Entry {
                subject,
                terminal_id,
                exited_at,
                last_credited_at,
                last_observed_at,
                model_clock,
            } => [
                Some(NativeTerminalProofWriteBind::NullableEventAtMilliseconds(
                    exited_at.map(EnrollmentCleanupDateMilliseconds::get),
                )),
                Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                    last_credited_at.get(),
                )),
                Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                    last_observed_at.get(),
                )),
                Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                    model_clock.get(),
                )),
                Some(NativeTerminalProofWriteBind::Subject(subject.as_str())),
                Some(NativeTerminalProofWriteBind::TerminalId(
                    terminal_id.as_str(),
                )),
            ],
        }
    }

    /// Return the number of concrete positional binds for this plan.
    pub const fn bind_count(self) -> usize {
        // match each fixed statement's highest placeholder
        match self {
            Self::Exit { .. } => 5,
            Self::Checkin { .. } => 4,
            Self::Entry { .. } => 6,
        }
    }

    /// Require the exact one-row return contract for every phase.
    pub const fn rows(self) -> NativeTerminalProofWriteRows {
        NativeTerminalProofWriteRows::ExactlyOne
    }

    /// Require the original receipt transaction for every phase.
    pub const fn scope(self) -> NativeTerminalProofWriteScope {
        NativeTerminalProofWriteScope::CallerHeldReceiptTransaction
    }
}

/// Build the definitive outside-presence update under the existing lock.
pub const fn native_terminal_exit_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalProofTerminalId<'a>,
    exited_at: EnrollmentCleanupDateMilliseconds,
    last_observed_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeTerminalProofWritePlan<'a> {
    NativeTerminalProofWritePlan::Exit {
        subject,
        terminal_id,
        exited_at,
        last_observed_at,
        model_clock,
    }
}

/// Build the terminal-only check-in insert with a null sailing identity.
pub const fn native_terminal_checkin_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalProofTerminalId<'a>,
    occurred_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeTerminalProofWritePlan<'a> {
    NativeTerminalProofWritePlan::Checkin {
        subject,
        terminal_id,
        occurred_at,
        model_clock,
    }
}

/// Build the credited-presence update under the same held identity.
pub const fn native_terminal_entry_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalProofTerminalId<'a>,
    exited_at: Option<EnrollmentCleanupDateMilliseconds>,
    last_credited_at: EnrollmentCleanupDateMilliseconds,
    last_observed_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeTerminalProofWritePlan<'a> {
    NativeTerminalProofWritePlan::Entry {
        subject,
        terminal_id,
        exited_at,
        last_credited_at,
        last_observed_at,
        model_clock,
    }
}

#[cfg(test)]
#[path = "native_terminal_proof_write_sql_tests.rs"]
mod tests;
