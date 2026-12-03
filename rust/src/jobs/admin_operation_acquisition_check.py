#!/usr/bin/env python3
"""Compile and run isolated admin-operation acquisition and run contract tests."""

from __future__ import annotations

import hashlib
import re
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
    "HOME": "/tmp/admin-operation-acquisition-home",
    "LC_ALL": "C",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}


def run(*command: object) -> str:
    """Run one pinned command without network access and return standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics for a failed compiler or test process
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_admin_operation_contract(source: str) -> str:
    """Extract the reviewed operation enum without compiling unrelated HTTP code."""
    start_marker = "/// every current operation registry key"
    end_marker = "/// exact operation lease status vocabulary"
    # reject moved or duplicated boundaries instead of accepting a partial contract
    if source.count(start_marker) != 1 or source.count(end_marker) != 1:
        raise RuntimeError("admin operation contract boundary drifted")
    start = source.index(start_marker)
    end = source.index(end_marker)
    return source[start:end]


def passed_tests(output: str, suite: str) -> int:
    """Return the exact passing count from one successful Rust test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # a missing summary means the requested filter did not prove its suite
    if match is None:
        raise RuntimeError(f"{suite} test summary missing:\n{output}")
    count = int(match.group(1))
    # reject a vacuous filter even when the test binary exits successfully
    if count == 0:
        raise RuntimeError(f"{suite} executed no tests:\n{output}")
    return count


def main() -> None:
    """Format, lint, compile and execute acquisition, run and SQL contract tests."""
    # reject an unreviewed local tool replacement before compiling source
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first changed executable so evidence stays reproducible
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    lease_model_source = ROOT / "rust/src/jobs/admin_operation.rs"
    ownership_source = ROOT / "rust/src/jobs/ownership.rs"
    acquisition_source = ROOT / "rust/src/jobs/admin_operation_acquisition.rs"
    acquisition_tests = ROOT / "rust/src/jobs/admin_operation_acquisition_tests.rs"
    run_source = ROOT / "rust/src/jobs/admin_operation_run.rs"
    run_tests = ROOT / "rust/src/jobs/admin_operation_run_tests.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        acquisition_source,
        acquisition_tests,
        run_source,
        run_tests,
        sql_source,
    )

    # keep every generated artifact on tmpfs and delete it on scope exit
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-operation-acquisition-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        harness = scratch / "admin_operation_acquisition_harness.rs"
        binary = scratch / "admin-operation-acquisition-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        harness.write_text(
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{ownership_source}"]\n'
            "    pub mod ownership;\n"
            f'    #[path = r"{lease_model_source}"]\n'
            "    pub mod admin_operation;\n"
            "    pub mod openai_camera_refresh {\n"
            "        pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "        pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "    }\n"
            f'    #[path = r"{acquisition_source}"]\n'
            "    pub mod admin_operation_acquisition;\n"
            f'    #[path = r"{run_source}"]\n'
            "    pub mod admin_operation_run;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "admin-operation-acquisition.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        acquisition_output = run(binary, "jobs::admin_operation_acquisition::tests::")
        run_output = run(binary, "jobs::admin_operation_run::tests::")
        sql_output = run(binary, "persistence::admin_operation_sql::tests::")

    acquisition_count = passed_tests(acquisition_output, "acquisition")
    run_count = passed_tests(run_output, "run")
    sql_count = passed_tests(sql_output, "SQL")
    print(
        "admin operation contracts: "
        f"{acquisition_count} isolated acquisition, {run_count} run and "
        f"{sql_count} SQL tests passed "
        "(no database or runtime claim)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
