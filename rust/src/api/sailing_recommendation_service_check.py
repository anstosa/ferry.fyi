#!/usr/bin/env python3
"""Verify recommendation service orchestration against the exact TypeScript source."""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
SCRATCH = Path(f"/dev/shm/ferry-sailing-recommendation-service-{os.getpid()}")
PINS = {
    "server/services/public/sailingRecommendations.ts": "c010dfdd56c20693de55b62c5f6869f2e36519fb65d2cf2056ccbc41d6878ad1",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/src/contract/source_graph.rs": "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "rust/src/ssr/pacific_projection.rs": "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/src/jobs/schedule.rs": "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b",
    "rust/src/jobs/google_routes_usage_export.rs": "51e5a2540d3883350f6a10da7c4140a1d521cb36c8295bacaf6f0ebc54d9a94e",
    "rust/src/jobs/forecast_pacific_calendar.rs": "e082d36b2dd236d4f6d85a925233b141e0dfd5a64cfe6d33917f33c19b5995a5",
    "rust/src/jobs/forecast_live_crossing.rs": "bdd7fac3942e651d15742e57b73aae680b0eba20536aa8fbba1d1c0a559a69c4",
    "rust/src/jobs/wsf_schedule_pair_refresh.rs": "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    "rust/src/jobs/wsf_public_schedule_record.rs": "fb183c2ae0b088286319d86b15f107e4309a6dbd289ed591b8b32c8c014a4ceb",
    "rust/src/jobs/wsf_capacity_projected_timing.rs": "b87d4a6c00d4f76587f77c929ff494f967206c79625870d893b651793e6ccfe0",
    "rust/src/persistence/google_routes_usage.rs": "c5148f02e03a6caa18afdfd978dc7c29820471e159a7f4768f76629b7c0882dd",
    "rust/src/persistence/fill_timing_observation_read.rs": "aa04fedd840d621b704e84d6bca750f32aadf50e63de73d5ab9a5c16bdd77627",
    "rust/src/api/sailing_recommendations.rs": "0b72a74e1b740b3ee25ff17790bc55c9ab80e3fe414a6dd81da9e5b35db3e6bb",
    "rust/src/api/generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    "rust/src/api/google_routes_provider.rs": "fd3612b5ff9876bb1e91b3172106eeee5eba3920c497f50eb0fef8945745da97",
    "rust/src/api/sailing_chance.rs": "6d5789faebe3197fad8d872b08388e832f621eb620933480c98c9d7fad623f6f",
    "rust/src/api/fill_timing.rs": "e6a3a79ed00e06684d2824d089f5ce3454d7ba2fd5d3c6a2144aed71a9a98c70",
    "rust/src/api/sailing_recommendation_compute.rs": "0e774c795b7567e7ca74fd0a9578b5c742e2df1a4a831da3db26f8676278155b",
    "rust/src/api/fill_timing_adapter.rs": "4ed0b88dfd8f0946f4c816795a802819088fa33ed7621b3aea5d8e1427b6a79b",
    "rust/src/api/sailing_recommendation_identity.rs": "7685811590143505d148b20a65405e2301aa93feb980eae68b051b07ba7a2ba8",
    "rust/src/api/sailing_recommendation_service.rs": "6b97e1e409a79111de54db829ffd5b2fdf631a0222835351a477e48bf88950a4",
    "rust/src/api/sailing_recommendation_service_tests.rs": "7e9061f00f07ae81237f05bdfa00efe997154472c62dde7d6623da2091f1410d",
    "rust/src/api/sailing_recommendation_service_node_oracle.cjs": "e5dd31b68843289c1a294f3b7e1d541952afb401c09e20d512388486b21e6702",
    "rust/src/api/sailing_recommendation_service_cases.tsv": "c1ad484d7fd3dc2b35a5ec5034cb0ae9bf35ecdc86dabbebbde29e79679ea116",
}


def run(command: list[str]) -> subprocess.CompletedProcess[str]:
    """Run one bounded local verifier and retain complete diagnostics."""
    completed = subprocess.run(
        command, cwd=ROOT, check=False, text=True, capture_output=True
    )
    # surface the exact compiler or oracle failure at the owning boundary
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(command)}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed


def verify_pins() -> None:
    """Reject replaced canonical sources and actual dependency owners."""
    # every direct source edge participates in the evidence boundary
    for relative, expected in PINS.items():
        actual = hashlib.sha256((ROOT / relative).read_bytes()).hexdigest()
        # stop before compiling a silently changed source graph
        if actual != expected:
            raise RuntimeError(f"source pin drift: {relative}: {actual}")


