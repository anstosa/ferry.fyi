use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::native_configuration::ParsedNativeConfigurationUrl;
use super::*;

const SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticNativeConfig.ts");
const TERMINAL_SOURCE: &str = include_str!("../../../shared/data/terminals.json");
const NODE_ORACLE: &str = include_str!("native_terminal_config_loader_node_oracle.cjs");
const ORACLE_BEGIN: &str = "native terminal config loader oracle begin";
const ORACLE_END: &str = "native terminal config loader oracle end";
const BASE_HASH: &str = "c39a02595f1375af8bc5e933d918c42b9fcb2901829b1ddf3aba1acc527fe3d8";
const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const EXPECTED_IDS: &[&str] = &AUTOMATIC_CHECKIN_TERMINAL_IDS;
const SORTED_IDS: &[&str] = &[
    "1", "10", "11", "12", "13", "14", "15", "16", "17", "18", "20", "21", "22", "3", "4", "5",
    "7", "8", "9",
];
const BASE_JSON: &str = r#"[{"latitudeE7":470000000,"longitudeE7":-1220000000,"radiusMillimeters":304800,"terminalId":"1"},{"latitudeE7":470000001,"longitudeE7":-1220000001,"radiusMillimeters":304800,"terminalId":"10"},{"latitudeE7":470000002,"longitudeE7":-1220000002,"radiusMillimeters":304800,"terminalId":"11"},{"latitudeE7":470000003,"longitudeE7":-1220000003,"radiusMillimeters":304800,"terminalId":"12"},{"latitudeE7":470000004,"longitudeE7":-1220000004,"radiusMillimeters":304800,"terminalId":"13"},{"latitudeE7":470000005,"longitudeE7":-1220000005,"radiusMillimeters":304800,"terminalId":"14"},{"latitudeE7":470000006,"longitudeE7":-1220000006,"radiusMillimeters":304800,"terminalId":"15"},{"latitudeE7":470000007,"longitudeE7":-1220000007,"radiusMillimeters":304800,"terminalId":"16"},{"latitudeE7":470000008,"longitudeE7":-1220000008,"radiusMillimeters":304800,"terminalId":"17"},{"latitudeE7":470000009,"longitudeE7":-1220000009,"radiusMillimeters":304800,"terminalId":"18"},{"latitudeE7":470000010,"longitudeE7":-1220000010,"radiusMillimeters":304800,"terminalId":"20"},{"latitudeE7":470000011,"longitudeE7":-1220000011,"radiusMillimeters":304800,"terminalId":"21"},{"latitudeE7":470000012,"longitudeE7":-1220000012,"radiusMillimeters":304800,"terminalId":"22"},{"latitudeE7":470000013,"longitudeE7":-1220000013,"radiusMillimeters":304800,"terminalId":"3"},{"latitudeE7":470000014,"longitudeE7":-1220000014,"radiusMillimeters":304800,"terminalId":"4"},{"latitudeE7":470000015,"longitudeE7":-1220000015,"radiusMillimeters":304800,"terminalId":"5"},{"latitudeE7":470000016,"longitudeE7":-1220000016,"radiusMillimeters":304800,"terminalId":"7"},{"latitudeE7":470000017,"longitudeE7":-1220000017,"radiusMillimeters":304800,"terminalId":"8"},{"latitudeE7":470000018,"longitudeE7":-1220000018,"radiusMillimeters":304800,"terminalId":"9"}]"#;

#[derive(Clone, Copy)]
enum Case {
    LatestActive,
    NumericGeneration,
    Missing,
    FutureOnly,
    ReadFailure,
    InvalidGenerationZero,
    InvalidGenerationFraction,
    StaleSchema,
    InvalidJson,
    NonArray,
    EmptyArray,
    MalformedRecord,
    Duplicate,
    InvalidCoordinate,
    InvalidRadius,
    RadiusAboveUint32,
    Incomplete,
    OverBudget,
    Reordered,
    Whitespace,
    HashMismatch,
    UppercaseHash,
}

struct Reader {
    rows: Vec<StoredNativeTerminalConfigRow>,
    fail: bool,
    queries: Vec<CurrentNativeTerminalConfigQuery>,
    generation_queries: Vec<u64>,
}

impl NativeTerminalConfigReader for Reader {
    type Error = ();

