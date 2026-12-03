use std::{
    future::{Future, Ready, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;

const SOURCE: &str = include_str!("../../../server/lib/capacityObservations.ts");
const MODEL: &str = include_str!("../../../server/models/CapacityObservation.ts");

/// Poll deterministic ready futures without an external executor.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = pin!(future);
    loop {
        // fixture transports complete without wakeups.
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

#[derive(Default)]
struct Transport {
    calls: usize,
    rows: Vec<FillTimingObservationRow>,
}

#[allow(
    refining_impl_trait,
    reason = "the fixture exposes a concrete ready future for deterministic polling"
)]
impl FillTimingObservationReadTransport for Transport {
    type Error = &'static str;

    /// Verify exact read SQL and return scripted ordered rows.
    fn read<'a>(
        &'a mut self,
        sql: &'static str,
        plan: &'a FillTimingObservationReadPlan<'a>,
    ) -> Ready<Result<Vec<FillTimingObservationRow>, Self::Error>> {
        assert_eq!(sql, FILL_TIMING_OBSERVATION_READ_SQL);
        assert_eq!(plan.arrival_id, "8");
        assert_eq!(plan.departure_id, "12");
        assert_eq!(plan.departure_times, [1_000, 2_000]);
        assert_eq!(plan.as_of, Some(2_500));
        self.calls += 1;
        ready(Ok(std::mem::take(&mut self.rows)))
    }
}

/// Return before SQL for the same empty and nonfinite source inputs.
#[test]
fn invalid_query_returns_empty_without_transport() {
    let mut transport = Transport::default();
    for departure_times in [&[][..], &[f64::NAN][..]] {
        let observations = block_on(read_fill_timing_observations(
            &mut transport,
            FillTimingObservationReadInput {
                arrival_id: "8",
                as_of: 1.0,
                departure_id: "12",
                departure_times,
            },
        ))
        .unwrap();
        assert!(observations.is_empty());
    }
    assert_eq!(transport.calls, 0);
}

/// Decode safe epochs and closed fill-timing enums in source query order.
#[test]
fn reads_exact_causal_projection_and_skips_unsafe_epoch() {
    let valid = FillTimingObservationRow {
        allocation_group_id: Some("00000000-0000-4000-8000-000000000001".to_owned()),
        departure_time: 1_000,
        drive_up_displayed: true,
        drive_up_spaces: Some(12),
        is_cancelled: false,
        max_space_count: Some(100),
        poll_id: "00000000-0000-4000-8000-000000000002".to_owned(),
        received_at: 900,
        reporting_state_at_receipt: "inactive-all-open".to_owned(),
        source_kind: "wsf-direct".to_owned(),
        usable_for_fill_label: false,
        vessel_id: Some("vessel".to_owned()),
    };
    let mut unsafe_epoch = valid.clone();
    unsafe_epoch.received_at = 9_007_199_254_740_992;
    let mut transport = Transport {
        calls: 0,
        rows: vec![valid, unsafe_epoch],
    };
    let observations = block_on(read_fill_timing_observations(
        &mut transport,
        FillTimingObservationReadInput {
            arrival_id: "8",
            as_of: 2_500.75,
            departure_id: "12",
            departure_times: &[1_000.0, 2_000.0],
        },
    ))
    .unwrap();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].departure_time, 1_000.0);
    assert_eq!(observations[0].drive_up_spaces, Some(12.0));
    assert_eq!(
        observations[0].reporting_state_at_receipt,
        CapacityReportingState::InactiveAllOpen
    );
    assert_eq!(
        observations[0].source_kind,
        FillTimingObservationSourceKind::WsfDirect
    );
}

/// Filter only BIGINT-impossible departure values while retaining valid peers.
#[test]
fn planning_preserves_integer_matches_from_mixed_finite_input() {
    let selection = plan_fill_timing_observation_read(FillTimingObservationReadInput {
        arrival_id: "8",
        as_of: 2_500.9,
        departure_id: "12",
        departure_times: &[1_000.0, 1_000.5, 2_000.0],
    });
    let FillTimingObservationReadSelection::Query(plan) = selection else {
        panic!("expected executable query");
    };
    assert_eq!(plan.departure_times, [1_000, 2_000]);
    assert_eq!(plan.as_of, Some(2_500));
}

/// Preserve finite bounds beyond PostgreSQL BIGINT as an explicit match-all query.
#[test]
fn planning_marks_above_bigint_as_unbounded() {
    let selection = plan_fill_timing_observation_read(FillTimingObservationReadInput {
        arrival_id: "8",
        as_of: f64::MAX,
        departure_id: "12",
        departure_times: &[1_000.0],
    });
    let FillTimingObservationReadSelection::Query(plan) = selection else {
        panic!("expected executable unbounded query");
    };
    assert_eq!(plan.as_of, None);
    assert!(!FILL_TIMING_OBSERVATION_READ_UNBOUNDED_SQL.contains("receivedAt\" <="));
}

/// Bind SQL fields, filters, and ordering to the installed model and source.
#[test]
fn query_matches_installed_causal_read() {
    assert!(MODEL.contains("tableName: \"CapacityObservations\""));
    assert!(MODEL.contains("departureTime: { allowNull: false, type: DataTypes.BIGINT }"));
    assert!(SOURCE.contains("departureTime: { [Op.in]: departureTimes }"));
    assert!(SOURCE.contains("receivedAt: { [Op.lte]: asOf }"));
    assert!(SOURCE.contains("[\"departureTime\", \"ASC\"]"));
    assert!(SOURCE.contains("[\"receivedAt\", \"ASC\"]"));
    assert!(SOURCE.contains("[\"id\", \"ASC\"]"));
    assert!(FILL_TIMING_OBSERVATION_READ_SQL.contains("ANY($3::bigint[])"));
}
