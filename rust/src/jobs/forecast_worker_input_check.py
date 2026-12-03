#!/usr/bin/env python3
"""Compile and run complete forecast worker input normalization offline."""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

from admitted_demand_event_refresh_check import (
    ISOLATION,
    ROOT,
    RUST,
    TOOL_HASHES,
    passed_tests,
    run,
)

GENERATED_SCHEDULE_SHA256 = (
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09"
)
NODE = Path("/home/ubuntu/n/bin/node")
VITEST = ROOT / "node_modules/vitest/vitest.mjs"


def verify_typescript_sources() -> None:
    """Pin complete schedule, crossing, vessel and second-normalization behavior."""
    isolation = "".join(
        (ROOT / "server/lib/forecastIsolation.ts").read_text(encoding="utf-8").split()
    )
    vessel = "".join(
        (ROOT / "server/lib/publicScheduleProjection.ts")
        .read_text(encoding="utf-8")
        .split()
    )
    worker = "".join(
        (ROOT / "server/forecastWorkerEntry.ts").read_text(encoding="utf-8").split()
    )
    crossing_model = "".join(
        (ROOT / "server/models/Crossing.ts").read_text(encoding="utf-8").split()
    )
    isolation_obligations = {
        "private capacity": "capacityReportingStartedAt:Number.isFinite(crossing.capacityReportingStartedAt)?(crossing.capacityReportingStartedAtasnumber):null",
        "arrival ID pass-through": "arrivalId:crossing.arrivalId",
        "crossing null sentinels": "capacityReportUpdatedAt:crossing.capacityReportUpdatedAt??null",
        "departure ID pass-through": "departureId:crossing.departureId",
        "required slot fields": "allowsPassengers:slot.allowsPassengers,allowsVehicles:slot.allowsVehicles,hasPassed:slot.hasPassed,mateId:slot.mateId,time:slot.time,vessel:toPublicVessel(slot.vessel),wuid:slot.wuid",
        "arrival finite": "Number.isFinite(slot.arrivalTime)?{arrivalTime:slot.arrivalTime}:{}",
        "position finite": "Number.isFinite(slot.vesselPosition)?{vesselPosition:slot.vesselPosition}:{}",
        "source finite or null": "Number.isFinite(schedule.sourceUpdatedAt)||schedule.sourceUpdatedAt===null",
        "ordered serialize": "schedules.map(normalizeForecastScheduleInput)",
    }
    vessel_obligations = {
        "public vessel": "exportconsttoPublicVessel=(vessel:Vessel):Vessel=>",
        "arriving finite": "Number.isFinite(vessel.arrivingTerminalId)?{arrivingTerminalId:vessel.arrivingTerminalId}:{}",
        "scheduled finite": "Number.isFinite(vessel.scheduledDepartureTime)?{scheduledDepartureTime:vessel.scheduledDepartureTime}:{}",
        "location whitelist": "location:{latitude:vessel.location.latitude,longitude:vessel.location.longitude,}",
        "gps whitelist": "dockDelaySeconds:gpsDelay.signals.dockDelaySeconds",
        "rebuilt finite": "Number.isFinite(vessel.yearRebuilt)?{yearRebuilt:vessel.yearRebuilt}:{}",
    }
    # every exact normalization anchor fails closed on source drift
    for label, obligation in isolation_obligations.items():
        if obligation not in isolation:
            raise RuntimeError(f"forecast worker normalization drifted: {label}")
    # vessel sanitization is a separate shared authority
    for label, obligation in vessel_obligations.items():
        if obligation not in vessel:
            raise RuntimeError(f"forecast worker vessel projection drifted: {label}")
    if "newSchedule(normalizeForecastScheduleInput(schedule))" not in worker:
        raise RuntimeError("forecast worker second normalization drifted")
    # runtime int4 fields can retain either inserted integer or assigned text shape
    for field in ("arrivalId", "departureId"):
        if f"{field}:DataTypes.INTEGER" not in crossing_model:
            raise RuntimeError(f"forecast worker private route ID drifted: {field}")


def verify_generated_contract() -> None:
    """Reject drift in the canonical generated schedule contract."""
    path = ROOT / "rust/src/contract/generated_schedule.rs"
    with path.open("rb") as source:
        actual = hashlib.file_digest(source, "sha256").hexdigest()
    if actual != GENERATED_SCHEDULE_SHA256:
        raise RuntimeError("generated schedule contract changed")


def repository_cache_state() -> dict[str, tuple[int, int, int, str] | None]:
    """Fingerprint relevant repository caches without mutating preexisting entries."""
    state: dict[str, tuple[int, int, int, str] | None] = {}
    # both historical Vitest cache locations are protected from this checker
    for root in (ROOT / "node_modules/.vite", ROOT / ".vitest"):
        relative_root = str(root.relative_to(ROOT))
        # absence is part of the cache-state contract
        if not root.exists():
            state[relative_root] = None
            continue
        paths = [root, *sorted(root.rglob("*"))]
        # content hashes catch rewrites even when timestamps or sizes are restored
        for path in paths:
            stat = path.lstat()
            relative = str(path.relative_to(ROOT))
            digest = ""
            # only regular files have persistent content to fingerprint
            if path.is_file():
                with path.open("rb") as source:
                    digest = hashlib.file_digest(source, "sha256").hexdigest()
            state[relative] = (stat.st_mode, stat.st_size, stat.st_mtime_ns, digest)
    return state


