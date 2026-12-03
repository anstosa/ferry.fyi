//! Compare the frozen 5,110-row demand-shock subphases without external effects.

#![forbid(unsafe_code)]

extern crate ferry_application;

use ferry_application::jobs::{
    forecast_demand_shock_adjustment::{DemandShockAdjustmentHistory, get_demand_shock_adjustment},
    forecast_demand_shock_cohorts::DemandShockBaseSample,
    forecast_demand_shock_history::{
        DemandShockCrossing, DemandShockHistoryIndex, DemandShockRouteId, DemandShockTarget,
        create_demand_shock_history_index,
    },
    forecast_demand_shock_signal::{ForecastDemandShockAdjustment, ForecastDemandShockSignal},
    forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarIdentity},
    forecast_v8_pow2::ForecastV8Pow2,
};
use std::{env, fmt::Write as _, time::Instant};

const DAY_SECONDS: f64 = 24.0 * 60.0 * 60.0;
const HISTORY_DAYS: usize = 730;
const SLOT_HOURS: [usize; 7] = [8, 9, 10, 12, 13, 14, 15];
const TARGET_HOURS: [usize; 4] = [13, 14, 14, 15];
const TOTAL_CAPACITIES: [usize; 3] = [188, 200, 220];
const AS_OF_SECONDS: f64 = 1_794_600_000.0;
const AS_OF_DAY_START_SECONDS: f64 = 1_794_556_800.0;

type HistoryIndex<'a> = DemandShockHistoryIndex<'a, ForecastPacificCalendarIdentity>;

/// Hold one target beside the capacity intentionally separated by the production API.
struct FixtureTarget {
    target: DemandShockTarget,
    capacity: f64,
}

/// Own the exact frozen Node fixture in the production Rust input types.
struct Fixture {
    base_samples: Vec<DemandShockBaseSample>,
    history: Vec<DemandShockCrossing>,
    targets: Vec<FixtureTarget>,
}

/// Match JavaScript Math.round over the positive fixture domain.
fn js_round_positive(value: f64) -> usize {
    (value + 0.5).floor() as usize
}

/// Calculate one deterministic occupied share from the frozen fixture.
fn occupied_share(day_index: usize, slot_index: usize) -> f64 {
    let age_days = HISTORY_DAYS - 1 - day_index;
    // model the source fixture's recent regime shift
    if age_days <= 20 {
        // model its stronger finalized same-day demand
        if age_days == 0 && slot_index <= 2 {
            return 0.94;
        }
        return 0.82 + ((day_index + slot_index) % 5) as f64 * 0.015;
    }
    0.62 + ((day_index * SLOT_HOURS.len() + slot_index) % 9) as f64 * 0.01
}

/// Build one synthetic crossing exactly as the frozen Node fixture does.
fn crossing(day_index: usize, slot_index: usize) -> DemandShockCrossing {
    let row_index = day_index * SLOT_HOURS.len() + slot_index;
    let day_start = AS_OF_DAY_START_SECONDS - (HISTORY_DAYS - 1 - day_index) as f64 * DAY_SECONDS;
    let total_capacity = TOTAL_CAPACITIES[row_index % TOTAL_CAPACITIES.len()];
    let occupied_vehicles =
        js_round_positive(total_capacity as f64 * occupied_share(day_index, slot_index));
    let available_vehicles = total_capacity - occupied_vehicles;
    let reservable_capacity = if row_index.is_multiple_of(3) {
        18.min(available_vehicles)
    } else {
        0
    };
    DemandShockCrossing {
        arrival_id: DemandShockRouteId::Text("14".to_owned()),
        departure_delta: Some((row_index % 4) as f64 * 60.0),
        departure_id: DemandShockRouteId::Text("5".to_owned()),
        departure_time: day_start + SLOT_HOURS[slot_index] as f64 * 60.0 * 60.0,
        drive_up_capacity: (available_vehicles - reservable_capacity) as f64,
        is_cancelled: row_index.is_multiple_of(257),
        reservable_capacity: Some(reservable_capacity as f64),
        total_capacity: total_capacity as f64,
    }
}

