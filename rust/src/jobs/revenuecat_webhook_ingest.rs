//! Transactional ingestion of verified RevenueCat webhook envelopes.

use super::revenuecat_event_reconciliation::{
    REVENUECAT_PROVIDER_PROJECT_KEY, RevenueCatEnvironment, RevenueCatWebhookAcknowledgement,
    RevenueCatWebhookIngested, RevenueCatWebhookStatus,
};

/// Preserve one parser-approved custom UUID in canonical lowercase form.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ParsedRevenueCatAppUserId(String);

impl ParsedRevenueCatAppUserId {
    /// Apply the existing parser's custom UUID v4 boundary without parsing raw JSON.
    pub fn from_parser_boundary(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        // the parser accepts only the fixed UUID text width and separators
        if bytes.len() != 36
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return None;
        }
        // version and variant remain fixed by the parser allowlist
        if bytes[14] != b'4' || !matches!(bytes[19].to_ascii_lowercase(), b'8'..=b'b') {
            return None;
        }
        // every non-separator byte must be hexadecimal ASCII
        if bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| !matches!(index, 8 | 13 | 18 | 23) && !byte.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self(value.to_ascii_lowercase()))
    }

    /// Borrow the canonical customer lookup key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Carry only the privacy-minimal envelope already accepted by the raw parser.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedRevenueCatWebhookEnvelope {
    app_id: Option<String>,
    app_user_ids: Vec<ParsedRevenueCatAppUserId>,
    environment: RevenueCatEnvironment,
    event_id: String,
    event_timestamp_ms: i64,
    event_type: String,
}

impl ParsedRevenueCatWebhookEnvelope {
    /// Normalize parser-approved app IDs with the source Set-then-sort behavior.
    pub fn from_parser_boundary(
        app_id: Option<String>,
        app_user_ids: impl IntoIterator<Item = String>,
        environment: RevenueCatEnvironment,
        event_id: String,
        event_timestamp_ms: i64,
        event_type: String,
    ) -> Option<Self> {
        let mut parsed = Vec::new();
        // raw invalid IDs are excluded before this typed ingestion boundary
        for value in app_user_ids {
            parsed.push(ParsedRevenueCatAppUserId::from_parser_boundary(&value)?);
        }
        parsed.sort();
        parsed.dedup();
        Some(Self {
            app_id,
            app_user_ids: parsed,
            environment,
            event_id,
            event_timestamp_ms,
            event_type,
        })
    }

    /// Borrow the canonical sorted unique customer targets.
    pub fn app_user_ids(&self) -> &[ParsedRevenueCatAppUserId] {
        &self.app_user_ids
    }
}

/// Preserve the lowercase SHA-256 body identity produced after byte verification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookBodyHash(String);

impl RevenueCatWebhookBodyHash {
    /// Accept only the exact lowercase SHA-256 hexadecimal representation.
    pub fn from_sha256_hex(value: &str) -> Option<Self> {
        // the route hash helper returns sixty-four lowercase hex characters
        if value.len() != 64
            || !value
                .as_bytes()
                .iter()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return None;
        }
        Some(Self(value.to_owned()))
    }

    /// Borrow the exact persisted collision identity.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Bind one durable event to the fixed provider project.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookIngestKey<'a> {
    pub event_id: &'a str,
    pub provider_project_key: &'static str,
}

/// Preserve all source defaults evaluated before find-or-create.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NewRevenueCatWebhookEvent<'a> {
    pub app_id: Option<&'a str>,
    pub body_hash: &'a str,
    pub environment: RevenueCatEnvironment,
    pub event_id: &'a str,
    pub event_timestamp_ms: i64,
    pub event_type: &'a str,
    pub next_attempt_at_ms: i64,
    pub processed_at_ms: Option<i64>,
    pub provider_project_key: &'static str,
    pub status: RevenueCatWebhookStatus,
}

/// Return the stored body identity and whether this transaction created the row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookFindOrCreate {
    pub body_hash: String,
    pub created: bool,
}

