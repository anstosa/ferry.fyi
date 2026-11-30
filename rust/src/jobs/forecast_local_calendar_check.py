#!/usr/bin/env python3
"""check explicit forecast local calendars against held Luxon expressions."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "rust/src/ssr/refresh_window_transitions.rs": "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    ROOT
    / "rust/src/ssr/pacific_projection.rs": "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_weight.rs": "f263f0f193f4f43d29755ca787a68aea18541ec0f1a6eeab6e897b8124462a9f",
    ROOT
    / "rust/src/jobs/forecast_schedule_read_prepare.rs": "56ac3c6fb4f5fbceb74c9695dce28ff6366bb8821c36b44e03037a83631e5316",
    ROOT
    / "rust/src/jobs/forecast_local_calendar.rs": "bcee748606af0d5056113d7133b8bebd06d09f431995d46195e67b1bb0afd026",
    ROOT
    / "rust/src/jobs/forecast_local_calendar_tests.rs": "cd0e136c6eb225197678758d736e327fe22717740ac90203004fc415f7dec57b",
    ROOT
    / "rust/src/jobs/forecast_local_calendar_node_fixture.cjs": "62778e0dc4c7533bebb80c422316453b2b022783367b639878231ce3e78b5c12",
}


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


def extract_protocol(output: str) -> str:
    """extract the one marker-delimited Rust differential protocol."""
    begin = "forecast local calendar oracle begin"
    end = "forecast local calendar oracle end"
    # duplicated or missing markers invalidate the oracle run
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"Rust local calendar oracle markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def verify_source_shape(source: Path, coordinator: Path) -> None:
    """reject ambient timezone inference and drift in the narrow clock type."""
    text = source.read_text(encoding="utf-8")
    # the authority must not read a host timezone or import a date package
    for forbidden in (
        "std::env",
        "chrono",
        "time::",
        "unsafe",
        "TZ=",
    ):
        # stop at the first forbidden ambient or dependency path
        if forbidden in text:
            raise RuntimeError(f"local calendar inferred timezone state: {forbidden}")
    required = (
        "pub enum ForecastServerLocalZone",
        "ForecastServerLocalZone::Utc",
        "ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif",
        "impl ForecastLocalCalendarProjection for ForecastLocalCalendarAuthority",
        "impl ForecastScheduleCalendarProjection for ForecastLocalCalendarAuthority",
        "pub fn project_held_slot_clock",
        "pub fn observe_weight_local_time",
        "pub fn observe_weight_weeks",
        "pub(super) fn format_forecast_local_clock",
        "pub fn format_cancelled_label",
        "OutsideReviewedOffsetEvidence",
        "REVIEWED_START_MILLIS..REVIEWED_END_MILLIS",
    )
    # require every explicit-evidence and existing-trait boundary
    for snippet in required:
        # a missing boundary would weaken the held integration contract
        if snippet not in text:
            raise RuntimeError(f"local calendar invariant drifted: {snippet}")

    coordinator_text = coordinator.read_text(encoding="utf-8")
    clock = re.search(
        r"pub struct HeldForecastSlotClock\s*\{(?P<body>.*?)\n\}",
        coordinator_text,
        re.DOTALL,
    )
    # inspect only the shared type shape so unrelated coordinator work stays unpinned
    if clock is None:
        raise RuntimeError("HeldForecastSlotClock declaration missing")
    fields = re.findall(r"pub\s+(\w+)\s*:\s*(\w+)\s*,", clock.group("body"))
    expected = [
        ("time_milliseconds", "f64"),
        ("hour_seconds", "f64"),
        ("local_hour", "f64"),
        ("local_minute", "f64"),
    ]
    # exact fields prevent the narrow compile stub from masking type drift
    if fields != expected:
        raise RuntimeError(f"HeldForecastSlotClock shape drifted: {fields}")


def compare_protocol(node_output: str, rust_output: str, profile: str) -> int:
    """require exact ordered binary64 and local-calendar observations."""
    rust_protocol = extract_protocol(rust_output)
    # reject any changed value, order, transition edge or millisecond payload
    if not node_output or rust_protocol != node_output:
        raise RuntimeError(
            f"forecast local calendar {profile} differential mismatch\n"
            f"--- held TypeScript ---\n{node_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    return len(node_output.splitlines())


def main() -> None:
    """pin evidence, compile both profiles and compare all closed vectors."""
    # replaced tools, Luxon, TypeScript or offset evidence invalidate this proof
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop at the first artifact outside this reviewed evidence set
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")

    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_local_calendar.rs"
    tests = jobs / "forecast_local_calendar_tests.rs"
    node_fixture = jobs / "forecast_local_calendar_node_fixture.cjs"
    coordinator = jobs / "forecast_schedule_coordinator.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    candidates = jobs / "forecast_historical_candidates.rs"
    weight = jobs / "forecast_historical_sample_weight.rs"
    schedule_read = jobs / "forecast_schedule_read_prepare.rs"
    pacific = ROOT / "rust/src/ssr/pacific_projection.rs"
    verify_source_shape(source, coordinator)

    # keep every generated compiler artifact on the approved memory-backed mount
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-local-calendar-"
    ) as directory:
        scratch = Path(directory)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", source, tests)
        run(scratch, NODE, "--check", node_fixture)
        node_output = run(scratch, NODE, node_fixture, "--emit").strip()

        harness = scratch / "forecast_local_calendar_harness.rs"
        harness.write_text(
            "#![allow(dead_code)]\n"
            f'#[path = r"{pacific}"] pub mod pacific_projection;\n'
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{candidates}"] pub mod forecast_historical_candidates;\n'
            f'    #[path = r"{weight}"] pub mod forecast_historical_sample_weight;\n'
            "    pub mod forecast_schedule_coordinator {\n"
            "        #[derive(Clone, Copy, Debug)]\n"
            "        pub struct HeldForecastSlotClock {\n"
            "            pub time_milliseconds: f64,\n"
            "            pub hour_seconds: f64,\n"
            "            pub local_hour: f64,\n"
            "            pub local_minute: f64,\n"
            "        }\n"
            "    }\n"
            f'    #[path = r"{schedule_read}"] pub mod forecast_schedule_read_prepare;\n'
            f'    #[path = r"{source}"] pub mod forecast_local_calendar;\n'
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
            scratch / "forecast_local_calendar.rmeta",
        )

        debug_binary = scratch / "forecast-local-calendar-debug"
        optimized_binary = scratch / "forecast-local-calendar-optimized"
        run(scratch, RUST / "rustc", *flags, "-o", debug_binary)
        run(scratch, RUST / "rustc", *flags, "-O", "-o", optimized_binary)
        test_output = run(
            scratch,
            debug_binary,
            "jobs::forecast_local_calendar::tests::",
        )
        # pin the complete local authority test count instead of an empty filter
        if "6 passed; 0 failed" not in test_output:
            raise RuntimeError(f"local calendar tests incomplete:\n{test_output}")

        oracle_environment = {
            "FORECAST_LOCAL_CALENDAR_EMIT_ORACLE": "1",
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "PATH": f"{RUST}:/usr/bin:/bin",
            "RUST_BACKTRACE": "0",
            "TMPDIR": str(scratch),
            "TZ": "Asia/Kathmandu",
        }
        oracle_arguments = [
            "jobs::forecast_local_calendar::tests::closed_luxon_oracle_vectors",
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
    # pin every fixed input and reviewed transition-adjacent observation
    if observations != 426:
        raise RuntimeError(
            f"unexpected local calendar observation count: {observations}"
        )
    print(
        "forecast local calendar differential: "
        f"{observations} held Luxon observations matched in debug and optimized builds"
    )
    print("forecast local calendar authority: 6 focused Rust tests passed")
    print(
        "forecast local calendar isolation: read-only mounts, no network, tmpfs outputs"
    )


# execute only as the bounded command-line checker
if __name__ == "__main__":
    main()