    /// Select the greatest numeric generation whose activation is not after the query clock.
    fn find_latest_active(
        &mut self,
        query: CurrentNativeTerminalConfigQuery,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error> {
        self.queries.push(query);
        // expose only the injected database read failure
        if self.fail {
            return Err(());
        }
        let mut selected: Option<&StoredNativeTerminalConfigRow> = None;
        // emulate the exact database predicate and descending generation order
        for row in &self.rows {
            if row.activated_at > query.activated_at_lte {
                continue;
            }
            let generation = fixture_generation(&row.config_generation);
            let selected_generation = selected
                .map(|row| fixture_generation(&row.config_generation))
                .unwrap_or(0.0);
            // replace only with a strictly newer active generation
            if selected.is_none() || generation > selected_generation {
                selected = Some(row);
            }
        }
        Ok(selected.cloned())
    }
}

/// Carry the exact caller-owned transaction identity and observed read order.
struct ProofTransaction {
    identity: u64,
    reads: usize,
    trace: Rc<RefCell<Vec<&'static str>>>,
}

impl NativeTerminalConfigGenerationReader for Reader {
    type Error = ();
    type Transaction = ProofTransaction;

    /// Select only the exact primary generation under the supplied transaction.
    fn find_by_primary_generation(
        &mut self,
        generation: u64,
        transaction: &mut Self::Transaction,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error> {
        assert_eq!(transaction.identity, 42);
        transaction.reads += 1;
        transaction.trace.borrow_mut().push("read");
        self.generation_queries.push(generation);
        // expose only the injected database read failure
        if self.fail {
            return Err(());
        }
        Ok(self
            .rows
            .iter()
            .find(|row| fixture_generation(&row.config_generation) == generation as f64)
            .cloned())
    }
}

struct Ports {
    case: Case,
    digest_failure: bool,
    parse_calls: Cell<usize>,
    digest_calls: Cell<usize>,
    trace: Option<Rc<RefCell<Vec<&'static str>>>>,
}

impl StoredTerminalRegionJsonPort for Ports {
    type Error = ();

    /// Return exact decoded four-key fixture records or one normalized parser failure.
    fn parse_stored_terminal_regions(
        &self,
        region_json: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, Self::Error> {
        self.parse_calls.set(self.parse_calls.get() + 1);
        // record hydration only when a historical ordering fixture supplies a trace
        if let Some(trace) = &self.trace {
            trace.borrow_mut().push("parse");
        }
        // malformed JSON, nonarrays and malformed own-key shapes share one adapter failure
        if matches!(
            self.case,
            Case::InvalidJson | Case::NonArray | Case::MalformedRecord
        ) {
            return Err(());
        }
        // preserve the source's separately detected empty array
        if matches!(self.case, Case::EmptyArray) {
            return Ok(vec![]);
        }
        assert!(region_json.starts_with('['));
        let mut regions = base_regions();
        // mutate only the decoded value owned by the selected case
        match self.case {
            Case::Duplicate => regions[1].terminal_id = regions[0].terminal_id.clone(),
            Case::InvalidCoordinate => regions[0].latitude_e7 = 900_000_001.0,
            Case::InvalidRadius => regions[0].radius_millimeters = 0.0,
            Case::RadiusAboveUint32 => regions[0].radius_millimeters = 4_294_967_296.0,
            Case::Incomplete => {
                regions.pop();
            }
            Case::Reordered => regions.reverse(),
            Case::LatestActive
            | Case::NumericGeneration
            | Case::Missing
            | Case::FutureOnly
            | Case::ReadFailure
            | Case::InvalidGenerationZero
            | Case::InvalidGenerationFraction
            | Case::StaleSchema
            | Case::InvalidJson
            | Case::NonArray
            | Case::EmptyArray
            | Case::MalformedRecord
            | Case::OverBudget
            | Case::Whitespace
            | Case::HashMismatch
            | Case::UppercaseHash => {}
        }
        Ok(regions)
    }
}

impl NativeConfigurationPorts for Ports {
    type DigestError = ();

    /// URL parsing is unreachable for durable terminal geometry hydration.
    fn parse_url(&self, _input: &str) -> Option<ParsedNativeConfigurationUrl> {
        None
    }

