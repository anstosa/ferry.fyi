#!/usr/bin/env python3
"""Compare the exact TypeScript slot tail with the isolated Rust finalizer."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import tempfile


ORACLE_BEGIN = "forecast slot finalization oracle begin"
ORACLE_END = "forecast slot finalization oracle end"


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
    """Compile the isolated Rust module with coherence and compare exact TypeScript."""
    repo = Path(__file__).resolve().parents[3]
    finalization_source = repo / "rust/src/jobs/forecast_slot_finalization.rs"
    coherence_source = repo / "rust/src/jobs/forecast_coherence.rs"
    oracle = repo / "rust/src/jobs/forecast_slot_finalization_oracle.cjs"
    environment = os.environ.copy()
    node = environment.get("NODE", "node")
    rustc = environment.get("RUSTC", "rustc")
    typescript_output = run(
        [node, str(oracle), "--emit"], cwd=repo, environment=environment
    ).strip()
    # generate only a temporary module root for the real sibling dependency
    with tempfile.TemporaryDirectory() as directory:
        directory_path = Path(directory)
        harness = directory_path / "forecast_slot_finalization_harness.rs"
        binary = directory_path / "forecast-slot-finalization-tests"
        harness.write_text(
            f'#[path = r"{coherence_source}"]\n'
            "mod forecast_coherence;\n"
            f'#[path = r"{finalization_source}"]\n'
            "mod forecast_slot_finalization;\n",
            encoding="utf-8",
        )
        run(
            [
                rustc,
                "--edition=2024",
                "--test",
                "-D",
                "warnings",
                str(harness),
                "-o",
                str(binary),
            ],
            cwd=repo,
            environment=environment,
        )
        rust_environment = environment | {
            "FORECAST_SLOT_FINALIZATION_EMIT_ORACLE": "1"
        }
        rust_output = run(
            [
                str(binary),
                "forecast_slot_finalization::tests::closed_oracle_vectors",
                "--exact",
                "--nocapture",
            ],
            cwd=repo,
            environment=rust_environment,
        )
    rust_protocol = extract_rust_protocol(rust_output)
    # report complete protocols without attempting a compatibility fallback
    if rust_protocol != typescript_output:
        raise RuntimeError(
            "forecast slot finalization differential mismatch\n"
            f"--- TypeScript ---\n{typescript_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    case_count = len(typescript_output.splitlines())
    print(f"forecast slot finalization differential: {case_count} cases passed")


# execute only as a narrow command-line checker
if __name__ == "__main__":
    main()
