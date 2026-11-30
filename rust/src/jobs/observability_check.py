#!/usr/bin/env python3
"""Verify compiler-derived observability contracts and exact source calculations."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
CONTRACT = ROOT / "rust/src/contract/generated_observability.rs"
MODULE = JOBS / "observability.rs"
TESTS = JOBS / "observability_tests.rs"
ORACLE = JOBS / "observability_node_oracle.cjs"
GENERATOR = ROOT / "rust/tools/generate-observability-contract.mjs"
GENERATOR_TESTS = ROOT / "rust/tools/generate-observability-contract.test.mjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
BWRAP = Path("/usr/bin/bwrap")
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
TOOL_HASHES = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
}
ORACLE_BEGIN = "observability oracle begin"
ORACLE_END = "observability oracle end"
ENVIRONMENT = {
    "HOME": "/tmp",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}
EXPECTED_NODE_COUNTS = {
    "cancelled": 0,
    "fail": 0,
    "pass": 4,
    "skipped": 0,
    "suites": 0,
    "tests": 4,
    "todo": 0,
}
EXPECTED_RUST_TESTS = {
    "jobs::observability::tests::availability_matches_source_guards",
    "jobs::observability::tests::closed_oracle_vectors",
    "jobs::observability::tests::generated_contract_preserves_wire_literals",
    "jobs::observability::tests::operation_lag_preserves_date_parse_order",
    "jobs::observability::tests::percentile_and_rate_match_javascript_edges",
    "jobs::observability::tests::source_age_preserves_date_parse_order",
}


def digest(path: Path) -> str:
    """Return one exact executable identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def run(
    *command: object,
    isolated: bool = False,
    sandbox: Path | None = None,
    environment: dict[str, str] | None = None,
) -> str:
    """Run one closed check and return its standard output."""
    arguments = [str(value) for value in command]
    # choose one isolation boundary without composing incompatible roots
    if isolated and sandbox is not None:
        raise ValueError("run cannot combine unshare and read-only mount sandboxing")
    if sandbox is not None:
        prefix = [
            str(BWRAP),
            "--unshare-net",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--bind",
            str(sandbox),
            "/tmp",
            "--dir",
            "/dev/shm",
            "--bind",
            str(sandbox),
            "/dev/shm",
            "--chdir",
            str(ROOT),
        ]
    else:
        prefix = ISOLATION if isolated else []
    try:
        completed = subprocess.run(
            [*prefix, *arguments],
            check=True,
            cwd=ROOT,
            env=environment or ENVIRONMENT,
            capture_output=True,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(
            f"command failed: {' '.join(arguments)}\n{error.stdout}{error.stderr}"
        ) from error
    return completed.stdout


def rust_protocol(output: str) -> str:
    """Extract one marker-delimited Rust differential protocol."""
    # reject missing or duplicate markers before comparing partial output
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust observability oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def require_node_counts(output: str) -> None:
    """Require exact anchored Node TAP summary counts."""
    counts: dict[str, int] = {}
    # accept only the seven reviewed integer summary labels
    for line in output.splitlines():
        match = re.fullmatch(
            r"ℹ (tests|suites|pass|fail|cancelled|skipped|todo) ([0-9]+)", line
        )
        if match:
            counts[match.group(1)] = int(match.group(2))
    if counts != EXPECTED_NODE_COUNTS:
        raise RuntimeError(f"observability generator TAP counts changed: {counts}")


def require_rust_inventory(output: str) -> None:
    """Require the exact focused Rust test inventory."""
    names = {
        match.group(1)
        for line in output.splitlines()
        if (match := re.fullmatch(r"(.+): test", line))
    }
    if names != EXPECTED_RUST_TESTS:
        raise RuntimeError(
            f"observability Rust test inventory changed: {sorted(names)}"
        )
    if not re.search(r"(?m)^6 tests, 0 benchmarks$", output):
        raise RuntimeError(f"observability Rust inventory summary changed:\n{output}")


def require_rust_summary(output: str) -> None:
    """Require one exact anchored successful Rust summary."""
    summary = re.compile(
        r"^test result: ok\. 6 passed; 0 failed; 0 ignored; 0 measured; "
        r"0 filtered out; finished in [0-9]+(?:\.[0-9]+)?s$",
        re.MULTILINE,
    )
    if len(summary.findall(output)) != 1:
        raise RuntimeError(f"observability Rust test summary changed:\n{output}")


def write_harness(path: Path) -> None:
    """Write one public dependency-free crate root around the actual modules."""
    path.write_text(
        "pub mod contract {\n"
        f'    #[path = r"{CONTRACT}"]\n'
        "    pub mod generated_observability;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{MODULE}"]\n'
        "    pub mod observability;\n"
        "}\n",
        encoding="utf-8",
    )


