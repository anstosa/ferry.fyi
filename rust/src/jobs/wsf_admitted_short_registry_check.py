#!/usr/bin/env python3
"""Compile manual short-registry tests with the existing sealed scheduler fixtures."""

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


def main() -> None:
    """Build and run manual, notifying-compatibility, and base short-helper tests."""
    # reject any replacement compiler tool before using it as validation evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # the first tool mismatch invalidates the whole local evidence chain
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    added_tests = jobs / "wsf_admitted_short_registry_tests.rs"
    short_body = jobs / "wsf_admitted_short_body.rs"
    startup_children = jobs / "wsf_admitted_startup_children.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        short_body,
        added_tests,
    )

    # all generated source and binaries remain on bounded tmpfs and are removed on exit
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-admitted-short-registry-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        copied_short_body = scratch / "wsf_admitted_short_body.rs"
        copied_startup_children = scratch / "wsf_admitted_startup_children.rs"
        harness = scratch / "wsf_admitted_short_registry_harness.rs"
        binary = scratch / "wsf-admitted-short-registry-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # the copied fixture must retain its existing nested startup tests by absolute path
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child test include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        combined_tests.write_text(
            sink_test_text + "\n" + added_tests.read_text(encoding="utf-8"),
            encoding="utf-8",
        )
        sink_text = sink_source.read_text(encoding="utf-8")
        include_marker = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # the isolated copy alone points at the combined fixture without mutating shared tests
        if sink_text.count(include_marker) != 1:
            raise RuntimeError("scheduler sink test include boundary drifted")
        copied_sink.write_text(
            sink_text.replace(include_marker, f'#[path = r"{combined_tests}"]'),
            encoding="utf-8",
        )
        omitted_reason = (
            'reason = "the registry-only harness omits the exact async short consumer"'
        )
        short_body_text = short_body.read_text(encoding="utf-8")
        # suppress only move-only permits whose actual consumer is outside this graph
        for marker in (
            "pub struct WsfAdmittedScheduledAsyncShortPermit",
            "impl WsfAdmittedScheduledAsyncShortPermit",
            "pub struct WsfAdmittedManualAsyncShortPermit",
            "impl WsfAdmittedManualAsyncShortPermit",
        ):
            short_body_text = short_body_text.replace(
                marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
            )
        copied_short_body.write_text(short_body_text, encoding="utf-8")
        startup_text = startup_children.read_text(encoding="utf-8")
        # suppress only the startup permit consumed by the omitted exact graph
        for marker in (
            "pub struct WsfStartupAsyncShortReady",
            "impl WsfStartupAsyncShortReady",
        ):
            startup_text = startup_text.replace(
                marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
            )
        copied_startup_children.write_text(startup_text, encoding="utf-8")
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
            "push_queue_submit",
            "wsf_short_refresh",
            "wsf_notifying_refresh",
            "wsf_long_refresh",
            "wsf_schedule_refresh",
            "current_scheduler_registrations",
            "current_scheduler_clock",
            "current_scheduler_queue",
            "current_scheduler_startup",
            "current_scheduler_owner_dispatch",
            "current_scheduler_direct_jobs",
            "current_scheduler_job_sink",
            "wsf_admitted_notifying_body",
            "wsf_admitted_short_body",
            "wsf_admitted_long_child",
            "wsf_admitted_schedule_child",
            "wsf_admitted_startup_children",
        ]
        copied_modules = {
            "current_scheduler_job_sink": copied_sink,
            "wsf_admitted_short_body": copied_short_body,
            "wsf_admitted_startup_children": copied_startup_children,
        }
        # only modules with omitted consumers or replaced tests use tmpfs copies
        module_text = "".join(
            f'#[path = r"{copied_modules.get(name, jobs / f"{name}.rs")}"]\n'
            f"pub mod {name};\n"
            for name in modules
        )
        reexports = ", ".join(modules)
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
            scratch / "wsf-admitted-short-registry.rmeta",
        )
        run(RUST / "rustc", "-O", *flags, "-o", binary)
        manual_output = run(
            binary, "current_scheduler_job_sink::tests::manual_short_registry_"
        )
        notifying_output = run(
            binary, "current_scheduler_job_sink::tests::sealed_recurring_short_"
        )
        helper_output = run(binary, "wsf_short_refresh::tests::")

    manual_count = passed_tests(manual_output, "manual short registry")
    notifying_count = passed_tests(notifying_output, "notifying short compatibility")
    helper_count = passed_tests(helper_output, "base short helper")
    # exact counts prevent silently losing a required failure or compatibility case
    if (manual_count, notifying_count, helper_count) != (4, 3, 16):
        raise RuntimeError(
            "short registry test count changed: "
            f"manual={manual_count}, notifying={notifying_count}, helper={helper_count}"
        )
    print(
        "admitted short registry: "
        f"{manual_count} manual, {notifying_count} notifying compatibility, "
        f"and {helper_count} base helper tests passed "
        "(no database, provider, timer, credential or network I/O)"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
