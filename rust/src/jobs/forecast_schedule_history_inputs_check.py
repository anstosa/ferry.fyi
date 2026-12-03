#!/usr/bin/env python3
"""Verify exact route-history binding and lazy demand projection."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
SOURCE = JOBS / "forecast_schedule_history_inputs.rs"
TESTS = JOBS / "forecast_schedule_history_inputs_tests.rs"
PINS = JOBS / "forecast_schedule_history_inputs_pins.json"
BASE_CHECK = JOBS / "forecast_schedule_held_slot_check.py"
FORECAST_SOURCE = ROOT / "server/lib/forecast.ts"
DEMAND_SOURCE = ROOT / "server/lib/forecastDemandShock.ts"
MODEL_SOURCE = ROOT / "server/models/Crossing.ts"


def digest(path: Path) -> str:
    """Return one validation input's exact SHA-256 identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Fail closed when this bridge or its TypeScript authorities drift."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # verify every explicit input before compiling or interpreting source
    for name, expected_digest in expected.items():
        path = ROOT / name
        assert digest(path) == expected_digest, f"history bridge input changed: {name}"


def verify_typescript_authority() -> None:
    """Require the original raw model and demand/history field ownership."""
    forecast = "".join(FORECAST_SOURCE.read_text(encoding="utf-8").split())
    demand = "".join(DEMAND_SOURCE.read_text(encoding="utf-8").split())
    model = "".join(MODEL_SOURCE.read_text(encoding="utf-8").split())
    required_forecast = (
        "Crossing.findAll({where:",
        "createDemandShockHistoryIndex(crossings)",
        "driveUpCapacity:crossing.driveUpCapacity",
        "reservableCapacity:crossing.reservableCapacity",
        "totalCapacity:crossing.totalCapacity",
        "constcrossingId=(crossingasCrossing&{id?:number|string}).id",
    )
    # each field proves the estimator consumes the exact model occurrence
    for snippet in required_forecast:
        assert snippet in forecast, f"forecast history authority changed: {snippet}"
    required_demand = (
        "exportinterfaceDemandShockCrossingextendsDemandShockDirection",
        "departureDelta?:number|null",
        "departureTime:number",
        "driveUpCapacity:number",
        "isCancelled:boolean",
        "reservableCapacity:number|null",
        "totalCapacity:number",
    )
    # the demand projection may not invent or omit a source field
    for snippet in required_demand:
        assert snippet in demand, f"demand history authority changed: {snippet}"
    required_model = (
        "arrivalId!:string",
        "departureId!:string",
        "reservableCapacity!:number",
        "arrivalId:DataTypes.INTEGER",
        "departureId:DataTypes.INTEGER",
        "reservableCapacity:DataTypes.INTEGER",
    )
    # route runtime shape and nullable database values remain model-owned
    for snippet in required_model:
        assert snippet in model, f"crossing model authority changed: {snippet}"


def verify_rust_shape() -> None:
    """Reject scans, coercions, eager demand allocation, or unsafe identity access."""
    source = SOURCE.read_text(encoding="utf-8")
    compact = "".join(source.split())
    required = (
        "observations:&'a[ForecastHistoricalComparableObservation]",
        "HashMap<*constCrossing,usize>",
        "std::ptr::from_ref(crossing)",
        "demand_shock_crossings:OnceCell<Vec<DemandShockCrossing>>",
        "pubfndemand_shock_crossings(&self)->&[DemandShockCrossing]",
        "self.demand_shock_crossings.get_or_init(||",
        "ForecastHistoricalComparableOccurrence::new(crossing,observation.clone())",
        "drive_up_capacity:observation.capacities.drive_up_capacity.unwrap_or(0.0)",
        "reservable_capacity:observation.capacities.reservable_capacity",
        "total_capacity:observation.capacities.total_capacity.unwrap_or(0.0)",
    )
    # exact identities and raw values are required at the bridge
    for snippet in required:
        assert snippet in compact, f"history bridge shape changed: {snippet}"
    forbidden = (
        "unsafe",
        ".position(",
        ".find(",
        "to_string()==",
        "demand_shock_crossings:Vec",
        "as i64",
        "as usize",
    )
    # no scan, eager demand history, timestamp narrowing, or unsafe dereference is allowed
    for snippet in forbidden:
        assert snippet not in source, f"history bridge widened behavior: {snippet}"


def check() -> None:
    """Run exact source guards and focused actual-ancestry tests in both profiles."""
    verify_pins()
    verify_typescript_authority()
    verify_rust_shape()
    base = runpy.run_path(str(BASE_CHECK))
    base["verify_pins"]()
    config = runpy.run_path(str(base["HELD_CHECK"]))
    run = config["run"]
    rust = config["RUST"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(rust / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    with tempfile.TemporaryDirectory(
        prefix="forecast-history-inputs-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "history_inputs.rs"
        target = crate.with_suffix("")
        modules = (
            *config["MODULES"],
            *base["ADDED_MODULES"],
            "forecast_schedule_read_prepare",
            "forecast_schedule_history_inputs",
        )
        base["write_crate"](crate, config["GENERATED"], modules)
        # validate ordinary and test-only ancestry without mounting the module
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                target,
            )
        # repeat the focused identity and exceptional-number cases under optimization
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                target,
            )
            output = run(
                target,
                "jobs::forecast_schedule_history_inputs::tests::",
                "--test-threads=1",
            )
            assert "4 passed; 0 failed" in output, output
    base["verify_pins"]()
    verify_pins()
    print(
        "forecast schedule history inputs: 4 debug and 4 optimized tests; exact TypeScript ownership, actual Rust ancestry, Clippy, rustfmt and Ruff passed"
    )


if __name__ == "__main__":
    # enter a read-only root and isolated network before importing validation helpers
    verify_pins()
    base = runpy.run_path(str(BASE_CHECK))
    config = runpy.run_path(str(base["HELD_CHECK"]))
    subprocess.run(
        [
            *config["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