/// Build the frozen 48-target batch.
fn targets() -> Vec<FixtureTarget> {
    (0..48)
        .map(|target_index| {
            let day_offset = target_index / TARGET_HOURS.len();
            let hour = TARGET_HOURS[target_index % TARGET_HOURS.len()];
            FixtureTarget {
                target: DemandShockTarget {
                    arrival_id: "14".to_owned(),
                    departure_id: "5".to_owned(),
                    departure_time: AS_OF_DAY_START_SECONDS
                        + day_offset as f64 * DAY_SECONDS
                        + hour as f64 * 60.0 * 60.0,
                },
                capacity: TOTAL_CAPACITIES[target_index % TOTAL_CAPACITIES.len()] as f64,
            }
        })
        .collect()
}

/// Build the frozen 16 base samples.
fn base_samples() -> Vec<DemandShockBaseSample> {
    (0_usize..16)
        .map(|sample_index| {
            let reservable_capacity = if sample_index.is_multiple_of(4) {
                10
            } else {
                0
            };
            let occupied_vehicles = 146 + (sample_index % 5) * 2;
            DemandShockBaseSample {
                drive_up_capacity: (200 - occupied_vehicles - reservable_capacity) as f64,
                reservable_capacity: Some(reservable_capacity as f64),
                weight: 1.0 + (sample_index % 3) as f64 * 0.25,
            }
        })
        .collect()
}

/// Build all 5,110 frozen crossings once outside measurement.
fn fixture() -> Fixture {
    let mut history = Vec::with_capacity(HISTORY_DAYS * SLOT_HOURS.len());
    // retain source service-day order
    for day_index in 0..HISTORY_DAYS {
        // retain source slot order within the service day
        for slot_index in 0..SLOT_HOURS.len() {
            history.push(crossing(day_index, slot_index));
        }
    }
    Fixture {
        base_samples: base_samples(),
        history,
        targets: targets(),
    }
}

/// Execute the fixed batch through the production indexed adjustment function.
fn execute_batch(
    fixture: &Fixture,
    history: &HistoryIndex<'_>,
) -> Result<Vec<ForecastDemandShockAdjustment>, String> {
    let mut calendar = ForecastPacificCalendar::new();
    let mut pow2 = ForecastV8Pow2;
    fixture
        .targets
        .iter()
        .map(|target| {
            get_demand_shock_adjustment(
                AS_OF_SECONDS,
                &fixture.base_samples,
                DemandShockAdjustmentHistory::Indexed(history),
                &target.target,
                target.capacity,
                &mut calendar,
                &mut pow2,
            )
            .map_err(|error| format!("adjustment failed: {error:?}"))
        })
        .collect()
}

/// Build one production history index with the reviewed Pacific authority.
fn create_index<'a>(fixture: &'a Fixture) -> Result<HistoryIndex<'a>, String> {
    create_demand_shock_history_index(&fixture.history, &mut ForecastPacificCalendar::new())
        .map_err(|error| format!("index failed: {error:?}"))
}

/// Encode one optional float using its exact binary64 bits.
fn optional_float_token(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_owned(), float_token)
}

