#!/usr/bin/env python3
"""Compare bounded Rust recurrence and delivery with pinned node-schedule."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "node_modules/node-schedule/lib/Invocation.js": "db7a47b73958e67308b0be50992e8243f7c5bf322ac43cea34693e8fb9628253",
    ROOT
    / "node_modules/node-schedule/package.json": "17694b941e34b1e03708fe78b41853a0e5a424b3f8975ae9f09f0f85f1c9ca4d",
    ROOT
    / "node_modules/sorted-array-functions/index.js": "d55ef3895f7d88805d4d6eeab000bdc8d393cb55ec4784e6242a5e09cbe2b14e",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENVIRONMENT = {
    "HOME": "/tmp/current-scheduler-clock-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "Asia/Kathmandu",
}


def run(
    *command: object,
    isolated: bool = False,
    environment: dict[str, str] | None = None,
) -> str:
    """Run one pinned checker process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments] if isolated else arguments,
        check=False,
        cwd=ROOT,
        env=environment or ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    # preserve compiler and oracle diagnostics instead of hiding captured failures
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_rust_protocol(output: str, name: str) -> str:
    """Extract the single marker-delimited Rust fixture protocol."""
    begin = f"current scheduler {name} oracle begin"
    end = f"current scheduler {name} oracle end"
    # reject missing or duplicated markers instead of accepting partial output
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"Rust scheduler {name} oracle markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def compare_protocol(node_output: str, rust_output: str, name: str) -> int:
    """Count exact ordered Node/Rust observations with no compatibility allowlist."""
    rust_protocol = extract_rust_protocol(rust_output, name)
    # mismatched order, values, or missing observations all fail the differential
    if not node_output or rust_protocol != node_output:
        raise RuntimeError(
            f"current scheduler {name} differential mismatch\n"
            f"--- node-schedule ---\n{node_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    return len(node_output.splitlines())


def extract_admin_operation_contract(source: str) -> str:
    """Reuse the existing typed Rust admin-operation enum for planner fixtures."""
    start_marker = "/// every current operation registry key"
    end_marker = "/// exact operation lease status vocabulary"
    # fail closed if either reviewed boundary has moved or duplicated
    if source.count(start_marker) != 1 or source.count(end_marker) != 1:
        raise RuntimeError("admin operation contract boundary drifted")
    start = source.index(start_marker)
    end = source.index(end_marker)
    return source[start:end]


def main() -> None:
    """Compile, lint and compare actual cadence, DST and wakeup cases."""
    # reject unreviewed tool or installed scheduler replacement before execution
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned artifact mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    schedule_source = ROOT / "rust/src/jobs/schedule.rs"
    registration_source = ROOT / "rust/src/jobs/current_scheduler_registrations.rs"
    clock_source = ROOT / "rust/src/jobs/current_scheduler_clock.rs"
    clock_tests = ROOT / "rust/src/jobs/current_scheduler_clock_tests.rs"
    timezone_source = ROOT / "rust/src/jobs/current_scheduler_timezones.rs"
    timezone_tests = ROOT / "rust/src/jobs/current_scheduler_timezones_tests.rs"
    ownership_source = ROOT / "rust/src/jobs/ownership.rs"
    queue_source = ROOT / "rust/src/jobs/current_scheduler_queue.rs"
    queue_tests = ROOT / "rust/src/jobs/current_scheduler_queue_tests.rs"
    startup_source = ROOT / "rust/src/jobs/current_scheduler_startup.rs"
    startup_tests = ROOT / "rust/src/jobs/current_scheduler_startup_tests.rs"
    owner_dispatch_source = ROOT / "rust/src/jobs/current_scheduler_owner_dispatch.rs"
    owner_dispatch_tests = (
        ROOT / "rust/src/jobs/current_scheduler_owner_dispatch_tests.rs"
    )
    pacific_source = ROOT / "rust/src/ssr/pacific_projection.rs"
    oracle = ROOT / "rust/src/jobs/current_scheduler_clock_node_oracle.cjs"
    queue_oracle = ROOT / "rust/src/jobs/current_scheduler_queue_node_oracle.cjs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        clock_source,
        clock_tests,
        timezone_source,
        timezone_tests,
        queue_source,
        queue_tests,
        startup_source,
        startup_tests,
        owner_dispatch_source,
        owner_dispatch_tests,
        pacific_source,
    )
    run(NODE, "--check", oracle, isolated=True)
    typescript_output = run(NODE, oracle, "--emit", isolated=True).strip()
    run(NODE, "--check", queue_oracle, isolated=True)
    node_queue_output = run(NODE, queue_oracle, "--emit", isolated=True).strip()

    # create only one private bounded temporary crate under memory-backed storage
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-clock-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        harness = scratch / "current_scheduler_clock_harness.rs"
        binary = scratch / "current-scheduler-clock-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        harness.write_text(
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            f'#[path = r"{schedule_source}"]\n'
            "pub mod schedule;\n"
            f'#[path = r"{registration_source}"]\n'
            "pub mod current_scheduler_registrations;\n"
            f'#[path = r"{clock_source}"]\n'
            "pub mod current_scheduler_clock;\n"
            f'#[path = r"{pacific_source}"]\n'
            "pub mod pacific_projection;\n"
            f'#[path = r"{timezone_source}"]\n'
            "pub mod current_scheduler_timezones;\n"
            f'#[path = r"{ownership_source}"]\n'
            "pub mod ownership;\n"
            f'#[path = r"{queue_source}"]\n'
            "pub mod current_scheduler_queue;\n"
            f'#[path = r"{startup_source}"]\n'
            "pub mod current_scheduler_startup;\n"
            f'#[path = r"{owner_dispatch_source}"]\n'
            "pub mod current_scheduler_owner_dispatch;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "current-scheduler-clock.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(binary, "current_scheduler_clock::tests::", isolated=True)
        queue_output = run(binary, "current_scheduler_queue::tests::", isolated=True)
        startup_output = run(
            binary, "current_scheduler_startup::tests::", isolated=True
        )
        owner_dispatch_output = run(
            binary, "current_scheduler_owner_dispatch::tests::", isolated=True
        )
        owner_dispatch_tests_passed = sum(
            line.endswith("... ok") for line in owner_dispatch_output.splitlines()
        )
        # pin the complete composed-owner contract instead of accepting an empty filter
        if owner_dispatch_tests_passed != 8:
            raise RuntimeError(
                "current scheduler owner dispatch tests incomplete:\n"
                f"{owner_dispatch_output}"
            )
        timezone_output = run(
            binary, "current_scheduler_timezones::tests::", isolated=True
        )
        # require the pinned evidence ownership tests in addition to the differential
        if "3 passed; 0 failed" not in timezone_output:
            raise RuntimeError(
                f"current scheduler timezone tests incomplete:\n{timezone_output}"
            )
        rust_environment = ENVIRONMENT | {"CURRENT_SCHEDULER_CLOCK_EMIT_ORACLE": "1"}
        rust_output = run(
            binary,
            "current_scheduler_clock::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )
        rust_queue_output = run(
            binary,
            "current_scheduler_queue::tests::node_schedule_differential_trace",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=ENVIRONMENT | {"CURRENT_SCHEDULER_QUEUE_EMIT_ORACLE": "1"},
        )

    observations = compare_protocol(typescript_output, rust_output, "clock")
    # count only deliveries, excluding the shared initial and final queue dates
    deliveries = compare_protocol(node_queue_output, rust_queue_output, "queue") - 2
    print(
        "current scheduler clock differential: "
        f"{observations} pinned node-schedule observations passed"
    )
    print("current scheduler timezone adapter: 3 shared-projection tests passed")
    print(
        f"current scheduler queue: {deliveries} node-schedule deliveries matched; "
        f"{sum(line.endswith('... ok') for line in queue_output.splitlines())} Rust tests passed"
    )
    print(
        "current scheduler startup: "
        f"{sum(line.endswith('... ok') for line in startup_output.splitlines())} "
        "owner-fenced one-shot tests passed"
    )
    print(
        "current scheduler owner dispatch: "
        f"{owner_dispatch_tests_passed} "
        "composed registration and delivery tests passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
