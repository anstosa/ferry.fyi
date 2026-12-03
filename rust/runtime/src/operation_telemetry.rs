//! Aggregate completed local routes using only static operation IDs and status codes.

use ferry_application::contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION;
use serde::Serialize;
use std::{collections::BTreeMap, io::Write, sync::Mutex};

#[derive(Default)]
pub(super) struct OperationTelemetry(Mutex<BTreeMap<(&'static str, u16), u64>>);

#[derive(Serialize)]
struct Record {
    event: &'static str,
    operation_manifest_version: &'static str,
    operation_id: &'static str,
    status: u16,
    count: u64,
}

impl OperationTelemetry {
    /// Count one buffered response bound to its canonical source registration.
    pub(super) fn record(&self, id: &'static str, status: u16) {
        let mut counters = self.0.lock().expect("operation counters");
        let count = counters.entry((id, status)).or_default();
        *count = count.saturating_add(1);
    }

    /// Emit only aggregate counters after the listener and request owners stop.
    pub(super) fn finish(&self, mut output: impl Write) -> std::io::Result<()> {
        let counters = std::mem::take(&mut *self.0.lock().expect("operation counters"));
        // deterministic order keeps receipts independent of request scheduling
        for ((id, status), count) in counters {
            serde_json::to_writer(
                &mut output,
                &Record {
                    event: "route_response_planned",
                    operation_manifest_version: BACKEND_OPERATIONS_MANIFEST_VERSION,
                    operation_id: id,
                    status,
                    count,
                },
            )?;
            writeln!(output)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Report the canonical manifest and counts without transport or payload fields.
    #[test]
    fn emits_only_stable_aggregate_fields() {
        let mut output = Vec::new();
        let telemetry = OperationTelemetry::default();
        telemetry.record("getPublicFeatures", 200);
        telemetry.record("getPublicFeatures", 200);
        telemetry.record("getPublicFeatures", 304);
        telemetry.finish(&mut output).unwrap();
        let records = String::from_utf8(output).unwrap();
        let records: Vec<serde_json::Value> = records
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            records,
            [200, 304]
                .into_iter()
                .zip([2, 1])
                .map(|(status, count)| {
                    serde_json::json!({
                        "event": "route_response_planned",
                        "operation_manifest_version": BACKEND_OPERATIONS_MANIFEST_VERSION,
                        "operation_id": "getPublicFeatures",
                        "status": status,
                        "count": count
                    })
                })
                .collect::<Vec<_>>(),
        );
    }
}
