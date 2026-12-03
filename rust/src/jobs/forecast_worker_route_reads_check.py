#!/usr/bin/env python3
"""Verify one held forecast route acquisition without runtime side effects."""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = JOBS / "forecast_worker_route_reads_pins.json"
PINS_SHA256 = "ef1aee1d4f5dddc31af8509daddcf39772b1cc98d495c8919bd8367793123ac5"
ISOLATION = (
    "/usr/bin/bwrap",
    "--unshare-net",
    "--unshare-pid",
    "--die-with-parent",
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--tmpfs",
    "/dev/shm",
    "--tmpfs",
    "/tmp",
    "--chdir",
    str(ROOT),
    "--",
    "/usr/bin/env",
    "-i",
    "HOME=/nonexistent",
    "LC_ALL=C",
    "PATH=/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE=1",
    "TZ=UTC",
)


def digest(path: Path) -> str:
    """Hash one exact frozen input without executing it."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject changed tools, source order or accepted held dependencies."""
    # the pins manifest itself is part of the frozen evidence boundary
    if digest(PINS) != PINS_SHA256:
        raise RuntimeError("forecast worker route read pins changed")
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # every compiler input must match the reviewed dependency graph
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        # stop at the first changed authority
        if digest(path) != expected_digest:
            raise RuntimeError(f"unrecognized pinned input: {name}")


def run(*command: object) -> str:
    """Run one command inside the inherited read-only networkless sandbox."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        arguments,
        check=False,
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "PATH": "/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TZ": "UTC",
        },
        capture_output=True,
        text=True,
    )
    # surface the complete first failed command instead of hiding diagnostics
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def require_order(text: str, snippets: tuple[str, ...], label: str) -> None:
    """Require each exact reviewed snippet once and in source order."""
    cursor = 0
    # order is the behavior under proof rather than formatting alone
    for snippet in snippets:
        position = text.find(snippet, cursor)
        # a missing or reordered transition invalidates the composition proof
        if position < 0:
            raise RuntimeError(f"{label} order changed at: {snippet}")
        cursor = position + len(snippet)


def verify_source_shape() -> None:
    """Reject duplicate gates, fallback runtimes and reordered route acquisition."""
    source = (JOBS / "forecast_worker_route_reads.rs").read_text(encoding="utf-8")
    forbidden = (
        "tokio",
        "sqlx",
        "std::thread",
        "unsafe",
        "unwrap_or_default",
        "sort_by",
        "sort_unstable",
        "is_missing_optional_table",
    )
    # the bridge may only compose already accepted typed authorities
    for snippet in forbidden:
        # fail on the first introduced runtime or duplicate fallback gate
        if snippet in source:
            raise RuntimeError(f"route read bridge bypassed boundary: {snippet}")
    calls = (
        "prepare_forecast_schedule_read(schedule, calendar, terminal_cache)",
        "observe_historical_forecast_reads(",
        "start_historical_forecast_reads(prepared, route_port)",
        "observe_demand_events_read(",
        "start_demand_events_read(historical, calendar, route_port)",
        "observe_forecast_calibrations_read(",
        "start_forecast_calibrations_read(demand, route_port)",
        ".read_holidays(schedule, &reads.crossings)",
        ".read_historical_observation(index, crossing)",
    )
    require_order(source, calls, "Rust route acquisition")
    unique_calls = (
        "prepare_forecast_schedule_read(schedule, calendar, terminal_cache)",
        "start_historical_forecast_reads(prepared, route_port)",
        "start_demand_events_read(historical, calendar, route_port)",
        "start_forecast_calibrations_read(demand, route_port)",
        ".read_holidays(schedule, &reads.crossings)",
        ".read_historical_observation(index, crossing)",
    )
    # every phase has exactly one owner in this bridge
    for snippet in unique_calls:
        # duplicate calls would re-read or revalidate the same source phase
        if source.count(snippet) != 1:
            raise RuntimeError(f"route read bridge duplicated phase: {snippet}")
    async_contracts = (
        "pub async fn read_forecast_worker_route",
        "fn read_holidays<'a, S>(",
        "S: ForecastScheduleMetadata + ?Sized + 'a",
        "impl Future<Output = Result<BTreeSet<ForecastLocalDate>, Self::Error>> + 'a",
        "originating provider map key",
        "ordinary provider failures emit the source diagnostic and return an empty bucket",
        "`Err` is reserved for authority or integrity failure",
    )
    # database settlements and holiday acquisition are the four awaited boundaries
    for snippet in async_contracts:
        # every async or holiday-bucket contract must remain explicit
        if snippet not in source:
            raise RuntimeError(f"route read async contract changed: {snippet}")
    # no awaited boundary may silently collapse back to a synchronous call
    if source.count(".await") != 4:
        raise RuntimeError("route read awaited boundary count changed")
    typescript = (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8")
    require_order(
        typescript,
        (
            "const [crossings, historicalRecordSummary] = await Promise.all([",
            "const demandEvents = await findDemandEvents(",
            "const persistedCalibrations = await findForecastCalibrations(",
            "const holidays = await getHolidayDateMap(schedule, crossings);",
            "const historicalCandidates = getHistoricalCrossingCandidates(",
        ),
        "TypeScript route acquisition",
    )


def passed_tests(output: str) -> int:
    """Return the exact nonzero focused Rust passing count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing filter cannot establish route behavior
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"route read test summary missing or empty:\n{output}")
    return int(match.group(1))


