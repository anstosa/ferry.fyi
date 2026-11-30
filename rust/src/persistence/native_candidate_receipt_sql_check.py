#!/usr/bin/env python3
"""Compile and run isolated native candidate receipt SQL checks."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
TOOL_HASHES = {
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
    "HOME": "/tmp/native-candidate-receipt-sql-home",
    "LC_ALL": "C",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}


def run(*command: object, isolated: bool = False) -> str:
    """Run one pinned checker process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments] if isolated else arguments,
        check=True,
        cwd=ROOT,
        env=ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    return completed.stdout


def main() -> None:
    """Format, lint, compile and execute the source-grounded receipt plans."""
    # reject unreviewed tool replacement before source-backed checks
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned tool mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    policy_source = ROOT / "rust/src/contract/generated_native_checkin_policy.rs"
    cleanup_source = ROOT / "rust/src/persistence/automatic_enrollment_cleanup.rs"
    revocation_source = ROOT / "rust/src/persistence/native_enrollment_revocation.rs"
    enrollment_sql_source = ROOT / "rust/src/persistence/native_enrollment_sql.rs"
    receipt_sql_source = ROOT / "rust/src/persistence/native_candidate_receipt_sql.rs"
    receipt_sql_tests = (
        ROOT / "rust/src/persistence/native_candidate_receipt_sql_tests.rs"
    )
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        receipt_sql_source,
        receipt_sql_tests,
    )

    # create one bounded temporary crate without a live database
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-candidate-receipt-sql-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "native_candidate_receipt_sql_harness.rs"
        binary = scratch / "native-candidate-receipt-sql-tests"
        harness.write_text(
            "#[allow(dead_code)]\n"
            f'#[path = r"{policy_source}"]\n'
            "mod native_checkin_policy;\n"
            "mod persistence {\n"
            f'#[path = r"{cleanup_source}"]\n'
            "pub mod automatic_enrollment_cleanup;\n"
            f'#[path = r"{revocation_source}"]\n'
            "pub mod native_enrollment_revocation;\n"
            f'#[path = r"{enrollment_sql_source}"]\n'
            "pub mod native_enrollment_sql;\n"
            f'#[path = r"{receipt_sql_source}"]\n'
            "pub mod native_candidate_receipt_sql;\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-candidate-receipt-sql.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        output = run(
            binary,
            "persistence::native_candidate_receipt_sql::tests::",
            isolated=True,
        )

    # require every source-grounded receipt test to execute
    if "8 passed; 0 failed" not in output:
        raise RuntimeError(f"native candidate receipt SQL tests incomplete:\n{output}")
    print(
        "native candidate receipt SQL contracts: 8 source-grounded statement/bind tests "
        "passed (no database runtime claim)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
