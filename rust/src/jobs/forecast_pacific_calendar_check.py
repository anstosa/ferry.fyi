#!/usr/bin/env python3
"""check the bounded Pacific demand-shock calendar against held TypeScript."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
TOOL_HASHES = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "rust/src/ssr/refresh_window_transitions.rs": "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    ROOT
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "server/lib/forecastDaypart.ts": "70e7a1e9a6ac5ade6f92baf91fa31496a694c15db0ce4581dc291924212f1aca",
}


def run(
    scratch: Path, *command: object, environment: dict[str, str] | None = None
) -> str:
    """run one command with read-only mounts, no network and one tmpfs bind."""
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
    # preserve complete diagnostics from the isolated command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_protocol(output: str) -> str:
    """extract the one marker-delimited Rust differential protocol."""
    begin = "forecast pacific calendar oracle begin"
    end = "forecast pacific calendar oracle end"
    # reject partial, duplicated or accidentally filtered oracle output
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"Rust Pacific calendar oracle markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def compare_protocol(node_output: str, rust_output: str, profile: str) -> int:
    """require exact ordered service and binary64 cohort observations."""
    rust_protocol = extract_protocol(rust_output)
    # reject any changed value, order, transition case or fractional payload
    if not node_output or rust_protocol != node_output:
        raise RuntimeError(
            f"forecast Pacific calendar {profile} differential mismatch\n"
            f"--- held TypeScript ---\n{node_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    return len(node_output.splitlines())


def main() -> None:
    """pin evidence, compile both profiles and compare all closed vectors."""
    # reject replacement tools, timezone data or TypeScript authority
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop at the first artifact outside this reviewed evidence set
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")

    calendar_source = ROOT / "rust/src/jobs/forecast_pacific_calendar.rs"
    calendar_tests = ROOT / "rust/src/jobs/forecast_pacific_calendar_tests.rs"
    node_fixture = ROOT / "rust/src/jobs/forecast_pacific_calendar_node_fixture.cjs"
    signal_source = ROOT / "rust/src/jobs/forecast_demand_shock_signal.rs"
    history_source = ROOT / "rust/src/jobs/forecast_demand_shock_history.rs"
    cohort_source = ROOT / "rust/src/jobs/forecast_demand_shock_cohorts.rs"
    pacific_source = ROOT / "rust/src/ssr/pacific_projection.rs"

    # keep every generated compiler artifact on the approved memory-backed mount
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-pacific-calendar-"
    ) as directory:
        scratch = Path(directory)
        run(
            scratch,
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            calendar_source,
            calendar_tests,
        )
        run(scratch, NODE, "--check", node_fixture)
        node_output = run(scratch, NODE, node_fixture, "--emit").strip()

        harness = scratch / "forecast_pacific_calendar_harness.rs"
        harness.write_text(
            "#[allow(dead_code)]\n"
            f'#[path = r"{pacific_source}"]\n'
            "pub mod pacific_projection;\n"
            "pub mod jobs {\n"
            f'    #[path = r"{signal_source}"]\n'
            "    pub mod forecast_demand_shock_signal;\n"
            f'    #[path = r"{history_source}"]\n'
            "    pub mod forecast_demand_shock_history;\n"
            f'    #[path = r"{cohort_source}"]\n'
            "    pub mod forecast_demand_shock_cohorts;\n"
            f'    #[path = r"{calendar_source}"]\n'
            "    pub mod forecast_pacific_calendar;\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_pacific_calendar.rmeta",
        )

        debug_binary = scratch / "forecast-pacific-calendar-debug"
        optimized_binary = scratch / "forecast-pacific-calendar-optimized"
        run(scratch, RUST / "rustc", *flags, "-o", debug_binary)
        run(scratch, RUST / "rustc", *flags, "-O", "-o", optimized_binary)
        test_output = run(
            scratch,
            debug_binary,
            "jobs::forecast_pacific_calendar::tests::",
        )
        # pin the complete local authority test count instead of accepting an empty filter
        if "5 passed; 0 failed" not in test_output:
            raise RuntimeError(f"Pacific calendar tests incomplete:\n{test_output}")

        oracle_environment = {
            "FORECAST_PACIFIC_CALENDAR_EMIT_ORACLE": "1",
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "PATH": f"{RUST}:/usr/bin:/bin",
            "TMPDIR": str(scratch),
            "TZ": "Asia/Kathmandu",
        }
        oracle_arguments = [
            "jobs::forecast_pacific_calendar::tests::closed_luxon_oracle_vectors",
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

    observations = compare_protocol(node_output, debug_output, "debug")
    compare_protocol(node_output, optimized_output, "optimized")
    # pin every source vector and reviewed transition-adjacent observation
    if observations != 397:
        raise RuntimeError(
            f"unexpected Pacific calendar observation count: {observations}"
        )
    print(
        "forecast Pacific calendar differential: "
        f"{observations} held Luxon observations matched in debug and optimized builds"
    )
    print("forecast Pacific calendar authority: 5 focused Rust tests passed")
    print(
        "forecast Pacific calendar isolation: read-only mounts, no network, tmpfs outputs"
    )


# execute only as the bounded command-line checker
if __name__ == "__main__":
    main()