def write_harness(path: Path) -> None:
    """Compose only the real held modules needed by the focused route tests."""
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    modules = (
        "forecast_live_crossing",
        "forecast_worker_input",
        "forecast_historical_capacity_statistics",
        "forecast_historical_sample_weight",
        "forecast_historical_sample_preparation",
        "forecast_historical_candidates",
        "forecast_schedule_read_prepare",
        "forecast_worker_route_reads",
    )
    lines = [
        "pub mod contract {",
        f'    #[path = r"{generated}"] pub mod generated_schedule;',
        "    pub use generated_schedule::*;",
        "}",
        "pub mod jobs {",
    ]
    # absolute paths avoid any generated module search ambiguity
    for module in modules:
        source = JOBS / f"{module}.rs"
        lines.append(f'    #[path = r"{source}"] pub mod {module};')
    lines.extend(("}", ""))
    path.write_text("\n".join(lines), encoding="utf-8")


def check() -> None:
    """Run static, Clippy, debug and optimized checks in bounded volatile memory."""
    verify_pins()
    verify_source_shape()
    source = JOBS / "forecast_worker_route_reads.rs"
    tests = JOBS / "forecast_worker_route_reads_tests.rs"
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    # compiler outputs are bounded to the sandbox-local tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="forecast-worker-route-reads-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "route_reads.rs"
        binary = scratch / "route_reads"
        write_harness(harness)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            harness,
            "-o",
            scratch / "route_reads.rmeta",
        )
        counts = []
        # both compiler modes must execute the same focused route behavior
        for level in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={level}",
                harness,
                "-o",
                binary,
            )
            output = run(
                binary,
                "jobs::forecast_worker_route_reads::tests::",
                "--test-threads=1",
            )
            counts.append(passed_tests(output))
    # the fixed count covers success, empty and every owned failure boundary
    if counts != [7, 7]:
        raise RuntimeError(f"route read test counts changed: {counts}")
    verify_pins()
    print(
        "forecast worker route reads: 7 debug + 7 optimized source-order, exact-crossing, "
        "four-actual-Pending, diagnostic-timing and typed-failure tests; Clippy/rustfmt/Ruff passed "
        "(read-only, no network, DB, provider, worker, credential, timer or live mount)"
    )


if __name__ == "__main__":
    # only the explicit inner process may execute validation
    if sys.argv[1:] == ["--inside"]:
        check()
    else:
        # discard caller environment and enter read-only networkless isolation first
        subprocess.run(
            [
                *ISOLATION,
                "/usr/bin/python3",
                "-I",
                os.path.abspath(__file__),
                "--inside",
            ],
            check=True,
            env={"PATH": "/usr/bin:/bin"},
        )