    /// Return the reviewed real SHA-256 vector only for exact canonical bytes.
    fn sha256(&self, input: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        self.digest_calls.set(self.digest_calls.get() + 1);
        // record hashing only when a historical ordering fixture supplies a trace
        if let Some(trace) = &self.trace {
            trace.borrow_mut().push("hash");
        }
        // an explicit failure proves there is no noncryptographic hash fallback
        if self.digest_failure || input != BASE_JSON.as_bytes() {
            return Err(());
        }
        Ok(decode_digest(BASE_HASH))
    }
}

/// Convert one fixture generation to the ordering number used by the fake reader.
fn fixture_generation(value: &StoredNativeTerminalConfigGeneration) -> f64 {
    match value {
        StoredNativeTerminalConfigGeneration::Number(value) => *value,
        StoredNativeTerminalConfigGeneration::Decimal(value) => value.parse().unwrap_or(f64::NAN),
    }
}

/// Construct one reviewed timestamp fixture.
fn instant(value: i64) -> NativeTerminalConfigInstant {
    NativeTerminalConfigInstant::new(value).unwrap()
}

/// Construct all nineteen canonical terminal geometry records in UTF-8 order.
fn base_regions() -> Vec<DecodedStoredTerminalRegion> {
    SORTED_IDS
        .iter()
        .enumerate()
        .map(|(index, terminal_id)| DecodedStoredTerminalRegion {
            latitude_e7: 470_000_000.0 + index as f64,
            longitude_e7: -1_220_000_000.0 - index as f64,
            radius_millimeters: 304_800.0,
            terminal_id: (*terminal_id).into(),
        })
        .collect()
}

/// Construct one canonical durable row.
fn row() -> StoredNativeTerminalConfigRow {
    StoredNativeTerminalConfigRow {
        activated_at: instant(1_000),
        config_generation: StoredNativeTerminalConfigGeneration::Decimal("7".into()),
        content_hash: BASE_HASH.into(),
        generated_at: instant(900),
        region_json: BASE_JSON.into(),
        retain_until: instant(10_000),
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    }
}

/// Construct the exact current terminal inventory and budgets.
fn policy() -> NativeTerminalConfigLoadPolicy<'static> {
    NativeTerminalConfigLoadPolicy::current().unwrap()
}

/// Decode one reviewed hexadecimal SHA-256 vector.
fn decode_digest(value: &str) -> [u8; 32] {
    let mut output = [0_u8; 32];
    // decode every exact hexadecimal pair
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        output[index] = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    output
}

/// Decode one reviewed lowercase hexadecimal nibble.
const fn nibble(value: u8) -> u8 {
    match value {
        b'0'..=b'9' => value - b'0',
        b'a'..=b'f' => value - b'a' + 10,
        _ => panic!("invalid fixture digest"),
    }
}

/// Encode one result into the actual TypeScript differential protocol.
fn result_token(
    result: Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<()>>,
) -> String {
    match result {
        Ok(loaded) => format!(
            "ok;generation={};hash={};times={}:{}:{};schema={};regions={};first={};last={};json-bytes={}",
            loaded.config_generation,
            loaded.content_hash,
            loaded.activated_at.get(),
            loaded.generated_at.get(),
            loaded.retain_until.get(),
            loaded.schema_version,
            loaded.regions.len(),
            loaded.regions.first().unwrap().terminal_id,
            loaded.regions.last().unwrap().terminal_id,
            loaded.region_json.len(),
        ),
        Err(NativeTerminalConfigLoadError::Read(())) => "read-error".into(),
        Err(error) => format!(
            "error:{}",
            match error {
                NativeTerminalConfigLoadError::MissingDurableConfig => "missing_durable_config",
                NativeTerminalConfigLoadError::InvalidGeneration => "invalid_generation",
                NativeTerminalConfigLoadError::StaleSchema => "stale_schema",
                NativeTerminalConfigLoadError::NoncanonicalRegionJson => {
                    "noncanonical_region_json"
                }
                NativeTerminalConfigLoadError::OverPlatformBudget => "over_platform_budget",
                NativeTerminalConfigLoadError::DuplicateTerminal => "duplicate_terminal",
                NativeTerminalConfigLoadError::InvalidCoordinate => "invalid_coordinate",
                NativeTerminalConfigLoadError::InvalidRadius => "invalid_radius",
                NativeTerminalConfigLoadError::IncompleteTerminalSet => {
                    "incomplete_terminal_set"
                }
                NativeTerminalConfigLoadError::DigestUnavailable => "digest_unavailable",
                NativeTerminalConfigLoadError::HashMismatch => "hash_mismatch",
                NativeTerminalConfigLoadError::Read(()) => unreachable!(),
            }
        ),
    }
}

/// Evaluate one exact durable read mutation.
fn evaluate(case: Case) -> String {
    let mut rows = vec![row()];
    let mut fail = false;
    let mut load_policy = policy();
    // mutate only the stored or policy fact owned by this case
    match case {
        Case::LatestActive => {
            let mut older = row();
            older.config_generation = StoredNativeTerminalConfigGeneration::Decimal("6".into());
            older.activated_at = instant(500);
            let mut future = row();
            future.config_generation = StoredNativeTerminalConfigGeneration::Decimal("8".into());
            future.activated_at = instant(3_000);
            rows = vec![older, row(), future];
        }
        Case::NumericGeneration => {
            rows[0].config_generation = StoredNativeTerminalConfigGeneration::Number(7.0);
        }
        Case::Missing => rows.clear(),
        Case::FutureOnly => rows[0].activated_at = instant(3_000),
        Case::ReadFailure => fail = true,
        Case::InvalidGenerationZero => {
            rows[0].config_generation = StoredNativeTerminalConfigGeneration::Decimal("0".into());
        }
        Case::InvalidGenerationFraction => {
            rows[0].config_generation = StoredNativeTerminalConfigGeneration::Decimal("7.5".into());
        }
        Case::StaleSchema => rows[0].schema_version = 2,
        Case::InvalidJson => rows[0].region_json = "{".into(),
        Case::NonArray => rows[0].region_json = "{}".into(),
        Case::EmptyArray => rows[0].region_json = "[]".into(),
        Case::MalformedRecord => rows[0].region_json = "[{\"extra\":true}]".into(),
        Case::Duplicate
        | Case::InvalidCoordinate
        | Case::InvalidRadius
        | Case::RadiusAboveUint32
        | Case::Incomplete => rows[0].region_json = "[mutated]".into(),
        Case::OverBudget => {
            load_policy = NativeTerminalConfigLoadPolicy::new(18, 20, EXPECTED_IDS).unwrap();
        }
        Case::Reordered => rows[0].region_json = "[reordered]".into(),
        Case::Whitespace => rows[0].region_json.push(' '),
        Case::HashMismatch => rows[0].content_hash = ZERO_HASH.into(),
        Case::UppercaseHash => rows[0].content_hash = BASE_HASH.to_uppercase(),
    }
    let mut reader = Reader {
        rows,
        fail,
        queries: vec![],
        generation_queries: vec![],
    };
    let ports = Ports {
        case,
        digest_failure: false,
        parse_calls: Cell::new(0),
        digest_calls: Cell::new(0),
        trace: None,
    };
    let result =
        load_current_native_terminal_config(&mut reader, instant(2_000), load_policy, &ports);
    assert_eq!(reader.queries.len(), 1);
    assert_eq!(
        reader.queries[0],
        CurrentNativeTerminalConfigQuery {
            activated_at_lte: instant(2_000),
            order: NativeTerminalConfigOrder::ConfigGenerationDescending,
        }
    );
    format!("{}={}", case_name(case), result_token(result))
}

/// Return one stable differential case label.
const fn case_name(case: Case) -> &'static str {
    match case {
        Case::LatestActive => "latest-active",
        Case::NumericGeneration => "numeric-generation",
        Case::Missing => "missing",
        Case::FutureOnly => "future-only",
        Case::ReadFailure => "read-failure",
        Case::InvalidGenerationZero => "invalid-generation-zero",
        Case::InvalidGenerationFraction => "invalid-generation-fraction",
        Case::StaleSchema => "stale-schema",
        Case::InvalidJson => "invalid-json",
        Case::NonArray => "non-array",
        Case::EmptyArray => "empty-array",
        Case::MalformedRecord => "malformed-record",
        Case::Duplicate => "duplicate",
        Case::InvalidCoordinate => "invalid-coordinate",
        Case::InvalidRadius => "invalid-radius",
        Case::RadiusAboveUint32 => "radius-above-uint32",
        Case::Incomplete => "incomplete",
        Case::OverBudget => "over-budget",
        Case::Reordered => "reordered",
        Case::Whitespace => "whitespace",
        Case::HashMismatch => "hash-mismatch",
        Case::UppercaseHash => "uppercase-hash",
    }
}

/// Select one exact historical-generation read boundary.
#[derive(Clone, Copy)]
enum HistoricalCase {
    Exact,
    EarlierThanLatest,
    Missing,
    ReadFailure,
    InvalidGenerationZero,
    InvalidGenerationFraction,
    InvalidGenerationUnsafe,
    StaleSchema,
    HashMismatch,
}

/// Return one stable historical differential case label.
const fn historical_case_name(case: HistoricalCase) -> &'static str {
    match case {
        HistoricalCase::Exact => "generation-exact",
        HistoricalCase::EarlierThanLatest => "generation-earlier-than-latest",
        HistoricalCase::Missing => "generation-missing",
        HistoricalCase::ReadFailure => "generation-read-failure",
        HistoricalCase::InvalidGenerationZero => "generation-invalid-zero",
        HistoricalCase::InvalidGenerationFraction => "generation-invalid-fraction",
        HistoricalCase::InvalidGenerationUnsafe => "generation-invalid-unsafe",
        HistoricalCase::StaleSchema => "generation-stale-schema",
        HistoricalCase::HashMismatch => "generation-hash-mismatch",
    }
}

