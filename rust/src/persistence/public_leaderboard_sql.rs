//! Held prepared SQL and private supporter lookup ownership for public leaderboards.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
};

use crate::api::{
    leaderboards::{PublicLeaderboardKind, PublicLeaderboardProfile, PublicLeaderboardRow},
    public_leaderboard_read::{PublicLeaderboardReadEffects, PublicLeaderboardRowsRead},
};

/// Preserve the grouped all-time count and deterministic source order.
pub const PUBLIC_LEADERBOARD_ROWS_ALL_SQL: &str = r#"SELECT "subject", COUNT("id") AS "score" FROM "LeaderboardCheckins" WHERE "entityId" = $1 AND "kind" = $2 GROUP BY "subject" ORDER BY "score" DESC, "subject" ASC;"#;

/// Preserve the grouped period count and deterministic source order.
pub const PUBLIC_LEADERBOARD_ROWS_SINCE_SQL: &str = r#"SELECT "subject", COUNT("id") AS "score" FROM "LeaderboardCheckins" WHERE "entityId" = $1 AND "kind" = $2 AND "occurredAt" >= $3 GROUP BY "subject" ORDER BY "score" DESC, "subject" ASC;"#;

/// Read only fields used by public presentation, privacy, and badge eligibility.
pub const PUBLIC_LEADERBOARD_PROFILES_SQL: &str = r#"SELECT "displayName", "optedOut", "subject", "supporterBadgePreferenceSet", "supporterBadgeVisible" FROM "LeaderboardProfiles" WHERE "subject" = ANY($1::text[]);"#;

/// Read the singleton runtime authority input before any customer projection.
pub const PUBLIC_SUPPORTER_AUTHORITY_SQL: &str =
    r#"SELECT "authoritySet" FROM "SupporterAuthorityPolicies" WHERE "id" = $1;"#;

/// Resolve only pseudonymous customer identifiers for eligible public subjects.
pub const PUBLIC_SUPPORTER_CUSTOMERS_SQL: &str =
    r#"SELECT "id", "subject" FROM "SupporterCustomers" WHERE "subject" = ANY($1::text[]);"#;

/// Resolve active entitlement customer identifiers within authorized runtime scopes.
pub const PUBLIC_SUPPORTER_ENTITLEMENTS_SQL: &str = r#"SELECT "customerId" FROM "SupporterEntitlements" WHERE ("environment", "providerProjectKey") IN (SELECT * FROM UNNEST($2::text[], $3::text[])) AND "accessState" = $4 AND ("activeUntil" IS NULL OR "activeUntil" > $5) AND "customerId" = ANY($1::uuid[]) AND "entitlementIdentifier" = $6;"#;

pub const PUBLIC_SUPPORTER_AUTHORITY_POLICY_ID: &str = "supporter-runtime-v1";
pub const PUBLIC_SUPPORTER_ENTITLEMENT_IDENTIFIER: &str = "ferry_fyi_supporter";

/// Retain the typed leaderboard bind without admitting arbitrary discriminators.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicLeaderboardRowsBind {
    pub entity_id: String,
    pub kind: PublicLeaderboardKind,
    pub start_at_millis: Option<i64>,
}

/// Preserve the three source-recognized authority environment states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicSupporterAuthorityEnvironment {
    Production,
    Sandbox,
    Invalid,
}

/// Carry one parsed JSON authority entry without making invalid data authoritative.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterAuthorityEntry {
    pub environment: PublicSupporterAuthorityEnvironment,
    pub provider_project_key: Option<String>,
    pub runtime_authorized: bool,
}

/// Distinguish malformed policy JSON from its valid entry collection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PublicSupporterAuthoritySet {
    Invalid,
    Entries(Vec<PublicSupporterAuthorityEntry>),
}

/// Carry only the authority JSON used by the public badge decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterAuthorityPolicy {
    pub authority_set: PublicSupporterAuthoritySet,
}

/// Identify one authorized entitlement scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterAuthorityScope {
    pub environment: PublicSupporterAuthorityEnvironment,
    pub provider_project_key: String,
}

/// Carry one private customer mapping during the held badge lookup.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterCustomer {
    pub id: String,
    pub subject: Option<String>,
}

/// Carry the only entitlement field needed to recover an eligible subject.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterEntitlement {
    pub customer_id: String,
}