def write_calendar_stubs() -> tuple[Path, Path]:
    """Write only unrelated trait shapes required by the actual Pacific calendar."""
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
 type Error; type Identity: Clone + Eq;
 fn identity(&self) -> Self::Identity;
 fn project_pacific_service_calendar(&mut self, epoch_seconds: f64) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error>;
}
"""
    )
    return cohorts, history


def write_root(cohorts: Path, history: Path) -> Path:
    """Compose the actual service and all of its real compute and persistence owners."""
    root = SCRATCH / "root.rs"
    root.write_text(
        f'''#![forbid(unsafe_code)]
#[path="{ROOT / "rust/src/contract/source_graph.rs"}"] pub mod contract;
#[path="{ROOT / "rust/src/ssr/pacific_projection.rs"}"] pub mod pacific_projection;
pub mod ssr {{ #[path="{ROOT / "rust/src/ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}
pub mod jobs {{
 #[path="{ROOT / "rust/src/jobs/schedule.rs"}"] pub mod schedule;
 #[path="{ROOT / "rust/src/jobs/google_routes_usage_export.rs"}"] pub mod google_routes_usage_export;
 #[path="{cohorts}"] pub mod forecast_demand_shock_cohorts;
 #[path="{history}"] pub mod forecast_demand_shock_history;
 #[path="{ROOT / "rust/src/jobs/forecast_pacific_calendar.rs"}"] pub mod forecast_pacific_calendar;
 #[path="{ROOT / "rust/src/jobs/forecast_live_crossing.rs"}"] pub mod forecast_live_crossing;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_schedule_pair_refresh.rs"}"] pub mod wsf_schedule_pair_refresh;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_public_schedule_record.rs"}"] pub mod wsf_public_schedule_record;
 #[path="{ROOT / "rust/src/jobs/wsf_capacity_projected_timing.rs"}"] pub mod wsf_capacity_projected_timing;
}}
pub mod persistence {{
 #[path="{ROOT / "rust/src/persistence/google_routes_usage.rs"}"] pub mod google_routes_usage;
 #[path="{ROOT / "rust/src/persistence/fill_timing_observation_read.rs"}"] pub mod fill_timing_observation_read;
}}
pub mod api {{
 #[path="{ROOT / "rust/src/api/sailing_recommendations.rs"}"] pub mod sailing_recommendations;
 #[path="{ROOT / "rust/src/api/google_routes_provider.rs"}"] pub mod google_routes_provider;
 #[path="{ROOT / "rust/src/api/sailing_chance.rs"}"] pub mod sailing_chance;
 #[path="{ROOT / "rust/src/api/fill_timing.rs"}"] pub mod fill_timing;
 #[path="{ROOT / "rust/src/api/sailing_recommendation_compute.rs"}"] pub mod sailing_recommendation_compute;
 #[path="{ROOT / "rust/src/api/fill_timing_adapter.rs"}"] pub mod fill_timing_adapter;
 #[path="{ROOT / "rust/src/api/sailing_recommendation_identity.rs"}"] pub mod sailing_recommendation_identity;
 #[path="{ROOT / "rust/src/api/sailing_recommendation_service.rs"}"] pub mod sailing_recommendation_service;
}}
'''
    )
    return root


def verify_node() -> None:
    """Compare the exact TypeScript service branches with the frozen fixture inventory."""
    actual = run(
        ["node", "rust/src/api/sailing_recommendation_service_node_oracle.cjs"]
    ).stdout
    expected = (
        ROOT / "rust/src/api/sailing_recommendation_service_cases.tsv"
    ).read_text()
    # any causal ordering or public outcome drift invalidates the service port
    if actual != expected:
        raise RuntimeError("TypeScript sailing recommendation service fixture drift")


def verify_rust(root: Path) -> None:
    """Lint production and execute the service tests in both compiler profiles."""
    number = SCRATCH / "libjs_number_text.rlib"
    run(
        [
            str(RUST / "rustc"),
            "--edition=2024",
            "--crate-type=rlib",
            "--crate-name=js_number_text",
            str(ROOT / "rust/spikes/js_number_text.rs"),
            "-o",
            str(number),
        ]
    )
    common = [
        "--edition=2024",
        "-Dwarnings",
        "--extern",
        f"js_number_text={number}",
        str(root),
    ]
    run(
        [
            str(RUST / "clippy-driver"),
            *common,
            "--crate-type=rlib",
            "--emit=metadata",
            "-o",
            str(SCRATCH / "service.rmeta"),
        ]
    )
    # compiler profiles independently cover async ordering and numeric selection
    for profile in ("0", "3"):
        binary = SCRATCH / f"service-tests-{profile}"
        run(
            [
                str(RUST / "rustc"),
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                str(binary),
            ]
        )
        executed = run(
            [str(binary), "sailing_recommendation_service::tests::", "--quiet"]
        )
        # require every focused test and no hidden failure or ignored case
        if "11 passed; 0 failed; 0 ignored" not in executed.stdout:
            raise RuntimeError(f"unexpected service test result: {executed.stdout}")
        print(f"Sailing recommendation service opt-level={profile}: 11 tests passed")


def main() -> None:
    """Run the complete bounded service verification and clean private memory."""
    verify_pins()
    verify_node()
    shutil.rmtree(SCRATCH, ignore_errors=True)
    SCRATCH.mkdir()
    try:
        verify_rust(write_root(*write_calendar_stubs()))
    finally:
        shutil.rmtree(SCRATCH, ignore_errors=True)


if __name__ == "__main__":
    main()