/// Carry a known internal customer without provider aliases or profile data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatKnownCustomer {
    pub customer_id: String,
}

/// Preserve target values created after requesting a reconcile generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NewRevenueCatWebhookTarget<'a> {
    pub customer_id: &'a str,
    pub environment: RevenueCatEnvironment,
    pub event_id: &'a str,
    pub provider_project_key: &'static str,
    pub required_generation: &'a str,
}

/// Expose only calls made inside the current managed transaction.
pub trait RevenueCatWebhookIngestTransaction {
    type Error;

    /// Open one transaction before evaluating inbox state.
    fn begin(&mut self) -> Result<(), Self::Error>;
    /// Read the wall clock at each source `new Date` expression.
    fn now_epoch_milliseconds(&mut self) -> i64;
    /// Find or create by event ID and fixed provider-project key.
    fn find_or_create_event(
        &mut self,
        key: RevenueCatWebhookIngestKey<'_>,
        defaults: NewRevenueCatWebhookEvent<'_>,
    ) -> Result<RevenueCatWebhookFindOrCreate, Self::Error>;
    /// Resolve one parser-approved alias to an internal customer.
    fn find_customer(
        &mut self,
        app_user_id: &ParsedRevenueCatAppUserId,
    ) -> Result<Option<RevenueCatKnownCustomer>, Self::Error>;
    /// Request one durable generation inside this same transaction.
    fn request_reconcile_generation(
        &mut self,
        customer: &RevenueCatKnownCustomer,
        environment: RevenueCatEnvironment,
        provider_project_key: &'static str,
    ) -> Result<String, Self::Error>;
    /// Create one target after its required generation exists.
    fn create_event_target(
        &mut self,
        target: NewRevenueCatWebhookTarget<'_>,
    ) -> Result<(), Self::Error>;
    /// Commit after every known target is created.
    fn commit(&mut self) -> Result<(), Self::Error>;
    /// Roll back a callback or policy failure before commit initiation.
    fn rollback(&mut self) -> Result<(), Self::Error>;
}

/// Name every driver boundary whose callback failure triggers rollback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookIngestPhase {
    Begin,
    FindOrCreateEvent,
    FindCustomer,
    RequestReconcileGeneration,
    CreateEventTarget,
    Commit,
}

/// Keep a body collision distinct from driver failures and unsafe replay.
#[derive(Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookIngestError<E> {
    Driver {
        phase: RevenueCatWebhookIngestPhase,
        source: E,
    },
    BodyHashCollision,
}

