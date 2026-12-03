#!/usr/bin/env python3
"""Compare actual TypeScript startup registrations with the inert Rust plan."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "current scheduler registrations oracle begin"
ORACLE_END = "current scheduler registrations oracle end"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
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
    "HOME": "/tmp/current-scheduler-registrations-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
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
        check=True,
        cwd=ROOT,
        env=environment or ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    return completed.stdout


def extract_rust_protocol(output: str) -> str:
    """Extract the single marker-delimited Rust fixture protocol."""
    # reject missing or duplicated markers instead of accepting partial output
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust scheduler oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def extract_admin_operation_contract(source: str) -> str:
    """Reuse the existing typed Rust admin-operation enum without copying it."""
    start_marker = "/// every current operation registry key"
    end_marker = "/// exact operation lease status vocabulary"
    # fail closed if either reviewed boundary has moved or duplicated
    if source.count(start_marker) != 1 or source.count(end_marker) != 1:
        raise RuntimeError("admin operation contract boundary drifted")
    start = source.index(start_marker)
    end = source.index(end_marker)
    return source[start:end]


def main() -> None:
    """Compile, lint and compare every current startup registration branch."""
    # reject unreviewed tool replacement before executing source fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned tool mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    schedule_source = ROOT / "rust/src/jobs/schedule.rs"
    registration_source = ROOT / "rust/src/jobs/current_scheduler_registrations.rs"
    registration_tests = ROOT / "rust/src/jobs/current_scheduler_registrations_tests.rs"
    oracle = ROOT / "rust/src/jobs/current_scheduler_registrations_node_oracle.cjs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        registration_source,
        registration_tests,
    )
    run(NODE, "--check", oracle, isolated=True)
    typescript_output = run(NODE, oracle, "--emit", isolated=True).strip()

    # create only one bounded temporary crate and extracted contract boundary
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-registrations-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        harness = scratch / "current_scheduler_registrations_harness.rs"
        binary = scratch / "current-scheduler-registrations-tests"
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
            "pub mod current_scheduler_registrations;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "current-scheduler-registrations.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(binary, "current_scheduler_registrations::tests::", isolated=True)
        rust_environment = ENVIRONMENT | {
            "CURRENT_SCHEDULER_REGISTRATIONS_EMIT_ORACLE": "1"
        }
        rust_output = run(
            binary,
            "current_scheduler_registrations::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )

    rust_protocol = extract_rust_protocol(rust_output)
    # compare every source-ordered observation without a compatibility allowlist
    if rust_protocol != typescript_output:
        raise RuntimeError(
            "current scheduler registrations differential mismatch\n"
            f"--- TypeScript ---\n{typescript_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    observations = len(typescript_output.splitlines())
    print(
        "current scheduler registrations differential: "
        f"{observations} exact-source observations passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
