//! Driver-free transactions for automatic leaderboard receipt and config pruning.

pub const JAVASCRIPT_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const JAVASCRIPT_DATE_LIMIT_MS: i64 = 8_640_000_000_000_000;

/// Name every database call whose failure has distinct transaction behavior.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupPersistencePhase {
    Begin,
    ReadReceiptDatabaseClock,
    DeleteReceipts,
    LockTerminalConfigs,
    SelectCurrentTerminalConfig,
    DeleteTerminalConfigs,
    Commit,
}

/// Preserve fail-closed validation performed after database decoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupPolicyError {
    InvalidDatabaseClock,
    InvalidTerminalConfigGeneration,
}

/// Keep driver failures separate from fixed policy failures.
#[derive(Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupPersistenceError<E> {
    Driver {
        phase: AutomaticLeaderboardCleanupPersistencePhase,
        source: E,
    },
    Policy(AutomaticLeaderboardCleanupPolicyError),
}

/// Represent the exact accepted database-clock projection from the Node code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptDatabaseClock {
    DateMilliseconds(i64),
    MissingOrInvalid,
}

/// Name ordered statement parameters without choosing a PostgreSQL crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupBindType {
    TimestampMilliseconds,
    CurrentGeneration,
}

/// Couple one SQL statement with its ordered bind contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupStatement {
    pub binds: &'static [AutomaticLeaderboardCleanupBindType],
    pub sql: &'static str,
}

/// Read PostgreSQL transaction time once inside receipt pruning.
pub const READ_RECEIPT_DATABASE_CLOCK: AutomaticLeaderboardCleanupStatement =
    AutomaticLeaderboardCleanupStatement {
        binds: &[],
        sql: "SELECT CURRENT_TIMESTAMP AS \"dbNow\"",
    };

/// Delete all receipts at or before the transaction-stable database time.
pub const DELETE_EXPIRED_AUTOMATIC_RECEIPTS: AutomaticLeaderboardCleanupStatement =
    AutomaticLeaderboardCleanupStatement {
        binds: &[AutomaticLeaderboardCleanupBindType::TimestampMilliseconds],
        sql: "DELETE FROM \"LeaderboardAutomaticCandidateReceipts\" WHERE \"expiresAt\" <= $1",
    };

/// Serialize current-generation selection and pruning exactly as the Node source does.
pub const LOCK_AUTOMATIC_TERMINAL_CONFIGS: AutomaticLeaderboardCleanupStatement =
    AutomaticLeaderboardCleanupStatement {
        binds: &[],
        sql: "LOCK TABLE \"LeaderboardAutomaticTerminalConfigs\" IN EXCLUSIVE MODE",
    };

/// Select the numerically greatest durable generation while holding the table lock.
pub const SELECT_CURRENT_AUTOMATIC_TERMINAL_CONFIG: AutomaticLeaderboardCleanupStatement =
    AutomaticLeaderboardCleanupStatement {
        binds: &[],
        sql: "SELECT \"configGeneration\" FROM \"LeaderboardAutomaticTerminalConfigs\" ORDER BY \"configGeneration\" DESC LIMIT 1",
    };

/// Delete only elapsed generations strictly older than the locked current generation.
pub const DELETE_RETAINED_AUTOMATIC_TERMINAL_CONFIGS: AutomaticLeaderboardCleanupStatement =
    AutomaticLeaderboardCleanupStatement {
        binds: &[
            AutomaticLeaderboardCleanupBindType::CurrentGeneration,
            AutomaticLeaderboardCleanupBindType::TimestampMilliseconds,
        ],
        sql: "DELETE FROM \"LeaderboardAutomaticTerminalConfigs\" WHERE \"configGeneration\" < $1 AND \"retainUntil\" <= $2",
    };

/// Expose only operations required by the two current managed transactions.
pub trait AutomaticLeaderboardCleanupDatabase {
    type Error;

    /// Start one default managed transaction.
    fn begin(&mut self) -> Result<(), Self::Error>;

    /// Read `CURRENT_TIMESTAMP` as a decoded database date inside the transaction.
    fn read_receipt_database_clock(&mut self) -> Result<ReceiptDatabaseClock, Self::Error>;

    /// Delete the inclusive receipt-expiry scope using the prior clock value.
    fn delete_receipts_expiring_at_or_before(&mut self, db_now_ms: i64)
    -> Result<u64, Self::Error>;