def main() -> None:
    """Generate lint compile execute and compare every observability boundary."""
    # reject tool replacement before executing canonical source
    for tool, expected in TOOL_HASHES.items():
        actual = digest(tool)
        if actual != expected:
            raise RuntimeError(
                f"unrecognized {tool}: expected {expected}; received {actual}"
            )

    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        CONTRACT,
        MODULE,
        TESTS,
    )
    run(
        NODE,
        PRETTIER,
        "--check",
        GENERATOR,
        GENERATOR_TESTS,
        ORACLE,
        isolated=True,
    )
    run(NODE, "--check", GENERATOR, isolated=True)
    run(NODE, "--check", GENERATOR_TESTS, isolated=True)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-observability-oracle-"
    ) as oracle_directory:
        oracle_scratch = Path(oracle_directory)
        run(NODE, "--check", ORACLE, sandbox=oracle_scratch)
        run(NODE, ORACLE, "--self-test", sandbox=oracle_scratch)
        expected_protocol = run(NODE, ORACLE, "--emit", sandbox=oracle_scratch).strip()
    run(NODE, GENERATOR, "--check", isolated=True)
    generator_tests = run(
        NODE,
        "--test",
        GENERATOR_TESTS,
        isolated=True,
    )
    require_node_counts(generator_tests)
    # pin all exact-source observation names before compiling the candidate
    if len(expected_protocol.splitlines()) != 46:
        raise RuntimeError("observability Node oracle case count changed")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-observability-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "observability_harness.rs"
        write_harness(harness)
        library_flags = [
            "--edition=2024",
            "--crate-type=lib",
            "-Dwarnings",
            harness,
        ]
        test_flags = ["--edition=2024", "--test", "-Dwarnings", harness]
        # require warning-denied library and test surfaces
        for flags, name in (
            (library_flags, "library"),
            (test_flags, "test"),
        ):
            run(
                RUST / "clippy-driver",
                *flags,
                "--emit=metadata",
                "-o",
                scratch / f"observability-{name}.rmeta",
            )
        run(
            RUST / "rustc",
            *library_flags,
            "-o",
            scratch / "libobservability.rlib",
        )

        # execute identical focused tests and differential output in both profiles
        for level in ("0", "3"):
            binary = scratch / f"observability-tests-opt-{level}"
            run(
                RUST / "rustc",
                *test_flags,
                "-C",
                f"opt-level={level}",
                "-o",
                binary,
            )
            inventory = run(binary, "--list", isolated=True)
            require_rust_inventory(inventory)
            focused = run(
                binary,
                "jobs::observability::tests::",
                isolated=True,
            )
            require_rust_summary(focused)
            emitted = run(
                binary,
                "jobs::observability::tests::closed_oracle_vectors",
                "--exact",
                "--nocapture",
                isolated=True,
                environment=ENVIRONMENT | {"OBSERVABILITY_EMIT_ORACLE": "1"},
            )
            actual_protocol = rust_protocol(emitted)
            if actual_protocol != expected_protocol:
                raise RuntimeError(
                    "observability exact-source differential mismatch\n"
                    f"profile={level}\n"
                    f"--- TypeScript ---\n{expected_protocol}\n"
                    f"--- Rust ---\n{actual_protocol}\n"
                )

    print(
        "observability contract and compute: 4 generator mutation tests, "
        "46 exact-source observations and 6+6 Rust tests passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
