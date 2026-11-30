#!/usr/bin/env python3
"""Compare exact TypeScript candidate semantics with the isolated Rust projection."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import tempfile


ORACLE_BEGIN = "native candidate semantics oracle begin"
ORACLE_END = "native candidate semantics oracle end"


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
    """Compile the isolated semantic module and compare exact TypeScript fixtures."""
    repo = Path(__file__).resolve().parents[3]
    semantic_source = repo / "rust/src/http/native_candidate_semantics.rs"
    policy_source = repo / "rust/src/contract/generated_native_checkin_policy.rs"
    oracle = repo / "rust/src/http/native_candidate_semantics_oracle.cjs"
    environment = os.environ.copy()
    node = environment.get("NODE", "node")
    rustc = environment.get("RUSTC", "rustc")
    typescript_output = run(
        [node, str(oracle), "--emit"], cwd=repo, environment=environment
    ).strip()
    # create only a temporary crate root that supplies the generated schema module
    with tempfile.TemporaryDirectory() as directory:
        directory_path = Path(directory)
        harness = directory_path / "native_candidate_semantics_harness.rs"
        binary = directory_path / "native-candidate-semantics-tests"
        harness.write_text(
            "pub mod body_policy {\n"
            f'    #[path = r"{policy_source}"]\n'
            "    pub mod native_checkin_policy;\n"
            "}\n"
            f'#[path = r"{semantic_source}"]\n'
            "mod native_candidate_semantics;\n",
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
            "NATIVE_CANDIDATE_SEMANTICS_EMIT_ORACLE": "1"
        }
        rust_output = run(
            [
                str(binary),
                "native_candidate_semantics::tests::closed_oracle_vectors",
                "--exact",
                "--nocapture",
            ],
            cwd=repo,
            environment=rust_environment,
        )
    rust_protocol = extract_rust_protocol(rust_output)
    # report complete protocols without attempting an allowlist or compatibility fallback
    if rust_protocol != typescript_output:
        raise RuntimeError(
            "native candidate semantics differential mismatch\n"
            f"--- TypeScript ---\n{typescript_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    case_count = len(typescript_output.splitlines())
    print(f"native candidate semantics differential: {case_count} cases passed")


# execute only as a narrow command-line checker
if __name__ == "__main__":
    main()
