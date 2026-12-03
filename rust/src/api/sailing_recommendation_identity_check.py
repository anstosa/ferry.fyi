#!/usr/bin/env python3
"""Verify material sailing recommendation identity against actual TypeScript."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUSTC = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc")
SCRATCH = Path("/dev/shm/ferry-sailing-recommendation-identity")
PINS = {
    "shared/lib/sailingRecommendationRevision.ts": "ad45087a750c1655c2230910aead98bb25bd7402f9c0b5fb7c2dca43ae89145b",
    "shared/lib/sailingRecommendationResponse.ts": "b3fff7b42bab5c17913bdea25668b058bf9dc66868140bfbb5bed81f342af750",
    "server/services/public/sailingRecommendations.ts": "c010dfdd56c20693de55b62c5f6869f2e36519fb65d2cf2056ccbc41d6878ad1",
    "rust/src/api/sailing_recommendation_identity.rs": "7685811590143505d148b20a65405e2301aa93feb980eae68b051b07ba7a2ba8",
    "rust/src/api/sailing_recommendation_identity_tests.rs": "6909e44c055250528602da62b41568be5766e9e05833303d816fc4492b22e839",
    "rust/src/api/sailing_recommendation_identity_node_oracle.cjs": "98602dd2abb0fda33119028b6584717827c45313ad905badb678aea1c79c144c",
    "rust/src/api/sailing_recommendation_identity_cases.tsv": "93ab8538d660eeee20e8bbc209c7c16a311d02ee3d2babdee4f1ab5592e87bef",
    "rust/src/jobs/forecast_pacific_calendar.rs": "e082d36b2dd236d4f6d85a925233b141e0dfd5a64cfe6d33917f33c19b5995a5",
    "rust/src/ssr/pacific_projection.rs": "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/src/jobs/forecast_live_crossing.rs": "bdd7fac3942e651d15742e57b73aae680b0eba20536aa8fbba1d1c0a559a69c4",
    "rust/src/jobs/wsf_schedule_pair_refresh.rs": "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    "rust/src/jobs/wsf_public_schedule_record.rs": "fb183c2ae0b088286319d86b15f107e4309a6dbd289ed591b8b32c8c014a4ceb",
    "rust/src/contract/source_graph.rs": "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    "rust/src/api/sailing_recommendations.rs": "0b72a74e1b740b3ee25ff17790bc55c9ab80e3fe414a6dd81da9e5b35db3e6bb",
}


# run one command and retain complete diagnostic output
def run(command: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        check=True,
        text=True,
        capture_output=True,
    )


# reject any silently changed source edge
def verify_pins() -> None:
    # compare exact bytes before compiling the isolated graph
    for relative, expected in PINS.items():
        actual = hashlib.sha256((ROOT / relative).read_bytes()).hexdigest()
        # stop on the first stale source authority
        if actual != expected:
            raise RuntimeError(f"source pin drift: {relative}: {actual}")


# write only unrelated trait shapes required by the actual Pacific calendar
def write_calendar_stubs() -> tuple[Path, Path]:
    cohorts = SCRATCH / "cohorts.rs"
    history = SCRATCH / "history.rs"
    cohorts.write_text(
        """use super::forecast_demand_shock_history::DemandShockPacificProjection;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockCohortCalendarObservation { pub recent_start: f64, pub reference_start: f64 }
pub trait DemandShockCohortCalendarPort: DemandShockPacificProjection {
    fn observe_cohort_calendar(&mut self, as_of: f64) -> Result<DemandShockCohortCalendarObservation, Self::Error>;
}
"""
    )
    history.write_text(
        """#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandShockPacificServiceCalendar { local_hour: u8, local_month: u8, service_date: String, service_weekday: u8 }
impl DemandShockPacificServiceCalendar {
    pub fn new(local_hour: u8, local_month: u8, service_date: String, service_weekday: u8) -> Option<Self> {
        if local_hour >= 24 || !(1..=12).contains(&local_month) || service_date.is_empty() || !(1..=7).contains(&service_weekday) { None }
        else { Some(Self { local_hour, local_month, service_date, service_weekday }) }
    }
}
pub trait DemandShockPacificProjection {
    type Error;
    type Identity: Clone + Eq;
    fn identity(&self) -> Self::Identity;
    fn project_pacific_service_calendar(&mut self, epoch_seconds: f64) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error>;
}
"""
    )
    return cohorts, history


# compose the actual identity owner with its source representations
def write_root(cohorts: Path, history: Path) -> Path:
    root = SCRATCH / "root.rs"
    root.write_text(
        f'''#![forbid(unsafe_code)]
#[path="{ROOT / "rust/src/contract/source_graph.rs"}"] pub mod contract;
#[path="{ROOT / "rust/src/ssr/pacific_projection.rs"}"] pub mod pacific_projection;
pub mod ssr {{ #[path="{ROOT / "rust/src/ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}
pub mod jobs {{
 #[path="{cohorts}"] pub mod forecast_demand_shock_cohorts;
 #[path="{history}"] pub mod forecast_demand_shock_history;
 #[path="{ROOT / "rust/src/jobs/forecast_pacific_calendar.rs"}"] pub mod forecast_pacific_calendar;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/forecast_live_crossing.rs"}"] pub mod forecast_live_crossing;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_schedule_pair_refresh.rs"}"] pub mod wsf_schedule_pair_refresh;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_public_schedule_record.rs"}"] pub mod wsf_public_schedule_record;
}}
pub mod api {{
 #[path="{ROOT / "rust/src/api/sailing_recommendations.rs"}"] pub mod sailing_recommendations;
 #[path="{ROOT / "rust/src/api/sailing_recommendation_identity.rs"}"] pub mod sailing_recommendation_identity;
}}
'''
    )
    return root


# compile and execute identical tests without and with optimization
def verify_rust(root: Path) -> None:
    # retain both compiler profiles as separate evidence
    for level in ("0", "3"):
        binary = SCRATCH / f"identity-tests-{level}"
        run(
            [
                str(RUSTC),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                "-C",
                f"opt-level={level}",
                str(root),
                "-o",
                str(binary),
            ]
        )
        result = run([str(binary), "--quiet"])
        # require the exact current aggregate count
        if "25 passed" not in result.stdout:
            raise RuntimeError(f"unexpected Rust test result: {result.stdout}")
        print(f"Sailing recommendation identity opt-level={level}: 25 tests passed")


# compare the direct TypeScript observation corpus
def verify_oracle() -> None:
    actual = run(
        ["node", "rust/src/api/sailing_recommendation_identity_node_oracle.cjs"]
    ).stdout
    expected = (
        ROOT / "rust/src/api/sailing_recommendation_identity_cases.tsv"
    ).read_text()
    # reject any material revision or response projection drift
    if actual != expected:
        raise RuntimeError("sailing recommendation identity oracle drift")


# execute bounded verification and remove only private-memory outputs
def main() -> None:
    verify_pins()
    verify_oracle()
    shutil.rmtree(SCRATCH, ignore_errors=True)
    SCRATCH.mkdir()
    try:
        verify_rust(write_root(*write_calendar_stubs()))
    finally:
        shutil.rmtree(SCRATCH, ignore_errors=True)


if __name__ == "__main__":
    main()
