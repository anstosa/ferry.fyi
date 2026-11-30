//! Check typed prepared SQL routing and hydration without a database.

use super::*;
use crate::{
    native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    native_configuration::{NativeConfigurationPorts, ParsedNativeConfigurationUrl},
    native_terminal_config_loader::{
        DecodedStoredTerminalRegion, NativeTerminalConfigInstant, NativeTerminalConfigLoadError,
        NativeTerminalConfigLoadPolicy, StoredNativeTerminalConfigGeneration,
        StoredTerminalRegionJsonPort, load_current_native_terminal_config,
        load_native_terminal_config_generation,
    },
    persistence::native_terminal_config_read_sql::{
        NativeTerminalConfigReadBind, NativeTerminalConfigReadScope,
    },
};

const REGION: &str =
    r#"[{"latitudeE7":0,"longitudeE7":0,"radiusMillimeters":304800,"terminalId":"1"}]"#;

struct Driver {
    reads: Vec<NativeTerminalConfigReadPlan>,
    row_count: u8,
    fail: bool,
}

struct HeldReceiptTransaction {
    id: u64,
    reads: u64,
}

impl Driver {
    /// Return bounded synthetic model rows only after recording one query plan.
    fn record(
        &mut self,
        plan: NativeTerminalConfigReadPlan,
        generation: u64,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, &'static str> {
        self.reads.push(plan);
        // model a redacted storage failure without generating a replacement row
        if self.fail {
            return Err("storage");
        }
        Ok((0..self.row_count).map(|_| row(generation)).collect())
    }
}

impl NativeTerminalConfigSqlDriver for Driver {
    type Error = &'static str;
    type Transaction = HeldReceiptTransaction;

    /// Never borrow a receipt transaction for a current config read.
    fn current_rows(
        &mut self,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, Self::Error> {
        assert_eq!(plan.scope, NativeTerminalConfigReadScope::IndependentRead);
        assert_eq!(
            plan.bind,
            NativeTerminalConfigReadBind::ActivatedAtOrBeforeMilliseconds(1_000)
        );
        self.record(plan, 11)
    }

    /// Require the original held transaction for an exact-generation read.
    fn historical_rows(
        &mut self,
        tx: &mut Self::Transaction,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, Self::Error> {
        assert_eq!(tx.id, 19);
        tx.reads += 1;
        assert_eq!(
            plan.scope,
            NativeTerminalConfigReadScope::CallerHeldReceiptTransaction
        );
        assert_eq!(plan.bind, NativeTerminalConfigReadBind::ConfigGeneration(7));
        self.record(plan, 7)
    }
}

/// Build one correctly addressable Stored model shape.
fn row(generation: u64) -> StoredNativeTerminalConfigRow {
    StoredNativeTerminalConfigRow {
        activated_at: clock(900),
        generated_at: clock(880),
        retain_until: clock(5000),
        config_generation: StoredNativeTerminalConfigGeneration::Decimal(generation.to_string()),
        content_hash: "23".repeat(32),
        region_json: REGION.into(),
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    }
}

struct Geometry;

impl NativeConfigurationPorts for Geometry {
    type DigestError = ();

    /// Terminal storage does not perform endpoint parsing.
    fn parse_url(&self, _: &str) -> Option<ParsedNativeConfigurationUrl> {
        panic!("no endpoint reads")
    }

    /// Hash only the exact prevalidated immutable geometry fixture.
    fn sha256(&self, bytes: &[u8]) -> Result<[u8; 32], ()> {
        assert_eq!(bytes, REGION.as_bytes());
        Ok([0x23; 32])
    }
}

impl StoredTerminalRegionJsonPort for Geometry {
    type Error = ();

    /// Decode only the four exact fixture record fields and no larger schema.
    fn parse_stored_terminal_regions(
        &self,
        json: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, ()> {
        assert_eq!(json, REGION);
        Ok(vec![DecodedStoredTerminalRegion {
            latitude_e7: 0.0,
            longitude_e7: 0.0,
            radius_millimeters: 304_800.0,
            terminal_id: "1".into(),
        }])
    }
}

/// Supply only the fixture's single canonical geometry identity.
fn policy() -> NativeTerminalConfigLoadPolicy<'static> {
    NativeTerminalConfigLoadPolicy::new(20, 20, &["1"]).unwrap()
}

/// Preserve exact representable database times.
fn clock(ms: i64) -> NativeTerminalConfigInstant {
    NativeTerminalConfigInstant::new(ms).unwrap()
}

/// Current and history use two distinct plans and return only their own sealed row.
#[test]
fn sql_adapter_hydrates_current_and_exact_historical_under_correct_ownership() {
    let mut adapter = NativeTerminalConfigSqlAdapter::new(Driver {
        reads: vec![],
        row_count: 1,
        fail: false,
    });
    let current =
        load_current_native_terminal_config(&mut adapter, clock(1000), policy(), &Geometry)
            .unwrap();
    assert_eq!(current.generation(), 11);
    let mut held = HeldReceiptTransaction { id: 19, reads: 0 };
    let history =
        load_native_terminal_config_generation(&mut adapter, 7.0, &mut held, policy(), &Geometry)
            .unwrap();
    assert_eq!(history.generation(), 7);
    assert_eq!(held.reads, 1);
    assert_eq!(adapter.into_driver().reads.len(), 2);
}

/// Historical missing, invalid, ambiguous, or faulted reads never fall back to current.
#[test]
fn history_does_not_substitute_current_under_any_failure() {
    // cover untouched transaction state for invalid input and one query for every store result
    for (generation, count, fail, expected, read_calls) in [
        (
            0.0,
            1,
            false,
            NativeTerminalConfigLoadError::InvalidGeneration,
            0,
        ),
        (
            7.0,
            0,
            false,
            NativeTerminalConfigLoadError::MissingDurableConfig,
            1,
        ),
        (
            7.0,
            2,
            false,
            NativeTerminalConfigLoadError::Read(NativeTerminalConfigSqlAdapterError::MultipleRows),
            1,
        ),
        (
            7.0,
            1,
            true,
            NativeTerminalConfigLoadError::Read(NativeTerminalConfigSqlAdapterError::Driver(
                "storage",
            )),
            1,
        ),
    ] {
        let mut adapter = NativeTerminalConfigSqlAdapter::new(Driver {
            reads: vec![],
            row_count: count,
            fail,
        });
        let mut held = HeldReceiptTransaction { id: 19, reads: 0 };
        let result = load_native_terminal_config_generation(
            &mut adapter,
            generation,
            &mut held,
            policy(),
            &Geometry,
        );
        assert_eq!(result.unwrap_err(), expected);
        assert_eq!(held.reads, read_calls);
        assert_eq!(adapter.into_driver().reads.len(), read_calls as usize);
    }
}