/// Bind the exact active-entitlement predicate without exposing it to the response layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSupporterEntitlementBind {
    pub access_state: &'static str,
    pub customer_ids: Vec<String>,
    pub entitlement_identifier: &'static str,
    pub now_millis: i64,
    pub scopes: Vec<PublicSupporterAuthorityScope>,
}

/// Preserve each source read failure as a distinct held outcome.
#[derive(Debug, Eq, PartialEq)]
pub enum PublicLeaderboardSqlError<E> {
    Rows(E),
    Profiles(E),
    Authority(E),
    Customers(E),
    Entitlements(E),
    ExecutionUnavailable,
}

/// Own prepared execution and decoding while keeping every dependency injected.
pub trait PublicLeaderboardSqlTransport {
    type Error;

    /// Sample the source service clock before its period projection.
    fn sample_period_now_millis(&mut self) -> i64;

    /// Execute one exact grouped leaderboard statement and decode count as binary64.
    fn select_grouped_rows<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicLeaderboardRowsBind,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a;

    /// Execute the conditional profile read with no unrelated private columns.
    fn select_profiles<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a;

    /// Sample the default-argument clock even when the subject list is empty.
    fn sample_supporter_now_millis(&mut self) -> i64;

    /// Read the singleton authority policy before any customer lookup.
    fn select_supporter_authority<'a>(
        &'a mut self,
        sql: &'static str,
        policy_id: &'static str,
    ) -> impl Future<Output = Result<Option<PublicSupporterAuthorityPolicy>, Self::Error>> + 'a;

    /// Return the raw supporter sandbox runtime switch after a policy exists.
    fn supporter_sandbox_runtime_enabled_value(&mut self) -> Option<String>;

    /// Read customer mappings even when the current authority scope collection is empty.
    fn select_supporter_customers<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicSupporterCustomer>, Self::Error>> + 'a;

    /// Read only active entitlement identifiers for mapped customers and authorized scopes.
    fn select_supporter_entitlements<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicSupporterEntitlementBind,
    ) -> impl Future<Output = Result<Vec<PublicSupporterEntitlement>, Self::Error>> + 'a;
}

/// Connect the service coordinator to one caller-owned native database transport.
pub struct PublicLeaderboardSqlEffects<T> {
    transport: T,
}

impl<T> PublicLeaderboardSqlEffects<T> {
    /// Retain one transport without selecting or opening a database connection.
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    /// Return the inert transport after held validation or runtime composition.
    pub fn into_inner(self) -> T {
        self.transport
    }
}

impl<T: PublicLeaderboardSqlTransport> PublicLeaderboardReadEffects
    for PublicLeaderboardSqlEffects<T>
{
    type Error = PublicLeaderboardSqlError<T::Error>;

    /// Delegate the one source period clock sample.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.transport.sample_period_now_millis()
    }

    /// Select the exact grouped statement implied by the optional start bind.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        let bind = PublicLeaderboardRowsBind {
            entity_id: read.request.entity_id.clone(),
            kind: read.request.kind,
            start_at_millis: read.start_at_millis,
        };
        async move {
            // select the exact statement matching the optional source boundary
            let sql = if bind.start_at_millis.is_some() {
                PUBLIC_LEADERBOARD_ROWS_SINCE_SQL
            } else {
                PUBLIC_LEADERBOARD_ROWS_ALL_SQL
            };
            self.transport
                .select_grouped_rows(sql, &bind)
                .await
                .map_err(PublicLeaderboardSqlError::Rows)
        }
    }

    /// Preserve the source conditional profile read at the adapter boundary too.
    async fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> Result<Vec<PublicLeaderboardProfile>, Self::Error> {
        // a direct empty call must not create a profile database effect
        if subjects.is_empty() {
            return Ok(Vec::new());
        }
        self.transport
            .select_profiles(PUBLIC_LEADERBOARD_PROFILES_SQL, subjects)
            .await
            .map_err(PublicLeaderboardSqlError::Profiles)
    }

    /// Run the private active-supporter sequence after badge preference filtering.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        load_active_supporter_subjects(&mut self.transport, subjects)
    }
}

