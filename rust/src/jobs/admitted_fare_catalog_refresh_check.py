#!/usr/bin/env python3
"""Compile and run isolated admitted fare catalog refresh tests."""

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
    """Remove only unrelated sink tests from this isolated harness."""
    # exact marker count fails closed on source drift
    if source.count(SINK_TEST_MODULE) != 1:
        raise RuntimeError("current scheduler job-sink test boundary drifted")
    return source.replace(SINK_TEST_MODULE, "\n")


def verify_typescript_source(fare_source: str, registry_source: str) -> None:
    """Pin the held today barrier, detached due boundary and registry order."""
    required_fare = [
        "const FARE_WARM_CONCURRENCY = 3;",
        "await Promise.all(",
        ".slice(index, index + FARE_WARM_CONCURRENCY)",
        "Math.floor(now.getTime() / 1000) - 6 * 60 * 60",
        "findRefreshCandidates(before, 12)",
        "warmFareCatalogInBackground(adapter, store, request);",
        ".catch(() =>",
        ".finally(() => inFlight.delete(key))",
    ]
    # every source literal owns one actor behavior
    for snippet in required_fare:
        if snippet not in fare_source:
            raise RuntimeError(f"fare cache source drifted: {snippet}")
    # the registry must await today before dispatching detached due warms
    if (
        "await warmTodayFareCatalogs();\n      await warmDueFareCatalogs();"
        not in registry_source
    ):
        raise RuntimeError("fare catalog registry order drifted")


def main() -> None:
    """Format, lint, compile and run fare catalog custody tests."""
    # replaced compiler tools invalidate local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    verify_typescript_source(
        (ROOT / "server/lib/fareCache.ts").read_text(encoding="utf-8"),
        (ROOT / "server/lib/admin/operations.ts").read_text(encoding="utf-8"),
    )
    source = jobs / "admitted_fare_catalog_refresh.rs"
    tests = jobs / "admitted_fare_catalog_refresh_tests.rs"
    core = jobs / "fare_catalog_refresh.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", core, source, tests)

    # generated compiler artifacts remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-fare-catalog-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        sink_contract = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "admitted_fare_catalog_harness.rs"
        binary = scratch / "admitted-fare-catalog-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text(
                    encoding="utf-8"
                )
            ),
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
            "current_scheduler_registrations",
            "current_scheduler_clock",
            "current_scheduler_queue",
            "current_scheduler_startup",
            "current_scheduler_owner_dispatch",
            "current_scheduler_direct_jobs",
            "fare_catalog_refresh",
            "admitted_fare_catalog_refresh",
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
            "pub mod openai_camera_refresh {\n"
            "    pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "    pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            f"{module_text}"
            f'#[path = r"{sink_contract}"]\n'
            "pub mod current_scheduler_job_sink;\n"
            "pub mod persistence {\n"
            f'    #[path = r"{ROOT / "rust/src/persistence/admin_operation_sql.rs"}"]\n'
            "    pub mod admin_operation_sql;\n"
            "}\n"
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
            scratch / "admitted-fare-catalog.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        actor_output = run(binary, "admitted_fare_catalog_refresh::tests::")
        core_output = run(
            binary,
            "fare_catalog_refresh::tests::",
            "--skip",
            "admitted_fare_catalog_refresh::tests::",
        )

    actor_count = passed_tests(actor_output, "admitted fare catalog refresh")
    core_count = passed_tests(core_output, "fare catalog core")
    # pin admitted custody and existing helper regressions
    if (actor_count, core_count) != (6, 6):
        raise RuntimeError(
            f"fare catalog test counts changed: actor={actor_count}, core={core_count}"
        )
    print(
        f"admitted fare catalog refresh: {actor_count} actor and {core_count} core tests passed "
        "(no live database, providers, credentials, timers or network)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