def run_actual_typescript_fixture() -> int:
    """Run the actual TypeScript worker-shape suite in bounded isolated tmpfs."""
    before = repository_cache_state()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-worker-input-typescript-"
    ) as directory:
        scratch = Path(directory)
        # every mutable process location stays inside this one bounded directory
        locations = {
            name: scratch / name
            for name in (
                "attachments",
                "env",
                "fs-module-cache",
                "home",
                "tmp",
                "vite-cache",
                "xdg-cache",
            )
        }
        # Vitest and any child process receive only precreated tmpfs destinations
        for location in locations.values():
            location.mkdir()
        config = scratch / "vitest.config.mjs"
        config.write_text(
            "export default {\n"
            f"  root: {json.dumps(str(ROOT))},\n"
            f"  cacheDir: {json.dumps(str(locations['vite-cache']))},\n"
            f"  envDir: {json.dumps(str(locations['env']))},\n"
            "  resolve: { alias: [\n"
            f"    {{ find: '~', replacement: {json.dumps(str(ROOT / 'server'))} }},\n"
            f"    {{ find: 'shared', replacement: {json.dumps(str(ROOT / 'shared'))} }},\n"
            "  ] },\n"
            "  test: {\n"
            "    environment: 'node',\n"
            f"    include: [{json.dumps(str(ROOT / 'tests/server/forecast-isolation.test.ts'))}],\n"
            "    cache: false,\n"
            "    fsModuleCache: false,\n"
            "  },\n"
            "};\n",
            encoding="utf-8",
        )
        environment = {
            "CI": "1",
            "FORCE_COLOR": "0",
            "HOME": str(locations["home"]),
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "NODE_ENV": "test",
            "NO_COLOR": "1",
            "PATH": f"{NODE.parent}:/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": str(locations["tmp"]),
            "XDG_CACHE_HOME": str(locations["xdg-cache"]),
        }
        completed = subprocess.run(
            [
                *ISOLATION,
                NODE,
                VITEST,
                "run",
                ROOT / "tests/server/forecast-isolation.test.ts",
                "--root",
                ROOT,
                "--config",
                config,
                "--configLoader",
                "runner",
                "--no-cache",
                "--no-fsModuleCache",
                "--fsModuleCachePath",
                locations["fs-module-cache"],
                "--attachmentsDir",
                locations["attachments"],
            ],
            check=False,
            cwd=scratch,
            env=environment,
            capture_output=True,
            text=True,
        )
    after = repository_cache_state()
    # the comparator is invalid if Vitest touched any repository cache entry
    if after != before:
        raise RuntimeError("actual forecast fixture changed a repository cache")
    # surface complete actual-source diagnostics on failure
    if completed.returncode != 0:
        raise RuntimeError(
            "actual forecast isolation fixture failed\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    output = re.sub(r"\x1b\[[0-9;]*m", "", completed.stdout + completed.stderr)
    match = re.search(r"Tests\s+(\d+) passed", output)
    # a passing but empty or reshaped suite is not comparator evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"actual forecast fixture count missing:\n{output}")
    return int(match.group(1))


def main() -> None:
    """Format, lint, compile and execute exact worker-input contracts."""
    # replaced compiler tools invalidate all local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_typescript_sources()
    verify_generated_contract()
    jobs = ROOT / "rust/src/jobs"
    live_crossing = jobs / "forecast_live_crossing.rs"
    worker_input = jobs / "forecast_worker_input.rs"
    tests = jobs / "forecast_worker_input_tests.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        live_crossing,
        worker_input,
        tests,
    )
    # harness metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-worker-input-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            f'#[path = r"{live_crossing}"] pub mod forecast_live_crossing;\n'
            f'#[path = r"{worker_input}"] pub mod forecast_worker_input;\n'
            "pub mod jobs { pub use crate::{forecast_live_crossing,forecast_worker_input}; }\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(
            RUST / "rustc",
            *flags,
            "-C",
            "opt-level=3",
            "-o",
            optimized_binary,
        )
        debug_output = run(binary, "forecast_worker_input::tests::")
        optimized_output = run(optimized_binary, "forecast_worker_input::tests::")
    rust_count = passed_tests(debug_output, "forecast worker input")
    optimized_count = passed_tests(optimized_output, "optimized forecast worker input")
    actual_count = run_actual_typescript_fixture()
    # fixed counts prevent either comparator suite from silently shrinking
    if rust_count != 7:
        raise RuntimeError(f"forecast worker input test count changed: {rust_count}")
    if optimized_count != rust_count:
        raise RuntimeError("optimized forecast worker input count differs from debug")
    if actual_count != 7:
        raise RuntimeError(f"actual forecast isolation count changed: {actual_count}")
    print(
        f"forecast worker input: {rust_count} Rust tests passed in debug and opt-level=3; "
        f"{actual_count} actual TypeScript isolation tests passed (no worker, database, "
        "provider, credential or network)"
    )


if __name__ == "__main__":
    main()