/// Ingest one verified envelope atomically without acknowledging the request.
pub fn ingest_revenuecat_webhook<D: RevenueCatWebhookIngestTransaction>(
    database: &mut D,
    envelope: &ParsedRevenueCatWebhookEnvelope,
    body_hash: &RevenueCatWebhookBodyHash,
) -> Result<RevenueCatWebhookIngested, RevenueCatWebhookIngestError<D::Error>> {
    database
        .begin()
        .map_err(|source| RevenueCatWebhookIngestError::Driver {
            phase: RevenueCatWebhookIngestPhase::Begin,
            source,
        })?;
    let next_attempt_at_ms = database.now_epoch_milliseconds();
    // zero-target events are terminal at creation with a separate timestamp
    let processed_at_ms = if envelope.app_user_ids.is_empty() {
        Some(database.now_epoch_milliseconds())
    } else {
        None
    };
    let status = if envelope.app_user_ids.is_empty() {
        RevenueCatWebhookStatus::Succeeded
    } else {
        RevenueCatWebhookStatus::Pending
    };
    let key = RevenueCatWebhookIngestKey {
        event_id: &envelope.event_id,
        provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY,
    };
    let stored = match database.find_or_create_event(
        key,
        NewRevenueCatWebhookEvent {
            app_id: envelope.app_id.as_deref(),
            body_hash: body_hash.as_str(),
            environment: envelope.environment,
            event_id: &envelope.event_id,
            event_timestamp_ms: envelope.event_timestamp_ms,
            event_type: &envelope.event_type,
            next_attempt_at_ms,
            processed_at_ms,
            provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY,
            status,
        },
    ) {
        Ok(stored) => stored,
        Err(source) => {
            return rollback_driver_failure(
                database,
                RevenueCatWebhookIngestPhase::FindOrCreateEvent,
                source,
            );
        }
    };
    // an existing key is idempotent only when its verified body matches
    if !stored.created {
        if stored.body_hash != body_hash.as_str() {
            return rollback_policy_failure(database);
        }
        database
            .commit()
            .map_err(|source| RevenueCatWebhookIngestError::Driver {
                phase: RevenueCatWebhookIngestPhase::Commit,
                source,
            })?;
        return Ok(RevenueCatWebhookIngested {
            duplicate: true,
            event_id: envelope.event_id.clone(),
        });
    }
    // parser output is sorted, so known targets are created deterministically
    for app_user_id in &envelope.app_user_ids {
        let customer = match database.find_customer(app_user_id) {
            Ok(customer) => customer,
            Err(source) => {
                return rollback_driver_failure(
                    database,
                    RevenueCatWebhookIngestPhase::FindCustomer,
                    source,
                );
            }
        };
        // unknown provider aliases create no generation or target row
        let Some(customer) = customer else {
            continue;
        };
        let required_generation = match database.request_reconcile_generation(
            &customer,
            envelope.environment,
            REVENUECAT_PROVIDER_PROJECT_KEY,
        ) {
            Ok(generation) => generation,
            Err(source) => {
                return rollback_driver_failure(
                    database,
                    RevenueCatWebhookIngestPhase::RequestReconcileGeneration,
                    source,
                );
            }
        };
        // target creation follows the generation request in the same transaction
        if let Err(source) = database.create_event_target(NewRevenueCatWebhookTarget {
            customer_id: &customer.customer_id,
            environment: envelope.environment,
            event_id: &envelope.event_id,
            provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY,
            required_generation: &required_generation,
        }) {
            return rollback_driver_failure(
                database,
                RevenueCatWebhookIngestPhase::CreateEventTarget,
                source,
            );
        }
    }
    database
        .commit()
        .map_err(|source| RevenueCatWebhookIngestError::Driver {
            phase: RevenueCatWebhookIngestPhase::Commit,
            source,
        })?;
    Ok(RevenueCatWebhookIngested {
        duplicate: false,
        event_id: envelope.event_id.clone(),
    })
}

/// Keep the controller's post-commit acknowledgement inert.
pub trait RevenueCatWebhookIngestAcknowledgementEffects {
    /// Send the fixed successful acknowledgement after commit.
    fn acknowledge(&mut self, acknowledgement: RevenueCatWebhookAcknowledgement);
}

/// Commit the envelope before exposing a successful acknowledgement.
pub fn ingest_and_acknowledge_revenuecat_webhook<
    D: RevenueCatWebhookIngestTransaction,
    A: RevenueCatWebhookIngestAcknowledgementEffects,
>(
    database: &mut D,
    envelope: &ParsedRevenueCatWebhookEnvelope,
    body_hash: &RevenueCatWebhookBodyHash,
    acknowledgement: &mut A,
) -> Result<RevenueCatWebhookIngested, RevenueCatWebhookIngestError<D::Error>> {
    let ingested = ingest_revenuecat_webhook(database, envelope, body_hash)?;
    acknowledgement.acknowledge(RevenueCatWebhookAcknowledgement {
        duplicate: ingested.duplicate,
        received: true,
    });
    Ok(ingested)
}

/// Roll back a callback failure and preserve its original cause.
fn rollback_driver_failure<D: RevenueCatWebhookIngestTransaction, T>(
    database: &mut D,
    phase: RevenueCatWebhookIngestPhase,
    source: D::Error,
) -> Result<T, RevenueCatWebhookIngestError<D::Error>> {
    // managed transactions rethrow callback errors even if rollback also fails
    let _ = database.rollback();
    Err(RevenueCatWebhookIngestError::Driver { phase, source })
}

