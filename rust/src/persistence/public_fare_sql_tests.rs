use std::{collections::VecDeque, future::Future, task::Poll};

use super::*;
use crate::{
    api::fares::FareQuotePolicyDecision,
    contract::{FareCatalog, FareCatalogKind, FareFreshness, FareLineItemSelection, FareQuoteKind},
};

/// Drive one immediately-ready injected database future without a runtime package.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    // injected persistence futures must settle on their first poll.
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture database future unexpectedly pending"),
    }
}

/// Construct one exact route/date request.
fn trip(departing: &str, arriving: &str, round_trip: bool) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: arriving.into(),
        departing_terminal_id: departing.into(),
        round_trip,
        trip_date: "2026-11-25".into(),
    }
}

/// Construct complete persistence freshness at one PostgreSQL integer timestamp.
fn freshness(fetched_at: f64) -> FareFreshness {
    FareFreshness {
        fetched_at,
        policy_version: "policy-1".into(),
        source_cache_flush_date: Some("generation-1".into()),
        valid_from: "2026-01-01".into(),
        valid_through: "2026-12-31".into(),
    }
}

/// Construct one catalog JSONB union.
fn catalog(request: FareTripRequest, fetched_at: f64) -> FareCatalogResult {
    FareCatalogResult::Catalog(Box::new(FareCatalog {
        collection_description: None,
        fares: Vec::new(),
        freshness: freshness(fetched_at),
        kind: FareCatalogKind::Catalog,
        request,
    }))
}

/// Construct one quote with deliberately noncanonical input selection order.
fn quote(fetched_at: f64) -> FareQuote {
    FareQuote {
        freshness: freshness(fetched_at),
        kind: FareQuoteKind::Quote,
        request: FareQuoteRequest {
            arriving_terminal_id: "21".into(),
            departing_terminal_id: "16".into(),
            line_items: vec![
                FareLineItemSelection {
                    fare_line_item_id: 201.0,
                    quantity: 1.0,
                },
                FareLineItemSelection {
                    fare_line_item_id: 101.0,
                    quantity: 1.0,
                },
                FareLineItemSelection {
                    fare_line_item_id: 101.0,
                    quantity: 2.0,
                },
            ],
            round_trip: true,
            trip_date: "2026-11-25".into(),
        },
        totals: Vec::new(),
    }
}

/// Construct one fully decoded selected catalog row.
fn catalog_row(result: FareCatalogResult, id: i32) -> PublicFareCatalogRow {
    let request = catalog_request(&result);
    let arriving_terminal_id = request.arriving_terminal_id.clone();
    let departing_terminal_id = request.departing_terminal_id.clone();
    let trip_date = request.trip_date.clone();
    PublicFareCatalogRow {
        id,
        arriving_terminal_id,
        departing_terminal_id,
        fetched_at: catalog_fetched_at(&result) as i32,
        result,
        trip_date,
        created_at: PublicFareSqlTimestamp { unix_micros: 1 },
        updated_at: PublicFareSqlTimestamp { unix_micros: 2 },
    }
}

/// Construct one fully decoded selected quote row.
fn quote_row(quote: FareQuote, id: i32) -> PublicFareQuoteRow {
    PublicFareQuoteRow {
        id,
        arriving_terminal_id: quote.request.arriving_terminal_id.clone(),
        canonical_selections:
            "[{\"fareLineItemId\":101,\"quantity\":3},{\"fareLineItemId\":201,\"quantity\":1}]"
                .into(),
        departing_terminal_id: quote.request.departing_terminal_id.clone(),
        fetched_at: quote.freshness.fetched_at as i32,
        policy_version: quote.freshness.policy_version.clone(),
        round_trip: quote.request.round_trip,
        source_cache_flush_date: quote
            .freshness
            .source_cache_flush_date
            .clone()
            .expect("fixture generation"),
        trip_date: quote.request.trip_date.clone(),
        valid_from: quote.freshness.valid_from.clone(),
        valid_through: quote.freshness.valid_through.clone(),
        quote,
        created_at: PublicFareSqlTimestamp { unix_micros: 1 },
        updated_at: PublicFareSqlTimestamp { unix_micros: 2 },
    }
}

/// Own one captured typed bind after its borrowed statement returns.
#[derive(Debug, PartialEq)]
enum OwnedBind {
    Text(String),
    Date(String),
    Integer(i32),
    Boolean(bool),
    CatalogJson(FareTripRequest),
    QuoteJson(FareQuoteRequest),
    Timestamp(PublicFareSqlTimestamp),
}

