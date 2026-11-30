#!/usr/bin/env python3
"""Compile isolated native terminal configuration read SQL checks."""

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
    "HOME": "/tmp/native-terminal-config-read-sql-home",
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
    """Format, lint, compile and execute source-grounded read plans."""
    # reject unreviewed tool replacement before source-backed checks
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned tool mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    cleanup_source = ROOT / "rust/src/persistence/automatic_enrollment_cleanup.rs"
    sql_source = ROOT / "rust/src/persistence/native_terminal_config_read_sql.rs"
    sql_tests = ROOT / "rust/src/persistence/native_terminal_config_read_sql_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", sql_source, sql_tests)

    # compile one bounded temporary crate without a database or driver
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-terminal-config-read-sql-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "native_terminal_config_read_sql_harness.rs"
        binary = scratch / "native-terminal-config-read-sql-tests"
        harness.write_text(
            f'#[path = r"{cleanup_source}"]\n'
            "pub mod automatic_enrollment_cleanup;\n"
            f'#[path = r"{sql_source}"]\n'
            "pub mod native_terminal_config_read_sql;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-terminal-config-read-sql.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        output = run(
            binary,
            "native_terminal_config_read_sql::tests::",
            isolated=True,
        )

    # require every focused contract test to execute
    if "5 passed; 0 failed" not in output:
        raise RuntimeError(f"native terminal config read tests incomplete:\n{output}")
    print(
        "native terminal config read SQL contracts: 5 source-grounded tests passed "
        "(no database runtime claim)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
