#!/usr/bin/env python3
"""Compile and run isolated capacity-observation retention adapter and actor tests."""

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
    """Remove only unrelated shared sink tests from this isolated harness."""
    # exact marker count fails closed on source drift
    if source.count(SINK_TEST_MODULE) != 1:
        raise RuntimeError("current scheduler job-sink test boundary drifted")
    return source.replace(SINK_TEST_MODULE, "\n")


def verify_typescript_source(source: str) -> None:
    """Pin the source retention defaults and independently committed loop semantics."""
    required = [
        "export const CAPACITY_OBSERVATION_RETENTION_DAYS = 400;",
        "export const CAPACITY_OBSERVATION_RETENTION_BATCH_SIZE = 2_000;",
        "export const CAPACITY_OBSERVATION_RETENTION_MAX_BATCHES = 500;",
        "const cutoff = asOf - CAPACITY_OBSERVATION_RETENTION_SECONDS;",
        "for (let batch = 0; batch < maxBatches; batch += 1)",
        "await db.transaction(async (transaction)",
        'order: [["receivedAt", "ASC"]]',
        "skipLocked: true",
        "where: { receivedAt: { [Op.lt]: cutoff } }",
        "where: { id: { [Op.in]: rows.map(({ id }) => id) } }",
        "if (deletedInBatch < batchSize)",
        "exhaustedBatchBudget = batch === maxBatches - 1;",
    ]
    # reject any drift in the narrow source contract used by the cursor
    for snippet in required:
        if snippet not in source:
            raise RuntimeError(f"capacity observation source drifted: {snippet}")


def main() -> None:
    """Format, lint, compile and execute only the retention contracts."""
    # replaced compiler tools invalidate local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    persistence = ROOT / "rust/src/persistence"
    verify_typescript_source(
        (ROOT / "server/lib/capacityObservations.ts").read_text(encoding="utf-8")
    )
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    admin_sql_source = persistence / "admin_operation_sql.rs"
    adapter = persistence / "capacity_observation_retention_adapter.rs"
    adapter_tests = persistence / "capacity_observation_retention_adapter_tests.rs"
    core = jobs / "capacity_observation_retention.rs"
    actor = jobs / "admitted_capacity_observation_retention.rs"
    actor_tests = jobs / "admitted_capacity_observation_retention_tests.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        adapter,
        adapter_tests,
        core,
        actor,
        actor_tests,
    )

    # generated harnesses and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-capacity-retention-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        sink_contract = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "capacity_retention_harness.rs"
        binary = scratch / "capacity-retention-tests"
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
            "current_scheduler_registrations",
            "current_scheduler_clock",
            "current_scheduler_queue",
            "current_scheduler_startup",
            "current_scheduler_owner_dispatch",
            "current_scheduler_direct_jobs",
            "capacity_observation_retention",
            "admitted_capacity_observation_retention",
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
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{admin_sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            f'    #[path = r"{persistence / "capacity_observation_sql.rs"}"]\n'
            "    pub mod capacity_observation_sql;\n"
            f'    #[path = r"{adapter}"]\n'
            "    pub mod capacity_observation_retention_adapter;\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "capacity-retention.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        adapter_output = run(
            binary, "persistence::capacity_observation_retention_adapter::tests::"
        )
        actor_output = run(binary, "admitted_capacity_observation_retention::tests::")
        core_output = run(
            binary,
            "capacity_observation_retention::tests::",
            "--skip",
            "admitted_capacity_observation_retention::tests::",
        )

    adapter_count = passed_tests(adapter_output, "capacity retention adapter")
    actor_count = passed_tests(actor_output, "admitted capacity retention actor")
    core_count = passed_tests(
        core_output, "capacity retention cursor and legacy helper"
    )
    # pin every focused adapter, actor and legacy regression
    if (adapter_count, actor_count, core_count) != (10, 11, 12):
        raise RuntimeError(
            "capacity retention test counts changed: "
            f"adapter={adapter_count}, actor={actor_count}, core={core_count}"
        )
    print(
        "capacity observation retention: "
        f"{adapter_count} adapter, {actor_count} actor and {core_count} core tests passed "
        "(no live database, timers, providers, credentials or network)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