/// Own one complete captured statement.
struct ObservedStatement {
    sql: &'static str,
    binds: Vec<OwnedBind>,
}

/// Copy typed values while retaining JSONB as canonical request-bearing types.
fn observe(statement: &PublicFareSqlStatement<'_>) -> ObservedStatement {
    ObservedStatement {
        sql: statement.sql,
        binds: statement
            .binds
            .iter()
            .map(|bind| match bind {
                PublicFareSqlBind::Text(value) => OwnedBind::Text(value.to_string()),
                PublicFareSqlBind::Date(value) => OwnedBind::Date(value.to_string()),
                PublicFareSqlBind::Integer(value) => OwnedBind::Integer(*value),
                PublicFareSqlBind::Boolean(value) => OwnedBind::Boolean(*value),
                PublicFareSqlBind::CatalogJson(value) => {
                    OwnedBind::CatalogJson(catalog_request(value).clone())
                }
                PublicFareSqlBind::QuoteJson(value) => OwnedBind::QuoteJson(value.request.clone()),
                PublicFareSqlBind::Timestamp(value) => OwnedBind::Timestamp(*value),
            })
            .collect(),
    }
}

/// Inject typed decoded rows, timestamps, and driver outcomes.
#[derive(Default)]
struct Transport {
    catalog_finds: VecDeque<Result<Option<PublicFareCatalogRow>, &'static str>>,
    quote_finds: VecDeque<Result<Vec<PublicFareQuoteRow>, &'static str>>,
    refresh_finds: VecDeque<Result<Vec<PublicFareCatalogRow>, &'static str>>,
    execute_results: VecDeque<Result<(), &'static str>>,
    timestamps: VecDeque<PublicFareSqlTimestamp>,
    events: Vec<&'static str>,
    statements: Vec<ObservedStatement>,
}

impl Transport {
    /// Construct one transport with successful writes and deterministic timestamps.
    fn ready() -> Self {
        Self {
            execute_results: VecDeque::from([Ok(()), Ok(())]),
            timestamps: VecDeque::from([
                PublicFareSqlTimestamp { unix_micros: 100 },
                PublicFareSqlTimestamp { unix_micros: 200 },
            ]),
            ..Self::default()
        }
    }
}

impl PublicFareSqlTransport for Transport {
    type Error = &'static str;
    type CatalogFindFuture<'a> =
        std::future::Ready<Result<Option<PublicFareCatalogRow>, Self::Error>>;
    type CatalogRefreshFuture<'a> =
        std::future::Ready<Result<Vec<PublicFareCatalogRow>, Self::Error>>;
    type QuoteFindFuture<'a> = std::future::Ready<Result<Vec<PublicFareQuoteRow>, Self::Error>>;
    type ExecuteFuture<'a> = std::future::Ready<Result<(), Self::Error>>;

    /// Remove one managed timestamp in source call order.
    fn timestamp_now(&mut self) -> PublicFareSqlTimestamp {
        self.events.push("clock");
        self.timestamps.pop_front().expect("fixture timestamp")
    }

    /// Capture one catalog lookup before returning its decoded row.
    fn find_catalog<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogFindFuture<'a> {
        self.events.push("catalog-find");
        self.statements.push(observe(statement));
        std::future::ready(
            self.catalog_finds
                .pop_front()
                .expect("catalog find fixture"),
        )
    }

    /// Capture one quote lookup before returning rows in injected order.
    fn find_quotes<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::QuoteFindFuture<'a> {
        self.events.push("quote-find");
        self.statements.push(observe(statement));
        std::future::ready(self.quote_finds.pop_front().expect("quote find fixture"))
    }

    /// Capture one refresh lookup before returning rows in injected order.
    fn find_catalog_refresh_candidates<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogRefreshFuture<'a> {
        self.events.push("catalog-refresh");
        self.statements.push(observe(statement));
        std::future::ready(self.refresh_finds.pop_front().expect("refresh fixture"))
    }

    /// Capture one typed upsert and return its queued driver outcome.
    fn execute_upsert<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::ExecuteFuture<'a> {
        self.events.push("upsert");
        self.statements.push(observe(statement));
        std::future::ready(self.execute_results.pop_front().expect("upsert fixture"))
    }
}