    /// Acquire the mandatory exclusive terminal-config table lock.
    fn lock_terminal_configs_exclusive(&mut self) -> Result<(), Self::Error>;

    /// Select the descending greatest terminal-config generation under the lock.
    fn select_current_terminal_config_generation(&mut self) -> Result<Option<i64>, Self::Error>;

    /// Delete elapsed generations strictly below the selected current generation.
    fn delete_retained_terminal_configs_before_current(
        &mut self,
        current_generation: i64,
        retain_through_ms: i64,
    ) -> Result<u64, Self::Error>;

    /// Commit the successful callback result.
    fn commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back after a callback or policy failure.
    fn rollback(&mut self) -> Result<(), Self::Error>;
}

/// Prune receipts using one transaction-stable PostgreSQL clock value.
pub fn prune_expired_automatic_receipts<D: AutomaticLeaderboardCleanupDatabase>(
    database: &mut D,
) -> Result<u64, AutomaticLeaderboardCleanupPersistenceError<D::Error>> {
    database.begin().map_err(
        |source| AutomaticLeaderboardCleanupPersistenceError::Driver {
            phase: AutomaticLeaderboardCleanupPersistencePhase::Begin,
            source,
        },
    )?;
    let clock = match database.read_receipt_database_clock() {
        Ok(clock) => clock,
        Err(source) => {
            return rollback_driver_failure(
                database,
                AutomaticLeaderboardCleanupPersistencePhase::ReadReceiptDatabaseClock,
                source,
            );
        }
    };
    // reject missing or invalid dates, including finite integers outside Date's time clip
    let db_now_ms = match clock {
        ReceiptDatabaseClock::DateMilliseconds(value)
            if (-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&value) =>
        {
            value
        }
        ReceiptDatabaseClock::DateMilliseconds(_) | ReceiptDatabaseClock::MissingOrInvalid => {
            return rollback_policy_failure(
                database,
                AutomaticLeaderboardCleanupPolicyError::InvalidDatabaseClock,
            );
        }
    };
    let deleted = match database.delete_receipts_expiring_at_or_before(db_now_ms) {
        Ok(deleted) => deleted,
        Err(source) => {
            return rollback_driver_failure(
                database,
                AutomaticLeaderboardCleanupPersistencePhase::DeleteReceipts,
                source,
            );
        }
    };
    database.commit().map_err(
        |source| AutomaticLeaderboardCleanupPersistenceError::Driver {
            phase: AutomaticLeaderboardCleanupPersistencePhase::Commit,
            source,
        },
    )?;
    Ok(deleted)
}

/// Prune elapsed non-current terminal configs under the mandatory exclusive lock.
pub fn prune_automatic_terminal_configs<D: AutomaticLeaderboardCleanupDatabase>(
    database: &mut D,
    retain_through_ms: i64,
) -> Result<u64, AutomaticLeaderboardCleanupPersistenceError<D::Error>> {
    database.begin().map_err(
        |source| AutomaticLeaderboardCleanupPersistenceError::Driver {
            phase: AutomaticLeaderboardCleanupPersistencePhase::Begin,
            source,
        },
    )?;
    // the lock cannot be disabled or bypassed before current-generation selection
    if let Err(source) = database.lock_terminal_configs_exclusive() {
        return rollback_driver_failure(
            database,
            AutomaticLeaderboardCleanupPersistencePhase::LockTerminalConfigs,
            source,
        );
    }
    let current = match database.select_current_terminal_config_generation() {
        Ok(current) => current,
        Err(source) => {
            return rollback_driver_failure(
                database,
                AutomaticLeaderboardCleanupPersistencePhase::SelectCurrentTerminalConfig,
                source,
            );
        }
    };
    // an empty store commits without changing readiness or issuing a delete
    let Some(current_generation) = current else {
        database.commit().map_err(|source| {
            AutomaticLeaderboardCleanupPersistenceError::Driver {
                phase: AutomaticLeaderboardCleanupPersistencePhase::Commit,
                source,
            }
        })?;
        return Ok(0);
    };
    // mirror the positive JavaScript-safe generation normalization
    if current_generation <= 0 || !javascript_safe_integer(current_generation) {
        return rollback_policy_failure(
            database,
            AutomaticLeaderboardCleanupPolicyError::InvalidTerminalConfigGeneration,
        );
    }
    let deleted = match database
        .delete_retained_terminal_configs_before_current(current_generation, retain_through_ms)
    {
        Ok(deleted) => deleted,
        Err(source) => {
            return rollback_driver_failure(
                database,
                AutomaticLeaderboardCleanupPersistencePhase::DeleteTerminalConfigs,
                source,
            );
        }
    };
    database.commit().map_err(
        |source| AutomaticLeaderboardCleanupPersistenceError::Driver {
            phase: AutomaticLeaderboardCleanupPersistencePhase::Commit,
            source,
        },
    )?;
    Ok(deleted)
}

