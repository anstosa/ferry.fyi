#!/usr/bin/env python3
"""check the dependency-free demand calendar against actual TypeScript and Luxon."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "node_modules/prettier/package.json": "8cb38508278b3e618eb0fc3df5425c48db1f66202b58cfd430f84bb9dc6a9903",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "server/lib/demandCalendar.ts": "a94c36a7901cfb3852326b4123a0671d4acc10a2dde94fac76cfff9c649316ec",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "server/models/DemandEvent.ts": "c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
}


def verify_pins() -> None:
    """reject replaced tools or source evidence before executing either oracle."""
    # verify every reviewed file by content rather than path identity
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop at the first artifact outside the reviewed evidence set
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")


def run(
    scratch: Path, *command: object, environment: dict[str, str] | None = None
) -> str:
    """run one command with read-only mounts, no network and tmpfs outputs."""
    arguments = [str(value) for value in command]
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/dev/shm",
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
    ]
    bounded_environment = {
        "HOME": "/nonexistent",
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "PATH": f"{RUST}:/usr/bin:/bin",
        "RUST_BACKTRACE": "0",
        "TMPDIR": str(scratch),
        "TZ": "Asia/Kathmandu",
    }
    completed = subprocess.run(
        [
            *isolated,
            *(
                f"{key}={value}"
                for key, value in (environment or bounded_environment).items()
            ),
            *arguments,
        ],
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics from the first isolated failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_protocol(output: str, label: str) -> str:
    """extract one unique marker-delimited protocol from Rust test output."""
    begin = f"forecast source demand calendar {label} begin"
    end = f"forecast source demand calendar {label} end"
    # duplicated or missing markers invalidate the closed oracle run
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"demand calendar {label} markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """reject ambient state, dependencies and drift in the reusable API boundary."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "std::env",
        "std::fs",
        "std::net",
        "std::process",
        "chrono",
        "unsafe",
    )
    # reject every ambient or external package path in production source
    for snippet in forbidden:
        # the pure profile must consume only explicit held observations
        if snippet in text:
            raise RuntimeError(f"demand calendar inferred ambient state: {snippet}")
    required = (
        "pub enum DemandCalendarEventType",
        "pub struct DemandCalendarEvent",
        "pub struct DemandCalendarTime",
        "pub struct DemandCalendarInput<'a>",
        "pub struct DemandCalendarProfile",
        "pub enum DemandRouteDirection",
        "pub fn get_demand_calendar_profile",
        "pub fn demand_route_direction",
        "pub fn is_sports_travel_window",
        "ForecastLocalCalendar",
        "ForecastLocalDate",
        "event_pressure = js_math_max(event_pressure, event.pressure)",
        "pressure += js_truthy_pressure(event.pressure)",
        "js_round(pressure, 2)",
    )
    # require every held-data and exact-numeric boundary in the production module
    for snippet in required:
        # missing API or numeric custody would weaken downstream reuse
        if snippet not in text:
            raise RuntimeError(f"demand calendar invariant drifted: {snippet}")


def harness_source() -> str:
    """return the narrow actual-ancestry crate used for both build profiles."""
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    candidates = JOBS / "forecast_historical_candidates.rs"
    source = JOBS / "forecast_source_demand_calendar.rs"
    return (
        "#![allow(dead_code)]\n"
        "pub mod contract {\n"
        f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
        "    pub use generated_schedule::*;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{candidates}"] pub mod forecast_historical_candidates;\n'
        f'    #[path = r"{source}"] pub mod forecast_source_demand_calendar;\n'
        "}\n"
    )


def main() -> None:
    """lint, compile and compare all closed vectors in debug and optimized builds."""
    verify_pins()
    source = JOBS / "forecast_source_demand_calendar.rs"
    tests = JOBS / "forecast_source_demand_calendar_tests.rs"
    fixture = JOBS / "forecast_source_demand_calendar_node_fixture.cjs"
    verify_source_shape(source)

    # keep every compiler and oracle output on the approved memory-backed mount
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-demand-calendar-"
    ) as directory:
        scratch = Path(directory)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(scratch, RUFF, "format", "--check", "--no-cache", __file__)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", source, tests)
        run(scratch, NODE, "--check", fixture)
        run(scratch, NODE, PRETTIER, "--check", fixture)

        harness = scratch / "forecast_source_demand_calendar_harness.rs"
        harness.write_text(harness_source(), encoding="utf-8")
        common_flags = ["--edition=2024", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            "--crate-type=lib",
            *common_flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_source_demand_calendar.rmeta",
        )
        test_flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            *test_flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_source_demand_calendar_test.rmeta",
        )

        debug_binary = scratch / "forecast-source-demand-calendar-debug"
        optimized_binary = scratch / "forecast-source-demand-calendar-optimized"
        run(scratch, RUST / "rustc", *test_flags, "-o", debug_binary)
        run(scratch, RUST / "rustc", *test_flags, "-O", "-o", optimized_binary)
        test_output = run(
            scratch,
            debug_binary,
            "jobs::forecast_source_demand_calendar::tests::",
        )
        # pin the complete focused test count rather than accepting an empty filter
        if "5 passed; 0 failed" not in test_output:
            raise RuntimeError(f"demand calendar tests incomplete:\n{test_output}")

        oracle_environment = {
            "FORECAST_SOURCE_DEMAND_CALENDAR_EMIT_ORACLE": "1",
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": f"{RUST}:/usr/bin:/bin",
            "RUST_BACKTRACE": "0",
            "TMPDIR": str(scratch),
            "TZ": "Asia/Kathmandu",
        }
        oracle_arguments = [
            "jobs::forecast_source_demand_calendar::tests::closed_typescript_oracle_vectors",
            "--exact",
            "--nocapture",
        ]
        debug_output = run(
            scratch,
            debug_binary,
            *oracle_arguments,
            environment=oracle_environment,
        )
        optimized_output = run(
            scratch,
            optimized_binary,
            *oracle_arguments,
            environment=oracle_environment,
        )
        debug_vectors = extract_protocol(debug_output, "vectors")
        optimized_vectors = extract_protocol(optimized_output, "vectors")
        debug_oracle = extract_protocol(debug_output, "oracle")
        optimized_oracle = extract_protocol(optimized_output, "oracle")
        # optimization must not alter either held inputs or binary64 outputs
        if debug_vectors != optimized_vectors or debug_oracle != optimized_oracle:
            raise RuntimeError("optimized demand calendar protocol drifted from debug")
        vectors = scratch / "forecast-source-demand-calendar-vectors.tsv"
        vectors.write_text(debug_vectors, encoding="utf-8")
        node_oracle = run(scratch, NODE, fixture, "--emit", vectors).strip()

    # require exact case identity, occurrence order and binary64 result payloads
    if not node_oracle or node_oracle != debug_oracle:
        raise RuntimeError(
            "forecast demand calendar differential mismatch\n"
            f"--- actual TypeScript ---\n{node_oracle}\n"
            f"--- Rust ---\n{debug_oracle}\n"
        )
    observations = len(node_oracle.splitlines())
    # pin the full terminal, date, event and threshold matrix
    if observations != 76:
        raise RuntimeError(
            f"unexpected demand calendar observation count: {observations}"
        )
    verify_pins()
    print(
        "forecast source demand calendar differential: "
        f"{observations} actual TypeScript/Luxon profiles matched debug and optimized Rust"
    )
    print("forecast source demand calendar: 5 focused Rust tests passed")
    print(
        "forecast source demand calendar isolation: read-only mounts, no network, tmpfs outputs"
    )


# execute only as the bounded command-line checker
if __name__ == "__main__":
    main()