/// Evaluate one exact transaction-bound historical generation read.
fn evaluate_historical(case: HistoricalCase) -> String {
    let mut rows = vec![row()];
    let mut requested_generation = 7.0;
    let mut fail = false;
    // mutate only the read or stored fact named by this case
    match case {
        HistoricalCase::Exact => {}
        HistoricalCase::EarlierThanLatest => {
            let mut earlier = row();
            earlier.config_generation = StoredNativeTerminalConfigGeneration::Decimal("6".into());
            earlier.activated_at = instant(500);
            earlier.generated_at = instant(400);
            earlier.retain_until = instant(9_000);
            rows.insert(0, earlier);
            requested_generation = 6.0;
        }
        HistoricalCase::Missing => requested_generation = 9.0,
        HistoricalCase::ReadFailure => fail = true,
        HistoricalCase::InvalidGenerationZero => requested_generation = 0.0,
        HistoricalCase::InvalidGenerationFraction => requested_generation = 7.5,
        HistoricalCase::InvalidGenerationUnsafe => {
            requested_generation = JAVASCRIPT_MAX_SAFE_INTEGER as f64 + 1.0;
        }
        HistoricalCase::StaleSchema => rows[0].schema_version = 2,
        HistoricalCase::HashMismatch => rows[0].content_hash = ZERO_HASH.into(),
    }
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut reader = Reader {
        rows,
        fail,
        queries: vec![],
        generation_queries: vec![],
    };
    let mut transaction = ProofTransaction {
        identity: 42,
        reads: 0,
        trace: Rc::clone(&trace),
    };
    let ports = Ports {
        case: Case::LatestActive,
        digest_failure: false,
        parse_calls: Cell::new(0),
        digest_calls: Cell::new(0),
        trace: Some(Rc::clone(&trace)),
    };
    let result = load_native_terminal_config_generation(
        &mut reader,
        requested_generation,
        &mut transaction,
        policy(),
        &ports,
    );
    assert!(reader.queries.is_empty());
    let valid_request = requested_generation.is_finite()
        && requested_generation.fract() == 0.0
        && requested_generation >= 1.0
        && requested_generation <= JAVASCRIPT_MAX_SAFE_INTEGER as f64;
    // invalid generation input must stop before the transaction read
    if valid_request {
        assert_eq!(reader.generation_queries, [requested_generation as u64]);
        assert_eq!(transaction.reads, 1);
    } else {
        assert!(reader.generation_queries.is_empty());
        assert_eq!(transaction.reads, 0);
    }
    let trace_token = trace.borrow().join(",");
    format!(
        "{}={};trace={trace_token}",
        historical_case_name(case),
        result_token(result)
    )
}