/// Attach one deterministic current-policy result to every decoded quote.
#[derive(Default)]
struct Projector {
    fetched_at: Vec<f64>,
}

impl PublicFareQuoteCandidateProjector for Projector {
    /// Record source order and retain the quote behind one eligible decision.
    fn project_quote(&mut self, quote: FareQuote) -> FareQuoteCandidate {
        self.fetched_at.push(quote.freshness.fetched_at);
        FareQuoteCandidate {
            policy: FareQuotePolicyDecision::Eligible {
                fare_collected: true,
                policy_version: quote.freshness.policy_version.clone(),
                round_trip: quote.request.round_trip,
            },
            quote: Box::new(quote),
        }
    }
}

/// Exact quote lookup omits round-trip filtering and preserves decoded source order.
#[test]
fn quote_lookup_uses_canonical_key_without_round_trip_and_projects_in_order() {
    let mut transport = Transport::ready();
    transport.quote_finds.push_back(Ok(vec![
        quote_row(quote(1_795_603_100.0), 2),
        quote_row(quote(1_795_603_000.0), 1),
    ]));
    let mut projector = Projector::default();
    let request = quote(1_795_603_100.0).request;

    let values = run(find_public_fare_quote_candidates(
        &mut transport,
        &mut projector,
        &request,
    ))
    .expect("quote lookup");

    assert_eq!(values.len(), 2);
    assert_eq!(projector.fetched_at, [1_795_603_100.0, 1_795_603_000.0]);
    assert_eq!(transport.events, ["quote-find"]);
    assert_eq!(transport.statements[0].sql, PUBLIC_FARE_QUOTE_FIND_SQL);
    assert!(!transport.statements[0].sql.contains("roundTrip\" ="));
    assert_eq!(
        transport.statements[0].binds,
        [
            OwnedBind::Text("21".into()),
            OwnedBind::Text(
                "[{\"fareLineItemId\":101,\"quantity\":3},{\"fareLineItemId\":201,\"quantity\":1}]"
                    .into(),
            ),
            OwnedBind::Text("16".into()),
            OwnedBind::Date("2026-11-25".into()),
        ]
    );
}

/// Invalid canonical selections return empty without touching policy or SQL.
#[test]
fn invalid_quote_lookup_key_has_no_effects() {
    let mut request = quote(1_795_603_100.0).request;
    request.line_items[0].quantity = -1.0;
    let mut transport = Transport::ready();
    let mut projector = Projector::default();

    let values = run(find_public_fare_quote_candidates(
        &mut transport,
        &mut projector,
        &request,
    ))
    .expect("invalid key is an empty lookup");

    assert!(values.is_empty());
    assert!(projector.fetched_at.is_empty());
    assert!(transport.events.is_empty());
}

/// Catalog lookup rejects JSONB whose embedded request disagrees with its lookup key.
#[test]
fn catalog_lookup_rechecks_decoded_request() {
    let input = trip("16", "21", false);
    let mismatched = catalog(trip("5", "1", false), 1_795_603_000.0);
    let mut transport = Transport::ready();
    transport
        .catalog_finds
        .push_back(Ok(Some(catalog_row(mismatched, 1))));

    let value = run(find_public_fare_catalog(&mut transport, &input)).expect("catalog lookup");

    assert!(value.is_none());
    assert_eq!(transport.statements[0].sql, PUBLIC_FARE_CATALOG_FIND_SQL);
    assert_eq!(
        transport.statements[0].binds,
        [
            OwnedBind::Text("21".into()),
            OwnedBind::Text("16".into()),
            OwnedBind::Date("2026-11-25".into()),
        ]
    );
}