/// Match `Number.isSafeInteger` for already integral driver values.
const fn javascript_safe_integer(value: i64) -> bool {
    value >= -JAVASCRIPT_MAX_SAFE_INTEGER && value <= JAVASCRIPT_MAX_SAFE_INTEGER
}

/// Roll back a managed-transaction callback failure and preserve its original error.
fn rollback_driver_failure<D: AutomaticLeaderboardCleanupDatabase, T>(
    database: &mut D,
    phase: AutomaticLeaderboardCleanupPersistencePhase,
    source: D::Error,
) -> Result<T, AutomaticLeaderboardCleanupPersistenceError<D::Error>> {
    // Sequelize ignores rollback failure here and rethrows the callback error
    let _ = database.rollback();
    Err(AutomaticLeaderboardCleanupPersistenceError::Driver { phase, source })
}

/// Roll back a fixed validation failure without exposing rollback diagnostics.
fn rollback_policy_failure<D: AutomaticLeaderboardCleanupDatabase, T>(
    database: &mut D,
    error: AutomaticLeaderboardCleanupPolicyError,
) -> Result<T, AutomaticLeaderboardCleanupPersistenceError<D::Error>> {
    // Sequelize ignores rollback failure here and preserves the callback error
    let _ = database.rollback();
    Err(AutomaticLeaderboardCleanupPersistenceError::Policy(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG_MIGRATION: &str = include_str!(
        "../../../server/migrations/20260817000100-create-leaderboard-automatic-terminal-configs.js"
    );
    const CONFIG_MODEL: &str =
        include_str!("../../../server/models/LeaderboardAutomaticTerminalConfig.ts");
    const CONFIG_SOURCE: &str =
        include_str!("../../../server/services/leaderboardAutomaticNativeConfig.ts");
    const RECEIPT_FK_MIGRATION: &str = include_str!(
        "../../../server/migrations/20260817000800-restrict-automatic-receipt-enrollment-deletion.js"
    );
    const RECEIPT_MIGRATION: &str = include_str!(
        "../../../server/migrations/20260817000300-create-leaderboard-automatic-candidate-receipts.js"
    );
    const RECEIPT_MODEL: &str =
        include_str!("../../../server/models/LeaderboardAutomaticCandidateReceipt.ts");
    const RECEIPT_SOURCE: &str =
        include_str!("../../../server/services/leaderboardAutomaticCandidateReceipts.ts");

    // prove receipt pruning reads and reuses one database clock inside its transaction
    #[test]
    fn receipt_pruning_uses_one_transaction_stable_clock() {
        let mut database = FakeDatabase {
            clock: ReceiptDatabaseClock::DateMilliseconds(1_800_000_000_000),
            receipt_delete_count: 4,
            ..FakeDatabase::default()
        };
        assert_eq!(prune_expired_automatic_receipts(&mut database), Ok(4));
        assert_eq!(
            database.calls,
            vec![
                Call::Begin,
                Call::ReadReceiptClock,
                Call::DeleteReceipts(1_800_000_000_000),
                Call::Commit,
            ]
        );
        assert!(RECEIPT_SOURCE.contains("SELECT CURRENT_TIMESTAMP AS \"dbNow\""));
        assert!(RECEIPT_SOURCE.contains("where: { expiresAt: { [Op.lte]: dbNow } }"));
    }

    // prove missing or unsafe clocks roll back before the receipt delete
    #[test]
    fn invalid_receipt_clock_rolls_back_without_delete() {
        let clocks = [
            ReceiptDatabaseClock::MissingOrInvalid,
            ReceiptDatabaseClock::DateMilliseconds(-JAVASCRIPT_DATE_LIMIT_MS - 1),
            ReceiptDatabaseClock::DateMilliseconds(JAVASCRIPT_DATE_LIMIT_MS + 1),
            ReceiptDatabaseClock::DateMilliseconds(JAVASCRIPT_MAX_SAFE_INTEGER + 1),
        ];
        // cover both Node clock validation branches
        for clock in clocks {
            let mut database = FakeDatabase {
                clock,
                ..FakeDatabase::default()
            };
            assert_eq!(
                prune_expired_automatic_receipts(&mut database),
                Err(AutomaticLeaderboardCleanupPersistenceError::Policy(
                    AutomaticLeaderboardCleanupPolicyError::InvalidDatabaseClock
                ))
            );
            assert_eq!(
                database.calls,
                vec![Call::Begin, Call::ReadReceiptClock, Call::Rollback]
            );
        }
    }

    // the exact positive and negative finite Date endpoints are still valid
    #[test]
    fn receipt_clock_accepts_exact_date_endpoints() {
        // assert the accepted inclusive range does not shrink on either side
        for endpoint in [-JAVASCRIPT_DATE_LIMIT_MS, JAVASCRIPT_DATE_LIMIT_MS] {
            let mut database = FakeDatabase {
                clock: ReceiptDatabaseClock::DateMilliseconds(endpoint),
                ..FakeDatabase::default()
            };
            assert_eq!(prune_expired_automatic_receipts(&mut database), Ok(0));
            assert_eq!(
                database.calls,
                vec![
                    Call::Begin,
                    Call::ReadReceiptClock,
                    Call::DeleteReceipts(endpoint),
                    Call::Commit,
                ]
            );
        }
    }

    // prove callback failure preserves its phase and ignores rollback failure like Sequelize
    #[test]
    fn receipt_delete_failure_preserves_original_error() {
        let mut database = FakeDatabase {
            fail_at: Some(AutomaticLeaderboardCleanupPersistencePhase::DeleteReceipts),
            rollback_fails: true,
            ..FakeDatabase::default()
        };
        assert_eq!(
            prune_expired_automatic_receipts(&mut database),
            Err(AutomaticLeaderboardCleanupPersistenceError::Driver {
                phase: AutomaticLeaderboardCleanupPersistencePhase::DeleteReceipts,
                source: "delete receipts failed",
            })
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
        assert!(!database.calls.contains(&Call::Commit));
    }

    // prove commit failure is returned without inventing a post-commit rollback
    #[test]
    fn receipt_commit_failure_is_not_rolled_back() {
        let mut database = FakeDatabase {
            fail_at: Some(AutomaticLeaderboardCleanupPersistencePhase::Commit),
            ..FakeDatabase::default()
        };
        assert_eq!(
            prune_expired_automatic_receipts(&mut database),
            Err(AutomaticLeaderboardCleanupPersistenceError::Driver {
                phase: AutomaticLeaderboardCleanupPersistencePhase::Commit,
                source: "commit failed",
            })
        );
        assert_eq!(database.calls.last(), Some(&Call::Commit));
        assert!(!database.calls.contains(&Call::Rollback));
    }

    // prove config pruning cannot select or delete before its exclusive lock
    #[test]
    fn terminal_config_pruning_locks_then_selects_then_deletes() {
        let mut database = FakeDatabase {
            current_generation: Some(5),
            terminal_config_delete_count: 2,
            ..FakeDatabase::default()
        };
        assert_eq!(
            prune_automatic_terminal_configs(&mut database, 1_800_000_000_000),
            Ok(2)
        );
        assert_eq!(
            database.calls,
            vec![
                Call::Begin,
                Call::LockTerminalConfigs,
                Call::SelectCurrentTerminalConfig,
                Call::DeleteTerminalConfigs {
                    current_generation: 5,
                    retain_through_ms: 1_800_000_000_000,
                },
                Call::Commit,
            ]
        );
        assert!(
            CONFIG_SOURCE
                .contains("LOCK TABLE \"LeaderboardAutomaticTerminalConfigs\" IN EXCLUSIVE MODE")
        );
        assert!(CONFIG_SOURCE.contains("order: [[\"configGeneration\", \"DESC\"]]"));
    }

    // prove an empty config store commits without a delete or readiness mutation
    #[test]
    fn empty_terminal_config_store_commits_without_delete() {
        let mut database = FakeDatabase::default();
        assert_eq!(prune_automatic_terminal_configs(&mut database, 7), Ok(0));
        assert_eq!(
            database.calls,
            vec![
                Call::Begin,
                Call::LockTerminalConfigs,
                Call::SelectCurrentTerminalConfig,
                Call::Commit,
            ]
        );
    }

    // prove lock failure rolls back before current selection and cannot be bypassed
    #[test]
    fn terminal_config_lock_failure_closes_later_operations() {
        let mut database = FakeDatabase {
            current_generation: Some(5),
            fail_at: Some(AutomaticLeaderboardCleanupPersistencePhase::LockTerminalConfigs),
            ..FakeDatabase::default()
        };
        assert_eq!(
            prune_automatic_terminal_configs(&mut database, 7),
            Err(AutomaticLeaderboardCleanupPersistenceError::Driver {
                phase: AutomaticLeaderboardCleanupPersistencePhase::LockTerminalConfigs,
                source: "lock terminal configs failed",
            })
        );
        assert_eq!(
            database.calls,
            vec![Call::Begin, Call::LockTerminalConfigs, Call::Rollback]
        );
    }

    // prove invalid current generation rolls back without risking current-row deletion
    #[test]
    fn invalid_current_generation_rolls_back_before_delete() {
        let mut database = FakeDatabase {
            current_generation: Some(0),
            ..FakeDatabase::default()
        };
        assert_eq!(
            prune_automatic_terminal_configs(&mut database, 7),
            Err(AutomaticLeaderboardCleanupPersistenceError::Policy(
                AutomaticLeaderboardCleanupPolicyError::InvalidTerminalConfigGeneration
            ))
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::DeleteTerminalConfigs { .. }))
        );
    }

    // prove SQL keeps the current generation and applies retainUntil inclusively
    #[test]
    fn config_delete_scope_is_strict_generation_and_inclusive_retention() {
        assert!(
            CONFIG_SOURCE.contains("[Op.lt]: configGenerationNumber(current.configGeneration)")
        );
        assert!(CONFIG_SOURCE.contains("retainUntil: { [Op.lte]: now }"));
        assert!(
            DELETE_RETAINED_AUTOMATIC_TERMINAL_CONFIGS
                .sql
                .contains("\"configGeneration\" < $1")
        );
        assert!(
            DELETE_RETAINED_AUTOMATIC_TERMINAL_CONFIGS
                .sql
                .contains("\"retainUntil\" <= $2")
        );
        assert_eq!(
            DELETE_RETAINED_AUTOMATIC_TERMINAL_CONFIGS.binds,
            &[
                AutomaticLeaderboardCleanupBindType::CurrentGeneration,
                AutomaticLeaderboardCleanupBindType::TimestampMilliseconds,
            ]
        );
    }

    // prove current schema and policy guards remain aligned with both adapters
    #[test]
    fn statements_match_models_migrations_and_retention_guards() {
        assert!(RECEIPT_MODEL.contains("tableName: \"LeaderboardAutomaticCandidateReceipts\""));
        assert!(RECEIPT_MODEL.contains("expiresAt: { allowNull: false, type: DataTypes.DATE }"));
        assert!(RECEIPT_MIGRATION.contains("leaderboard_automatic_receipts_retention"));
        assert!(RECEIPT_FK_MIGRATION.contains("onDelete: \"RESTRICT\""));
        assert!(CONFIG_MODEL.contains("tableName: \"LeaderboardAutomaticTerminalConfigs\""));
        assert!(CONFIG_MODEL.contains("retainUntil: { allowNull: false, type: DataTypes.DATE }"));
        assert!(CONFIG_MIGRATION.contains("reject premature pruning"));
        assert!(CONFIG_MIGRATION.contains("IF CURRENT_TIMESTAMP < OLD.\"retainUntil\" THEN"));
        assert_eq!(READ_RECEIPT_DATABASE_CLOCK.binds, &[]);
        assert_eq!(LOCK_AUTOMATIC_TERMINAL_CONFIGS.binds, &[]);
        assert_eq!(SELECT_CURRENT_AUTOMATIC_TERMINAL_CONFIG.binds, &[]);
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Begin,
        ReadReceiptClock,
        DeleteReceipts(i64),
        LockTerminalConfigs,
        SelectCurrentTerminalConfig,
        DeleteTerminalConfigs {
            current_generation: i64,
            retain_through_ms: i64,
        },
        Commit,
        Rollback,
    }

    #[derive(Debug)]
    struct FakeDatabase {
        calls: Vec<Call>,
        clock: ReceiptDatabaseClock,
        current_generation: Option<i64>,
        fail_at: Option<AutomaticLeaderboardCleanupPersistencePhase>,
        receipt_delete_count: u64,
        rollback_fails: bool,
        terminal_config_delete_count: u64,
    }

    impl Default for FakeDatabase {
        /// Construct a successful empty database transaction double.
        fn default() -> Self {
            Self {
                calls: Vec::new(),
                clock: ReceiptDatabaseClock::DateMilliseconds(1_700_000_000_000),
                current_generation: None,
                fail_at: None,
                receipt_delete_count: 0,
                rollback_fails: false,
                terminal_config_delete_count: 0,
            }
        }
    }

    impl FakeDatabase {
        /// Return a stable phase-specific fake driver error when requested.
        fn fail(
            &self,
            phase: AutomaticLeaderboardCleanupPersistencePhase,
        ) -> Result<(), &'static str> {
            // each fake call can fail at only one declared phase
            if self.fail_at == Some(phase) {
                let message = match phase {
                    AutomaticLeaderboardCleanupPersistencePhase::Begin => "begin failed",
                    AutomaticLeaderboardCleanupPersistencePhase::ReadReceiptDatabaseClock => {
                        "read receipt clock failed"
                    }
                    AutomaticLeaderboardCleanupPersistencePhase::DeleteReceipts => {
                        "delete receipts failed"
                    }
                    AutomaticLeaderboardCleanupPersistencePhase::LockTerminalConfigs => {
                        "lock terminal configs failed"
                    }
                    AutomaticLeaderboardCleanupPersistencePhase::SelectCurrentTerminalConfig => {
                        "select current terminal config failed"
                    }
                    AutomaticLeaderboardCleanupPersistencePhase::DeleteTerminalConfigs => {
                        "delete terminal configs failed"
                    }
                    AutomaticLeaderboardCleanupPersistencePhase::Commit => "commit failed",
                };
                return Err(message);
            }
            Ok(())
        }
    }

    impl AutomaticLeaderboardCleanupDatabase for FakeDatabase {
        type Error = &'static str;

        /// Record transaction start and apply its scripted result.
        fn begin(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Begin);
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::Begin)
        }

        /// Record the transaction-clock read and return its scripted value.
        fn read_receipt_database_clock(&mut self) -> Result<ReceiptDatabaseClock, Self::Error> {
            self.calls.push(Call::ReadReceiptClock);
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::ReadReceiptDatabaseClock)?;
            Ok(self.clock)
        }

        /// Record the exact inclusive receipt threshold and return its fake count.
        fn delete_receipts_expiring_at_or_before(
            &mut self,
            db_now_ms: i64,
        ) -> Result<u64, Self::Error> {
            self.calls.push(Call::DeleteReceipts(db_now_ms));
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::DeleteReceipts)?;
            Ok(self.receipt_delete_count)
        }

        /// Record mandatory exclusive-lock acquisition and apply its scripted result.
        fn lock_terminal_configs_exclusive(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::LockTerminalConfigs);
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::LockTerminalConfigs)
        }

        /// Record descending current-generation selection under the lock.
        fn select_current_terminal_config_generation(
            &mut self,
        ) -> Result<Option<i64>, Self::Error> {
            self.calls.push(Call::SelectCurrentTerminalConfig);
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::SelectCurrentTerminalConfig)?;
            Ok(self.current_generation)
        }

        /// Record the strict generation and inclusive retention delete thresholds.
        fn delete_retained_terminal_configs_before_current(
            &mut self,
            current_generation: i64,
            retain_through_ms: i64,
        ) -> Result<u64, Self::Error> {
            self.calls.push(Call::DeleteTerminalConfigs {
                current_generation,
                retain_through_ms,
            });
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::DeleteTerminalConfigs)?;
            Ok(self.terminal_config_delete_count)
        }

        /// Record commit without inventing rollback on commit failure.
        fn commit(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Commit);
            self.fail(AutomaticLeaderboardCleanupPersistencePhase::Commit)
        }

        /// Record rollback and optionally prove its failure is ignored.
        fn rollback(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Rollback);
            // expose rollback failure only to the managed-transaction compatibility helper
            if self.rollback_fails {
                return Err("rollback failed");
            }
            Ok(())
        }
    }
}