/// Roll back a same-key/different-body collision without revealing hashes.
fn rollback_policy_failure<D: RevenueCatWebhookIngestTransaction, T>(
    database: &mut D,
) -> Result<T, RevenueCatWebhookIngestError<D::Error>> {
    // the collision occurs before commit initiation
    let _ = database.rollback();
    Err(RevenueCatWebhookIngestError::BodyHashCollision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const PARSER_SOURCE: &str = include_str!("../../../server/lib/revenueCat.ts");
    const ROUTE_SOURCE: &str = include_str!("../../../server/controllers/revenueCatWebhook.ts");
    const SUPPORTER_SOURCE: &str = include_str!("../../../server/lib/supporter.ts");
    const FIRST_ID: &str = "41f9db60-08fa-43ad-8d89-6b9c3fa85603";
    const SECOND_ID: &str = "7B16DBDB-D7DD-4EEC-9DDF-88DFEC7407EA";
    const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Begin,
        Clock(i64),
        FindOrCreate(RevenueCatWebhookStatus, Option<i64>),
        FindCustomer(String),
        RequestGeneration(String),
        CreateTarget(String, String),
        Commit,
        Rollback,
    }

    struct FakeTransaction {
        calls: Vec<Call>,
        clocks: VecDeque<i64>,
        commit: Result<(), &'static str>,
        create_targets: VecDeque<Result<(), &'static str>>,
        customers: VecDeque<Result<Option<RevenueCatKnownCustomer>, &'static str>>,
        find_or_create: Result<RevenueCatWebhookFindOrCreate, &'static str>,
        generations: VecDeque<Result<String, &'static str>>,
        rollback: Result<(), &'static str>,
    }

    impl FakeTransaction {
        /// Construct one successful created-event transaction.
        fn created() -> Self {
            Self {
                calls: vec![],
                clocks: [100].into(),
                commit: Ok(()),
                create_targets: VecDeque::new(),
                customers: VecDeque::new(),
                find_or_create: Ok(RevenueCatWebhookFindOrCreate {
                    body_hash: HASH_A.to_owned(),
                    created: true,
                }),
                generations: VecDeque::new(),
                rollback: Ok(()),
            }
        }
    }

    impl RevenueCatWebhookIngestTransaction for FakeTransaction {
        type Error = &'static str;
        /// Record transaction begin.
        fn begin(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Begin);
            Ok(())
        }
        /// Return one configured source clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            let now = self.clocks.pop_front().expect("one source clock value");
            self.calls.push(Call::Clock(now));
            now
        }
        /// Record time-sensitive defaults and return the configured row.
        fn find_or_create_event(
            &mut self,
            key: RevenueCatWebhookIngestKey<'_>,
            defaults: NewRevenueCatWebhookEvent<'_>,
        ) -> Result<RevenueCatWebhookFindOrCreate, Self::Error> {
            assert_eq!(key.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
            self.calls.push(Call::FindOrCreate(
                defaults.status,
                defaults.processed_at_ms,
            ));
            self.find_or_create.clone()
        }
        /// Return one customer lookup.
        fn find_customer(
            &mut self,
            app_user_id: &ParsedRevenueCatAppUserId,
        ) -> Result<Option<RevenueCatKnownCustomer>, Self::Error> {
            self.calls
                .push(Call::FindCustomer(app_user_id.as_str().to_owned()));
            self.customers.pop_front().expect("one customer result")
        }
        /// Return one requested generation.
        fn request_reconcile_generation(
            &mut self,
            customer: &RevenueCatKnownCustomer,
            _environment: RevenueCatEnvironment,
            provider_project_key: &'static str,
        ) -> Result<String, Self::Error> {
            assert_eq!(provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
            self.calls
                .push(Call::RequestGeneration(customer.customer_id.clone()));
            self.generations.pop_front().expect("one generation result")
        }
        /// Record one target after its generation request.
        fn create_event_target(
            &mut self,
            target: NewRevenueCatWebhookTarget<'_>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::CreateTarget(
                target.customer_id.to_owned(),
                target.required_generation.to_owned(),
            ));
            self.create_targets.pop_front().expect("one target result")
        }
        /// Record commit.
        fn commit(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Commit);
            self.commit
        }
        /// Record rollback.
        fn rollback(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Rollback);
            self.rollback
        }
    }

    /// Construct one parser-bound envelope with supplied targets.
    fn envelope(app_user_ids: impl IntoIterator<Item = String>) -> ParsedRevenueCatWebhookEnvelope {
        ParsedRevenueCatWebhookEnvelope::from_parser_boundary(
            Some("app_test_store".to_owned()),
            app_user_ids,
            RevenueCatEnvironment::Production,
            "event-1".to_owned(),
            1_777_000_000_000,
            "TRANSFER".to_owned(),
        )
        .unwrap()
    }

    #[derive(Default)]
    struct Acknowledgements(Vec<RevenueCatWebhookAcknowledgement>);

    impl RevenueCatWebhookIngestAcknowledgementEffects for Acknowledgements {
        /// Record post-commit acknowledgement.
        fn acknowledge(&mut self, acknowledgement: RevenueCatWebhookAcknowledgement) {
            self.0.push(acknowledgement);
        }
    }

    /// Preserve parser UUID lowercasing, deduplication and sorting.
    #[test]
    fn parser_boundary_produces_unique_sorted_custom_ids() {
        let parsed = envelope([
            SECOND_ID.to_owned(),
            FIRST_ID.to_owned(),
            SECOND_ID.to_owned(),
        ]);
        assert_eq!(
            parsed
                .app_user_ids()
                .iter()
                .map(ParsedRevenueCatAppUserId::as_str)
                .collect::<Vec<_>>(),
            vec![FIRST_ID, "7b16dbdb-d7dd-4eec-9ddf-88dfec7407ea"]
        );
        assert!(ParsedRevenueCatAppUserId::from_parser_boundary("not-a-uuid").is_none());
        assert!(PARSER_SOURCE.contains("target.add(identifier.toLowerCase());"));
        assert!(PARSER_SOURCE.contains("appUserIds: [...appUserIds].sort()"));
    }

    /// Create a zero-target event succeeded with two distinct Date evaluations.
    #[test]
    fn zero_target_event_is_terminal_at_creation() {
        let hash = RevenueCatWebhookBodyHash::from_sha256_hex(HASH_A).unwrap();
        let mut database = FakeTransaction::created();
        database.clocks = [100, 101].into();
        ingest_revenuecat_webhook(&mut database, &envelope([]), &hash).unwrap();
        assert_eq!(
            database.calls,
            vec![
                Call::Begin,
                Call::Clock(100),
                Call::Clock(101),
                Call::FindOrCreate(RevenueCatWebhookStatus::Succeeded, Some(101)),
                Call::Commit,
            ]
        );
        assert!(
            SUPPORTER_SOURCE
                .contains("status: envelope.appUserIds.length > 0 ? \"pending\" : \"succeeded\"")
        );
    }

    /// Skip unknown customers and request generation before target creation.
    #[test]
    fn known_targets_follow_sorted_lookup_and_generation_order() {
        let hash = RevenueCatWebhookBodyHash::from_sha256_hex(HASH_A).unwrap();
        let mut database = FakeTransaction::created();
        database.customers = [
            Ok(None),
            Ok(Some(RevenueCatKnownCustomer {
                customer_id: "customer-2".to_owned(),
            })),
        ]
        .into();
        database.generations = [Ok("8".to_owned())].into();
        database.create_targets = [Ok(())].into();
        ingest_revenuecat_webhook(
            &mut database,
            &envelope([SECOND_ID.to_owned(), FIRST_ID.to_owned()]),
            &hash,
        )
        .unwrap();
        assert!(matches!(
            database.calls.as_slice(),
            [
                Call::Begin,
                Call::Clock(100),
                Call::FindOrCreate(RevenueCatWebhookStatus::Pending, None),
                Call::FindCustomer(first),
                Call::FindCustomer(second),
                Call::RequestGeneration(customer),
                Call::CreateTarget(target, generation),
                Call::Commit,
            ] if first == FIRST_ID
                && second == "7b16dbdb-d7dd-4eec-9ddf-88dfec7407ea"
                && customer == "customer-2" && target == customer && generation == "8"
        ));
    }

    /// Commit and acknowledge a same-hash duplicate without target work.
    #[test]
    fn same_hash_duplicate_is_idempotent() {
        let hash = RevenueCatWebhookBodyHash::from_sha256_hex(HASH_A).unwrap();
        let mut database = FakeTransaction::created();
        database.find_or_create = Ok(RevenueCatWebhookFindOrCreate {
            body_hash: HASH_A.to_owned(),
            created: false,
        });
        let mut acknowledgements = Acknowledgements::default();
        let result = ingest_and_acknowledge_revenuecat_webhook(
            &mut database,
            &envelope([FIRST_ID.to_owned()]),
            &hash,
            &mut acknowledgements,
        )
        .unwrap();
        assert!(result.duplicate);
        assert!(matches!(database.calls.last(), Some(Call::Commit)));
        assert!(acknowledgements.0[0].duplicate);
        assert!(!database.calls.iter().any(|call| matches!(
            call,
            Call::FindCustomer(_) | Call::RequestGeneration(_) | Call::CreateTarget(_, _)
        )));
    }

    /// Roll back a different-body collision without acknowledging it.
    #[test]
    fn body_hash_collision_rolls_back_without_acknowledgement() {
        let hash = RevenueCatWebhookBodyHash::from_sha256_hex(HASH_B).unwrap();
        let mut database = FakeTransaction::created();
        database.find_or_create = Ok(RevenueCatWebhookFindOrCreate {
            body_hash: HASH_A.to_owned(),
            created: false,
        });
        let mut acknowledgements = Acknowledgements::default();
        assert_eq!(
            ingest_and_acknowledge_revenuecat_webhook(
                &mut database,
                &envelope([FIRST_ID.to_owned()]),
                &hash,
                &mut acknowledgements,
            ),
            Err(RevenueCatWebhookIngestError::BodyHashCollision)
        );
        assert!(matches!(database.calls.last(), Some(Call::Rollback)));
        assert!(acknowledgements.0.is_empty());
        assert!(SUPPORTER_SOURCE.contains("RevenueCat event id reused with a different body"));
    }

    /// Roll back callback failures but leave commit failure ambiguous and unacknowledged.
    #[test]
    fn transaction_failures_preserve_their_exact_commit_boundary() {
        let hash = RevenueCatWebhookBodyHash::from_sha256_hex(HASH_A).unwrap();
        let mut callback_failure = FakeTransaction::created();
        callback_failure.customers = [Err("customer read")].into();
        callback_failure.rollback = Err("rollback failed");
        assert_eq!(
            ingest_revenuecat_webhook(
                &mut callback_failure,
                &envelope([FIRST_ID.to_owned()]),
                &hash,
            ),
            Err(RevenueCatWebhookIngestError::Driver {
                phase: RevenueCatWebhookIngestPhase::FindCustomer,
                source: "customer read",
            })
        );
        assert!(matches!(
            callback_failure.calls.last(),
            Some(Call::Rollback)
        ));

        let mut commit_failure = FakeTransaction::created();
        commit_failure.clocks = [100, 101].into();
        commit_failure.commit = Err("commit unknown");
        let mut acknowledgements = Acknowledgements::default();
        assert_eq!(
            ingest_and_acknowledge_revenuecat_webhook(
                &mut commit_failure,
                &envelope([]),
                &hash,
                &mut acknowledgements,
            ),
            Err(RevenueCatWebhookIngestError::Driver {
                phase: RevenueCatWebhookIngestPhase::Commit,
                source: "commit unknown",
            })
        );
        assert!(matches!(commit_failure.calls.last(), Some(Call::Commit)));
        assert!(!commit_failure.calls.contains(&Call::Rollback));
        assert!(acknowledgements.0.is_empty());
        assert!(ROUTE_SOURCE.contains("const result = await ingestRevenueCatWebhook("));
    }
}
