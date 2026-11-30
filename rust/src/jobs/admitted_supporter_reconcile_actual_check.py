#!/usr/bin/env python3
"""Compile the actual admitted Supporter recovery actor with sealed manual fixtures."""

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

PINS: dict[str, str] = {
    "rust/src/jobs/wsf_admitted_startup_children.rs": "5376b7c4f670b009fa64a7508d03dcb4cafb7d77a44a041dfa9bc9fc2e867d71",
    "rust/src/jobs/wsf_admitted_short_body.rs": "dc79f9afc6c68f2d473a1826f4ac59a420e40b39b9363f00ece47c572b75ac33",
    "rust/src/jobs/admitted_supporter_reconcile_actual.rs": "11956fa148ede214b181d2c2f89e5eec9db88d5183c5f8b9483f65447fc8bf8b",
    "rust/src/jobs/admitted_supporter_reconcile_actual_tests.rs": "05040b5dec3e46ed438ec164b474060bf3a6af5f17b8bc4d0bdf4652f9ea67ef",
    "rust/src/jobs/admin_operation.rs": "f33e167313a7a2b0b3629fc422d9d0a1484e5882dec962586ae0d105045d213c",
    "rust/src/jobs/admin_operation_acquisition.rs": "0b00a3c6d62e8c367d9ee6c6ae07606213cf18943fdc3d822261506ba829d751",
    "rust/src/jobs/admin_operation_run.rs": "a74cca1b0cf7003d76def241fd773874cf86382637c17462221f552176547017",
    "rust/src/jobs/ownership.rs": "1a8c1e603ba5eb02749a4fae22d0c58f416305959a0e120fff6b229fa706f609",
    "rust/src/jobs/current_scheduler_job_sink.rs": "164b70d7c2f837061faf7a80f5c1f66b2621700b8fd61ac41a48a9e560e6ba9a",
    "rust/src/jobs/current_scheduler_job_sink_tests.rs": "ce67d40a31c8728813989d4d30cc22dc29819aaf21443507646ec82ebd463ba0",
    "rust/src/jobs/current_scheduler_job_sink_check.py": "b88bc16eb6b890e8ab25a7eee3485b4a3b26ff28af9d540dd31b8ec6c9dbb0c8",
    "rust/src/api/admin_operations_route.rs": "e26c1b2082c6f634148695ea802d98f9f2cf5c701f8780420aeba1adbc37ba6c",
    "rust/src/persistence/admin_operation_sql.rs": "76ddbf2f5efe446adbc170cd037b2d0f8a153fe7f5196b115f818dd3629c3208",
    "rust/src/persistence/supporter_pending_recovery.rs": "d8529a01feccd52903c0d49a1f7a5d8c58b2dd5b86b6ad6e3e620aa58ebb7db6",
    "rust/src/persistence/supporter_pending_recovery_check.py": "e0adcdb8873b4c7ae3c6a9332f2bb475967cba7042c91f2140e633a590f18448",
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/persistence/revenuecat_webhook_processor_check.py": "4752037b1b03ace74e58189f32c0876c06242800602e3cda17766d7c15ed03fd",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/lib/admin/operations.ts": "fd9386510dd2e20ed0d872d188fe2fc0ceb8808ea81bcdfb63164b15163e9590",
    "shared/contracts/backendOperations.ts": "b3b06dbf21c32f9528fee06ee7e978de40d648e93772feb7c2418787e9d9cd45",
}


def verify() -> None:
    """Reject drift in every accepted source owner used by this isolated composition."""
    for name, expected in PINS.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # source drift invalidates this exact composition receipt
        if actual != expected:
            raise RuntimeError(f"unrecognized source drift: {name}")
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # tool replacement invalidates prior diagnostics
        if actual != expected:
            raise RuntimeError(f"unrecognized tool: {path}")