/// Encode one float using its exact binary64 bits.
fn float_token(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode one nullable signal in the Node property order.
fn signal_token(signal: Option<ForecastDemandShockSignal>) -> String {
    let Some(signal) = signal else {
        return "-".to_owned();
    };
    format!(
        "{},{},{},{},{},{},{},{}",
        optional_float_token(signal.base_occupied_share),
        float_token(signal.effective_sample_size),
        float_token(signal.occupied_share_delta),
        float_token(signal.observed_occupied_share),
        float_token(signal.raw_residual),
        float_token(signal.reference_occupied_share),
        signal.sample_size,
        optional_float_token(signal.target_occupied_share),
    )
}

/// Encode every returned property in stable target order.
fn adjustment_tokens(adjustments: &[ForecastDemandShockAdjustment]) -> String {
    let mut output = String::new();
    // retain target order and one line per adjustment
    for (index, adjustment) in adjustments.iter().enumerate() {
        writeln!(
            output,
            "{}|{}|{}|{}",
            index,
            float_token(adjustment.occupied_share_delta),
            signal_token(adjustment.recent_regime),
            signal_token(adjustment.same_day),
        )
        .expect("writing to a string cannot fail");
    }
    output
}

/// Parse one positive integer command argument.
fn positive_integer(value: Option<String>, name: &str) -> Result<usize, String> {
    let source = value.ok_or_else(|| format!("missing {name}"))?;
    let parsed = source
        .parse::<usize>()
        .map_err(|_| format!("invalid {name}"))?;
    // reject zero instead of silently running no work
    if parsed == 0 {
        return Err(format!("invalid {name}"));
    }
    Ok(parsed)
}

/// Print one unsigned nanosecond sample array without a JSON dependency.
fn write_samples(output: &mut String, samples: &[u128]) {
    // retain measurement order for independent summary checks
    for (index, sample) in samples.iter().enumerate() {
        // delimit only after the first value
        if index > 0 {
            output.push(',');
        }
        write!(output, "{sample}").expect("writing to a string cannot fail");
    }
}

/// Verify exact output parity or measure the two explicit subphases.
fn run() -> Result<(), String> {
    let fixture = fixture();
    // fail closed if the frozen fixture dimensions drift
    if fixture.history.len() != 5_110
        || fixture.targets.len() != 48
        || fixture.base_samples.len() != 16
    {
        return Err("fixture dimensions changed".to_owned());
    }
    let golden_index = create_index(&fixture)?;
    let golden = execute_batch(&fixture, &golden_index)?;
    let golden_tokens = adjustment_tokens(&golden);
    let mut arguments = env::args().skip(1);
    let mode = arguments.next().unwrap_or_else(|| "verify".to_owned());
    // emit a byte-exact oracle without timing work
    if mode == "verify" {
        print!("{golden_tokens}");
        return Ok(());
    }
    // accept only explicit timing mode
    if mode != "time" {
        return Err("expected verify or time mode".to_owned());
    }
    let warmups = positive_integer(arguments.next(), "warmups")?;
    let samples = positive_integer(arguments.next(), "samples")?;
    // warm both phases and retain exact output parity
    for index in 0..warmups {
        let history = create_index(&fixture)?;
        let actual = execute_batch(&fixture, &history)?;
        // reject source or optimizer drift before sampling
        if actual != golden {
            return Err(format!("warmup output mismatch at {index}"));
        }
    }
    let mut history_index_build_ns = Vec::with_capacity(samples);
    let mut reused_index_adjustment_batch_ns = Vec::with_capacity(samples);
    // measure one fresh index and its corresponding fixed adjustment batch
    for index in 0..samples {
        let index_start = Instant::now();
        let history = create_index(&fixture)?;
        history_index_build_ns.push(index_start.elapsed().as_nanos());
        let batch_start = Instant::now();
        let actual = execute_batch(&fixture, &history)?;
        reused_index_adjustment_batch_ns.push(batch_start.elapsed().as_nanos());
        // verify every measured output after stopping both phase timers
        if actual != golden {
            return Err(format!("measured output mismatch at {index}"));
        }
    }
    let mut output = String::from("{\"history_index_build_ns\":[");
    write_samples(&mut output, &history_index_build_ns);
    output.push_str("],\"reused_index_adjustment_batch_ns\":[");
    write_samples(&mut output, &reused_index_adjustment_batch_ns);
    output.push_str("]}\n");
    print!("{output}");
    Ok(())
}

/// Convert bounded failures into one nonzero benchmark process result.
fn main() {
    // keep diagnostics outside the machine-readable standard output
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