/// Produce every exact TypeScript/Rust observation in stable order.
fn oracle_lines() -> Vec<String> {
    let mut lines = [
        Case::LatestActive,
        Case::NumericGeneration,
        Case::Missing,
        Case::FutureOnly,
        Case::ReadFailure,
        Case::InvalidGenerationZero,
        Case::InvalidGenerationFraction,
        Case::StaleSchema,
        Case::InvalidJson,
        Case::NonArray,
        Case::EmptyArray,
        Case::MalformedRecord,
        Case::Duplicate,
        Case::InvalidCoordinate,
        Case::InvalidRadius,
        Case::RadiusAboveUint32,
        Case::Incomplete,
        Case::OverBudget,
        Case::Reordered,
        Case::Whitespace,
        Case::HashMismatch,
        Case::UppercaseHash,
    ]
    .into_iter()
    .map(evaluate)
    .collect::<Vec<_>>();
    lines.extend(
        [
            HistoricalCase::Exact,
            HistoricalCase::EarlierThanLatest,
            HistoricalCase::Missing,
            HistoricalCase::ReadFailure,
            HistoricalCase::InvalidGenerationZero,
            HistoricalCase::InvalidGenerationFraction,
            HistoricalCase::InvalidGenerationUnsafe,
            HistoricalCase::StaleSchema,
            HistoricalCase::HashMismatch,
        ]
        .into_iter()
        .map(evaluate_historical),
    );
    lines
}

