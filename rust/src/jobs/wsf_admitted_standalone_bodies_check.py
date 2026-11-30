#!/usr/bin/env python3
"""Compile and run isolated scheduled standalone WSF body tests."""

from __future__ import annotations

import hashlib
import tempfile
from pathlib import Path

from current_scheduler_job_sink_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    passed_tests,
    run,
)

SINK_TEST_MODULE = (
    '\n#[cfg(test)]\n#[path = "current_scheduler_job_sink_tests.rs"]\nmod tests;\n'
)


def product_job_sink(source: str) -> str:
    """Remove only the unrelated shared job-sink test module from this isolated harness."""
    # exact marker count fails closed on source drift
    if source.count(SINK_TEST_MODULE) != 1:
        raise RuntimeError("current scheduler job-sink test boundary drifted")
    return source.replace(SINK_TEST_MODULE, "\n")


def main() -> None:
    """Format, lint, compile and execute the standalone body contract."""
    # replaced compiler tools invalidate local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    source = jobs / "wsf_admitted_standalone_bodies.rs"
    tests = jobs / "wsf_admitted_standalone_bodies_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)

    # generated harnesses and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-admitted-standalone-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        sink_contract = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "wsf_admitted_standalone_harness.rs"
        binary = scratch / "wsf-admitted-standalone-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_contract.write_text(
            product_job_sink(
                (jobs / "current_scheduler_job_sink.rs").read_text(encoding="utf-8")
            ),
            encoding="utf-8",
        )
        modules = [
            "schedule",
            "ownership",
            "admin_operation",
            "admin_operation_acquisition",
            "admin_operation_run",
            "ad_exposure_cleanup",
            "automatic_leaderboard_cleanup",
            "supporter_entitlement_reconcile",
            "supporter_provider_action_window_cleanup",
            "wsf_seed",
            "wsf_short_refresh",
            "current_scheduler_registrations",
            "current_scheduler_clock",
            "current_scheduler_queue",
            "current_scheduler_startup",
            "current_scheduler_owner_dispatch",
            "current_scheduler_direct_jobs",
            "wsf_long_refresh",
            "wsf_admitted_long_child",
            "wsf_normal_route_vessels",
            "wsf_admitted_standalone_bodies",
        ]
        module_text = "".join(
            f'#[path = r"{jobs / (name + ".rs")}"]\npub mod {name};\n'
            for name in modules
        )
        reexports = ", ".join([*modules, "current_scheduler_job_sink"])
        harness.write_text(
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            "}\n"
            "pub mod openai_camera_refresh {\n"
            "    pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "    pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            f"{module_text}"
            f'#[path = r"{sink_contract}"]\n'
            "pub mod current_scheduler_job_sink;\n"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "wsf-admitted-standalone.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        output = run(binary, "wsf_admitted_standalone_bodies::tests::")

    count = passed_tests(output, "WSF admitted standalone bodies")
    # pin every focused standalone regression
    if count != 10:
        raise RuntimeError(f"WSF admitted standalone test count changed: {count}")
    print(
        f"WSF admitted standalone bodies: {count} isolated tests passed "
        "(no timers, database, providers, credentials or network)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