def main() -> None:
    """Run formatting, Clippy and both optimization profiles without physical effects."""
    verify()
    jobs = ROOT / "rust/src/jobs"
    persistence = ROOT / "rust/src/persistence"
    contract = ROOT / "rust/src/contract"
    source = jobs / "admitted_supporter_reconcile_actual.rs"
    tests = jobs / "admitted_supporter_reconcile_actual_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)

    # generated harnesses and binaries remain on bounded tmpfs and disappear on return
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-supporter-actual-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        copied_source = scratch / "admitted_supporter_reconcile_actual.rs"
        copied_short = scratch / "wsf_admitted_short_body.rs"
        copied_startup = scratch / "wsf_admitted_startup_children.rs"
        empty_tests = scratch / "empty_tests.rs"
        harness = scratch / "harness.rs"
        admin_contract.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text()
            )
        )
        empty_tests.write_text("")
        source_text = source.read_text()
        test_include = '#[path = "admitted_supporter_reconcile_actual_tests.rs"]'
        # the copied owner suppresses its nested tests because they join the shared fixture below
        if source_text.count(test_include) != 1:
            raise RuntimeError("admitted Supporter test include boundary drifted")
        copied_source.write_text(
            source_text.replace(test_include, f'#[path = r"{empty_tests}"]')
        )
        # the manual fixture does not include these three accepted WSF async permit consumers
        omitted_reason = 'reason = "the manual Supporter fixture excludes the actual WSF async consumers"'
        for filename, copy, markers in (
            (
                "wsf_admitted_short_body.rs",
                copied_short,
                (
                    "pub struct WsfAdmittedScheduledAsyncShortPermit",
                    "impl WsfAdmittedScheduledAsyncShortPermit",
                    "pub struct WsfAdmittedManualAsyncShortPermit",
                    "impl WsfAdmittedManualAsyncShortPermit",
                ),
            ),
            (
                "wsf_admitted_startup_children.rs",
                copied_startup,
                (
                    "pub struct WsfStartupAsyncShortReady",
                    "impl WsfStartupAsyncShortReady",
                ),
            ),
        ):
            text = (jobs / filename).read_text(encoding="utf-8")
            # annotate only the exact definitions in the private compiler fixture
            for marker in markers:
                if text.count(marker) != 1:
                    raise RuntimeError(f"WSF held permit boundary drifted: {marker}")
                text = text.replace(
                    marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
                )
            copy.write_text(text, encoding="utf-8")
        sink_tests = (jobs / "current_scheduler_job_sink_tests.rs").read_text()
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # the copied fixture retains the existing startup tests by absolute source path
        if sink_tests.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child include boundary drifted")
        sink_tests = sink_tests.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        combined_tests.write_text(sink_tests + "\n" + tests.read_text())
        sink_text = (jobs / "current_scheduler_job_sink.rs").read_text()
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # only the copied sink owns the expanded manual fixture
        if sink_text.count(sink_include) != 1:
            raise RuntimeError("scheduler sink test include boundary drifted")
        copied_sink.write_text(
            sink_text.replace(sink_include, f'#[path = r"{combined_tests}"]')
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
            "admitted_supporter_reconcile_actual",
        ]
        copies = {
            "current_scheduler_job_sink": copied_sink,
            "admitted_supporter_reconcile_actual": copied_source,
            "wsf_admitted_short_body": copied_short,
            "wsf_admitted_startup_children": copied_startup,
        }
        module_text = "".join(
            f'#[path = r"{copies.get(name, jobs / f"{name}.rs")}"]\npub mod {name};\n'
            for name in modules
        )
        reexports = ", ".join(modules)
        harness.write_text(
            "pub mod api {\n"
            f'#[path = r"{admin_contract}"] pub mod admin_operations_route;\n'
            "}\n"
            "pub mod contract {\n"
            f'#[path = r"{contract / "generated_supporter.rs"}"] pub mod generated_supporter;\n'
            "}\n"
            "pub mod persistence {\n"
            f'#[path = r"{persistence / "admin_operation_sql.rs"}"] pub mod admin_operation_sql;\n'
            f'#[path = r"{persistence / "supporter_reconcile_lease.rs"}"] pub mod supporter_reconcile_lease;\n'
            f'#[path = r"{persistence / "revenuecat_webhook_processor.rs"}"] pub mod revenuecat_webhook_processor;\n'
            f'#[path = r"{persistence / "supporter_pending_recovery.rs"}"] pub mod supporter_pending_recovery;\n'
            "}\n"
            "pub mod openai_camera_refresh {\n"
            "pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            f"{module_text}"
            "pub mod jobs {\n"
            f"pub use crate::{{{reexports}}};\n"
            "}\n"
        )
        flags = [
            "--edition=2024",
            "--test",
            "-Dwarnings",
            harness,
        ]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "actor.rmeta",
        )
        counts = []
        # source semantics must agree under debug and production optimization
        for profile in ("0", "3"):
            binary = scratch / f"actor-{profile}"
            run(
                RUST / "rustc",
                f"-Copt-level={profile}",
                *flags,
                "-o",
                binary,
            )
            output = run(binary, "admitted_supporter_actual_")
            counts.append(passed_tests(output, f"admitted Supporter profile {profile}"))
    # exact count protects selection, owner gating, direct composition and finish joins
    if counts != [6, 6]:
        raise RuntimeError(f"unexpected admitted Supporter test counts: {counts}")
    verify()
    print(
        "actual admitted Supporter reconciliation: 6 tests/profile "
        "(manual committed run, retained async owner, no physical effects)"
    )


if __name__ == "__main__":
    main()