/// Preserve the source default clock, empty guard, authority, customer, and entitlement order.
pub async fn load_active_supporter_subjects<T: PublicLeaderboardSqlTransport>(
    transport: &mut T,
    subjects: &[String],
) -> Result<BTreeSet<String>, PublicLeaderboardSqlError<T::Error>> {
    let now_millis = transport.sample_supporter_now_millis();
    let unique_subjects = stable_unique_subjects(subjects);
    // the actual helper returns before authority work for an empty unique collection
    if unique_subjects.is_empty() {
        return Ok(BTreeSet::new());
    }
    let policy = transport
        .select_supporter_authority(
            PUBLIC_SUPPORTER_AUTHORITY_SQL,
            PUBLIC_SUPPORTER_AUTHORITY_POLICY_ID,
        )
        .await
        .map_err(PublicLeaderboardSqlError::Authority)?;
    let scopes = policy.map_or_else(Vec::new, |policy| {
        let sandbox_allowed = raw_enabled(
            transport
                .supporter_sandbox_runtime_enabled_value()
                .as_deref(),
        );
        public_supporter_authority_scopes(policy.authority_set, sandbox_allowed)
    });
    let customers = transport
        .select_supporter_customers(PUBLIC_SUPPORTER_CUSTOMERS_SQL, &unique_subjects)
        .await
        .map_err(PublicLeaderboardSqlError::Customers)?;
    // the source stops only after both authority and customer reads have occurred
    if customers.is_empty() || scopes.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut subject_by_customer = BTreeMap::new();
    let mut customer_ids = Vec::new();
    // preserve the database's customer order in the prepared array bind
    for customer in customers {
        // null subjects cannot populate the source customer map
        let Some(subject) = customer.subject else {
            continue;
        };
        // JavaScript Boolean excludes only the empty string for this typed field
        if subject.is_empty() {
            continue;
        }
        // JavaScript Map retains the first insertion position for a repeated key
        if !subject_by_customer.contains_key(&customer.id) {
            customer_ids.push(customer.id.clone());
        }
        subject_by_customer.insert(customer.id, subject);
    }
    let bind = PublicSupporterEntitlementBind {
        access_state: "active",
        customer_ids,
        entitlement_identifier: PUBLIC_SUPPORTER_ENTITLEMENT_IDENTIFIER,
        now_millis,
        scopes,
    };
    let entitlements = transport
        .select_supporter_entitlements(PUBLIC_SUPPORTER_ENTITLEMENTS_SQL, &bind)
        .await
        .map_err(PublicLeaderboardSqlError::Entitlements)?;
    Ok(entitlements
        .into_iter()
        .filter_map(|entitlement| subject_by_customer.get(&entitlement.customer_id).cloned())
        .collect())
}

/// Retain first-occurrence order while matching JavaScript `Set` deduplication.
fn stable_unique_subjects(subjects: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    // inspect each input once without sorting the outward bind order
    for subject in subjects {
        // retain only the first exact string occurrence
        if seen.insert(subject.as_str()) {
            unique.push(subject.clone());
        }
    }
    unique
}

/// Retain valid authorized entries in stored order under the global sandbox switch.
pub fn public_supporter_authority_scopes(
    authority_set: PublicSupporterAuthoritySet,
    sandbox_allowed: bool,
) -> Vec<PublicSupporterAuthorityScope> {
    let PublicSupporterAuthoritySet::Entries(entries) = authority_set else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            // authorization and a string provider key are both required by the source parser
            if !entry.runtime_authorized {
                return None;
            }
            let provider_project_key = entry.provider_project_key?;
            let environment = match entry.environment {
                PublicSupporterAuthorityEnvironment::Production => {
                    PublicSupporterAuthorityEnvironment::Production
                }
                PublicSupporterAuthorityEnvironment::Sandbox if sandbox_allowed => {
                    PublicSupporterAuthorityEnvironment::Sandbox
                }
                PublicSupporterAuthorityEnvironment::Sandbox
                | PublicSupporterAuthorityEnvironment::Invalid => return None,
            };
            Some(PublicSupporterAuthorityScope {
                environment,
                provider_project_key,
            })
        })
        .collect()
}

/// Match JavaScript trim and case-insensitive parsing for the sandbox switch.
fn raw_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        raw.trim_matches(is_javascript_whitespace)
            .eq_ignore_ascii_case("true")
    })
}

/// Identify one ECMAScript whitespace or line-terminator code point.
const fn is_javascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'
            ..='\u{000D}'
                | '\u{0020}'
                | '\u{00A0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}