/// Quote guard skips incomplete freshness and valid writes retain every dirty bind.
#[test]
fn quote_save_guard_and_upsert_preserve_conflict_and_dirty_timestamp() {
    let mut invalid = quote(1_795_603_100.0);
    invalid.freshness.source_cache_flush_date = None;
    let mut transport = Transport::ready();
    let skipped = run(save_public_fare_quote(&mut transport, &invalid)).expect("guarded skip");
    assert_eq!(skipped, PublicFareQuoteSaveOutcome::SkippedInvalid);
    assert!(transport.events.is_empty());

    let value = quote(1_795_603_100.0);
    let saved = run(save_public_fare_quote(&mut transport, &value)).expect("quote upsert");
    assert_eq!(saved, PublicFareQuoteSaveOutcome::Upserted);
    assert_eq!(transport.events, ["clock", "upsert"]);
    let statement = &transport.statements[0];
    assert_eq!(statement.sql, PUBLIC_FARE_QUOTE_UPSERT_SQL);
    assert!(statement.sql.contains(
        "ON CONFLICT (\"departingTerminalId\",\"arrivingTerminalId\",\"tripDate\",\"roundTrip\",\"canonicalSelections\",\"sourceCacheFlushDate\")"
    ));
    assert!(
        statement
            .sql
            .contains("\"updatedAt\"=EXCLUDED.\"updatedAt\"")
    );
    assert_eq!(statement.binds.len(), 13);
    assert!(matches!(
        &statement.binds[5],
        OwnedBind::QuoteJson(request) if request == &value.request
    ));
    assert_eq!(
        statement.binds[11..],
        [
            OwnedBind::Timestamp(PublicFareSqlTimestamp { unix_micros: 100 }),
            OwnedBind::Timestamp(PublicFareSqlTimestamp { unix_micros: 100 }),
        ]
    );
}

/// Catalog save binds typed JSONB and one shared dirty timestamp in installed order.
#[test]
fn catalog_save_preserves_typed_json_and_exact_conflict_fields() {
    let value = catalog(trip("16", "21", false), 1_795_603_000.0);
    let mut transport = Transport::ready();

    run(save_public_fare_catalog(&mut transport, &value)).expect("catalog upsert");

    assert_eq!(transport.events, ["clock", "upsert"]);
    let statement = &transport.statements[0];
    assert_eq!(statement.sql, PUBLIC_FARE_CATALOG_UPSERT_SQL);
    assert!(
        statement
            .sql
            .contains("ON CONFLICT (\"departingTerminalId\",\"arrivingTerminalId\",\"tripDate\")")
    );
    assert_eq!(statement.binds.len(), 7);
    assert!(matches!(
        &statement.binds[3],
        OwnedBind::CatalogJson(request) if request == &trip("16", "21", false)
    ));
    assert_eq!(
        statement.binds[5..],
        [
            OwnedBind::Timestamp(PublicFareSqlTimestamp { unix_micros: 100 }),
            OwnedBind::Timestamp(PublicFareSqlTimestamp { unix_micros: 100 }),
        ]
    );
}

/// Refresh candidates use UTC date, ascending database order, and forced one-way requests.
#[test]
fn refresh_candidates_bind_utc_date_and_preserve_source_order() {
    let mut transport = Transport::ready();
    transport.refresh_finds.push_back(Ok(vec![
        catalog_row(catalog(trip("16", "21", true), 100.0), 1),
        catalog_row(catalog(trip("5", "1", true), 200.0), 2),
    ]));

    let values = run(find_public_fare_refresh_candidates(
        &mut transport,
        1_795_600_000.0,
        12.0,
        1_795_566_600_000,
    ))
    .expect("refresh candidates");

    assert_eq!(values, [trip("16", "21", false), trip("5", "1", false)]);
    assert_eq!(transport.statements[0].sql, PUBLIC_FARE_CATALOG_REFRESH_SQL);
    assert_eq!(
        transport.statements[0].binds,
        [
            OwnedBind::Integer(1_795_600_000),
            OwnedBind::Date("2026-11-25".into()),
            OwnedBind::Integer(12),
        ]
    );
}

/// Invalid integer domains fail before clocks, queries, or writes.
#[test]
fn integer_validation_precedes_every_persistence_effect() {
    let mut transport = Transport::ready();
    let invalid_catalog = catalog(trip("16", "21", false), f64::INFINITY);
    let error = run(save_public_fare_catalog(&mut transport, &invalid_catalog))
        .expect_err("invalid fetchedAt");
    assert!(matches!(
        error,
        PublicFareSqlError::Integer(PublicFareIntegerError {
            field: PublicFareIntegerField::CatalogFetchedAt,
            value,
        }) if value == f64::INFINITY
    ));
    let error = run(find_public_fare_refresh_candidates(
        &mut transport,
        1.5,
        12.0,
        1_795_566_600_000,
    ))
    .expect_err("fractional threshold");
    assert!(matches!(
        error,
        PublicFareSqlError::Integer(PublicFareIntegerError {
            field: PublicFareIntegerField::RefreshBefore,
            value: 1.5,
        })
    ));
    assert!(transport.events.is_empty());
}