/// Bind selection, no-regeneration and hydration order to the current service source.
#[test]
fn source_contract_preserves_durable_read_semantics() {
    assert!(SERVICE_SOURCE.contains("const hydrateStoredConfig ="));
    assert!(SERVICE_SOURCE.contains("order: [[\"configGeneration\", \"DESC\"]]"));
    assert!(SERVICE_SOURCE.contains("where: { activatedAt: { [Op.lte]: now } }"));
    assert!(SERVICE_SOURCE.contains("fail closed instead of regenerating on restart"));
    assert!(SERVICE_SOURCE.contains("canonicalRegionJson(validatedRegions) !== row.regionJson"));
    assert!(SERVICE_SOURCE.contains("regionContentHash(validatedRegions) !== row.contentHash"));
    assert!(SERVICE_SOURCE.contains("loadAutomaticTerminalConfigGeneration = async"));
    assert!(SERVICE_SOURCE.contains("findByPk(generation, { transaction })"));
    assert!(TERMINAL_SOURCE.contains("\"22\""));
    assert!(NODE_ORACLE.contains("loadCurrentAutomaticTerminalConfig"));
    assert!(NODE_ORACLE.contains("loadAutomaticTerminalConfigGeneration"));
}

/// Prove exact historical selection and early generation refusal ordering.
#[test]
fn historical_generation_uses_only_the_supplied_transaction_read() {
    assert!(
        evaluate_historical(HistoricalCase::EarlierThanLatest)
            .contains("generation-earlier-than-latest=ok;generation=6;")
    );
    assert!(
        evaluate_historical(HistoricalCase::InvalidGenerationFraction)
            .ends_with("error:invalid_generation;trace=")
    );
}

/// Prove missing rows stop before JSON, hashing, or regeneration-adjacent effects.
#[test]
fn missing_durable_config_has_no_hydration_effects() {
    let mut reader = Reader {
        rows: vec![],
        fail: false,
        queries: vec![],
        generation_queries: vec![],
    };
    let ports = Ports {
        case: Case::Missing,
        digest_failure: false,
        parse_calls: Cell::new(0),
        digest_calls: Cell::new(0),
        trace: None,
    };
    let result = load_current_native_terminal_config(&mut reader, instant(2_000), policy(), &ports);
    assert_eq!(
        result,
        Err(NativeTerminalConfigLoadError::MissingDurableConfig)
    );
    assert_eq!(ports.parse_calls.get(), 0);
    assert_eq!(ports.digest_calls.get(), 0);
}

/// Prove the cryptographic adapter is mandatory after canonical byte equality.
#[test]
fn digest_adapter_failure_is_fail_closed() {
    let mut reader = Reader {
        rows: vec![row()],
        fail: false,
        queries: vec![],
        generation_queries: vec![],
    };
    let ports = Ports {
        case: Case::LatestActive,
        digest_failure: true,
        parse_calls: Cell::new(0),
        digest_calls: Cell::new(0),
        trace: None,
    };
    let result = load_current_native_terminal_config(&mut reader, instant(2_000), policy(), &ports);
    assert_eq!(
        result,
        Err(NativeTerminalConfigLoadError::DigestUnavailable)
    );
    assert_eq!(ports.digest_calls.get(), 1);
}

/// Prove invalid canonical inventories cannot authorize completeness checks.
#[test]
fn policy_requires_unique_canonical_identifiers_and_positive_budgets() {
    assert!(NativeTerminalConfigLoadPolicy::new(0, 20, EXPECTED_IDS).is_none());
    assert!(NativeTerminalConfigLoadPolicy::new(100, 0, EXPECTED_IDS).is_none());
    assert!(NativeTerminalConfigLoadPolicy::new(100, 20, &["1", "1"]).is_none());
    assert!(NativeTerminalConfigLoadPolicy::new(100, 20, &["bad\n"]).is_none());
}

/// Emit vectors only for the isolated no-network differential checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 31);
    // normal unit runs validate fixture construction without protocol output
    if std::env::var_os("NATIVE_TERMINAL_CONFIG_LOADER_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // print every exact observation once for byte comparison
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
