#!/usr/bin/env python3
"""Compare exact TypeScript forecast helpers with the isolated Rust projection."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import tempfile


ORACLE_BEGIN = "forecast slot context oracle begin"
ORACLE_END = "forecast slot context oracle end"


def run(command: list[str], *, cwd: Path, environment: dict[str, str]) -> str:
    """Run one closed checker process and return its standard output."""
    completed = subprocess.run(
        command,
        check=True,
        cwd=cwd,
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    return completed.stdout


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust fixture protocol."""
    # missing markers indicate a changed test harness rather than a semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust oracle markers missing:\n{output}")
    body = output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0]
    return body.strip()


def main() -> None:
    """Compile the isolated Rust test and compare it with exact transpiled TypeScript."""
    repo = Path(__file__).resolve().parents[3]
    rust_source = repo / "rust/src/jobs/forecast_slot_context.rs"
    oracle = repo / "rust/src/jobs/forecast_slot_context_oracle.cjs"
    environment = os.environ.copy()
    node = environment.get("NODE", "node")
    rustc = environment.get("RUSTC", "rustc")
    typescript_output = run(
        [node, str(oracle), "--emit"], cwd=repo, environment=environment
    ).strip()
    # use an automatically removed temporary binary for the isolated projection
    with tempfile.TemporaryDirectory() as directory:
        binary = Path(directory) / "forecast-slot-context-tests"
        run(
            [
                rustc,
                "--edition=2024",
                "--test",
                "-D",
                "warnings",
                str(rust_source),
                "-o",
                str(binary),
            ],
            cwd=repo,
            environment=environment,
        )
        rust_environment = environment | {
            "FORECAST_SLOT_CONTEXT_EMIT_ORACLE": "1"
        }
        rust_output = run(
            [
                str(binary),
                "tests::closed_oracle_vectors",
                "--exact",
                "--nocapture",
            ],
            cwd=repo,
            environment=rust_environment,
        )
    rust_protocol = extract_rust_protocol(rust_output)
    # report the first complete protocol mismatch without attempting a fallback
    if rust_protocol != typescript_output:
        raise RuntimeError(
            "forecast slot context differential mismatch\n"
            f"--- TypeScript ---\n{typescript_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    case_count = len(typescript_output.splitlines())
    print(f"forecast slot context differential: {case_count} cases passed")


# execute only as a narrow command-line checker
if __name__ == "__main__":
    main()
