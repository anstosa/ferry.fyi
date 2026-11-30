#!/usr/bin/env python3
"""Check actual direct scheduler selection and retained Supporter recovery."""

import hashlib
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from current_scheduler_job_sink_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    passed_tests,
    run,
)

SRC = ROOT / "rust/src"
JOBS = SRC / "jobs"
PERSISTENCE = SRC / "persistence"
ACTOR = JOBS / "supporter_recovery_scheduled_actual.rs"
TESTS = JOBS / "supporter_recovery_scheduled_actual_tests.rs"
DISPATCH = JOBS / "current_scheduler_direct_dispatch.rs"
DISPATCH_TESTS = JOBS / "current_scheduler_direct_dispatch_tests.rs"
PINS = {
    "rust/src/jobs/wsf_seed.rs": "df7c80e638e2e89cbb0e2e090c84f2f4a059a43f16f635099787a207ffd34f84",
    "rust/src/jobs/automatic_leaderboard_cleanup.rs": "4914c22eaeaa132c463561135544a3622fc3990edd8f80b42dda30177c3de8f7",
    "rust/src/jobs/supporter_provider_action_window_cleanup.rs": "b2822e55602cd9a79ffeeedce3d5cd614df8a217e74e5800bb9a44ca8f50833e",
    "rust/src/jobs/ad_exposure_cleanup.rs": "445783b217f0f4c45d16402abdc812c4dec3afddf2382be91ba3ffed38d61b99",
    "rust/src/persistence/supporter_provider_action_window_cleanup_sql.rs": "b38b523be107e348ad8af6474ca5a8ead0bb5b864981ba3bcc674e63e95b9983",
    "rust/src/persistence/ad_exposure_cleanup_sql.rs": "dbfaf6a56484e007b8d3edd937d625ff83bdc776cffe2cbe16dcd9620871728e",
    "rust/src/jobs/supporter_provider_action_window_cleanup_async.rs": "a26b405b4e189e944bfd17c4c13e7e71724c0864303e7249868204212aa29b17",
    "rust/src/jobs/ad_exposure_cleanup_async.rs": "b43251a49b626e237bf66f8956c1b81210de3cf0a87e819d41d79bc26d4a6cae",
    "rust/src/jobs/current_scheduler_direct_dispatch_tests.rs": "a5bfbd5b14972528a056cc4b7ff40320022fa3508627557abcf8e262de44111b",
    "rust/src/jobs/current_scheduler_direct_dispatch.rs": "8b684752c7bdbd9eb37d332243bd548b2cb0657a37b0c3ff2f095986a19772c3",
    "rust/src/jobs/wsf_admitted_startup_children.rs": "5376b7c4f670b009fa64a7508d03dcb4cafb7d77a44a041dfa9bc9fc2e867d71",
    "rust/src/jobs/wsf_admitted_short_body.rs": "dc79f9afc6c68f2d473a1826f4ac59a420e40b39b9363f00ece47c572b75ac33",
    "server/server.ts": "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/lib/safeScheduledJob.ts": "eb87c0f7aac195fd1d8bffad49bc2f7c747b90f4343420222116c3c906486ef9",
    "shared/contracts/backendOperations.ts": "b3b06dbf21c32f9528fee06ee7e978de40d648e93772feb7c2418787e9d9cd45",
    "rust/src/api/admin_operations_route.rs": "e26c1b2082c6f634148695ea802d98f9f2cf5c701f8780420aeba1adbc37ba6c",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/jobs/supporter_recovery_scheduled_actual.rs": "7f456d12b57faf96e723db8e2cfb375cb267aa84a8661c8e1c33fffe9d0e6b2e",
    "rust/src/jobs/supporter_recovery_scheduled_actual_tests.rs": "ce3e913be292c1f4643d5c3e3a77b8ad42b64524dd892f55693edc853475f960",
    "rust/src/jobs/current_scheduler_job_sink_check.py": "b88bc16eb6b890e8ab25a7eee3485b4a3b26ff28af9d540dd31b8ec6c9dbb0c8",
    "rust/src/jobs/current_scheduler_job_sink.rs": "164b70d7c2f837061faf7a80f5c1f66b2621700b8fd61ac41a48a9e560e6ba9a",
    "rust/src/jobs/current_scheduler_job_sink_tests.rs": "ce67d40a31c8728813989d4d30cc22dc29819aaf21443507646ec82ebd463ba0",
    "rust/src/jobs/current_scheduler_registrations.rs": "cb94052717ad549f7618a0c5c547ec3e1d6f8a571f2f09b5dd2595131e9facd9",
    "rust/src/jobs/current_scheduler_clock.rs": "9b990194e978742687cbf114c41c682e6bb1dda1d51fa8cbbd442def3c958aab",
    "rust/src/jobs/current_scheduler_queue.rs": "4cd26f100be3695e4e298941f36d5fc9416f23b57a27e03eb1faf94be2b9e3d2",
    "rust/src/jobs/current_scheduler_startup.rs": "b5df1efeb1b858ab7df2e21fd021b3da950ce62dfc4f6350963909223b79f007",
    "rust/src/jobs/current_scheduler_owner_dispatch.rs": "563f241e9470f30fd88cda941d7444314c2b2268f03b6f9c386b4371c95669fe",
    "rust/src/jobs/current_scheduler_direct_jobs.rs": "4c48063229d77e420e3a3857504f59801b2d53c14ea05abdb3ad5787fc2abeb7",
    "rust/src/jobs/ownership.rs": "1a8c1e603ba5eb02749a4fae22d0c58f416305959a0e120fff6b229fa706f609",
    "rust/src/jobs/schedule.rs": "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b",
    "rust/src/persistence/supporter_pending_recovery.rs": "d8529a01feccd52903c0d49a1f7a5d8c58b2dd5b86b6ad6e3e620aa58ebb7db6",
    "rust/src/persistence/supporter_pending_recovery_check.py": "e0adcdb8873b4c7ae3c6a9332f2bb475967cba7042c91f2140e633a590f18448",
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
}


# enforce the existing sealed sources and toolchain identity
def verify():
    for path, expected in {**TOOL_HASHES, **PINS}.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# compile the actual accepted owners and exercise real direct scheduler routing
def check():
    verify()
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        ACTOR,
        TESTS,
        DISPATCH,
        DISPATCH_TESTS,
    )
    server = (ROOT / "server/server.ts").read_text()
    assert (
        'safeScheduledTask("supporter reconciliation recovery", () =>\n'
        "      serverBackgroundRegistry.runTask(processPendingSupporterWork)" in server
    )
    assert "{ second: 20 }" in server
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
        "supporter_recovery_scheduled_actual",
        "ad_exposure_cleanup_async",
        "supporter_provider_action_window_cleanup_async",
        "current_scheduler_direct_dispatch",
    ]
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-direct-supporter."
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_contract.rs"
        admin.write_text(
            extract_admin_operation_contract(
                (SRC / "api/admin_operations_route.rs").read_text()
            )
        )
        tests = scratch / "sink_tests.rs"
        test_text = (JOBS / "current_scheduler_job_sink_tests.rs").read_text()
        nested = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        assert test_text.count(nested) == 1
        tests.write_text(
            test_text.replace(
                nested,
                f'#[path = r"{JOBS / "wsf_admitted_startup_children_tests.rs"}"]',
            )
            + "\n"
            + TESTS.read_text()
            + "\n"
            + DISPATCH_TESTS.read_text()
        )
        sink = scratch / "sink.rs"
        sink_text = (JOBS / "current_scheduler_job_sink.rs").read_text()
        marker = '#[path = "current_scheduler_job_sink_tests.rs"]'
        assert sink_text.count(marker) == 1
        sink.write_text(sink_text.replace(marker, f'#[path = r"{tests}"]'))
        copies = {"current_scheduler_job_sink": sink}
        omitted_reason = 'reason = "the direct Supporter fixture excludes the actual WSF async consumers"'
        # annotate only the three held WSF permits whose consumers are absent from this fixture
        for name, markers in (
            (
                "wsf_admitted_short_body",
                (
                    "pub struct WsfAdmittedScheduledAsyncShortPermit",
                    "impl WsfAdmittedScheduledAsyncShortPermit",
                    "pub struct WsfAdmittedManualAsyncShortPermit",
                    "impl WsfAdmittedManualAsyncShortPermit",
                ),
            ),
            (
                "wsf_admitted_startup_children",
                (
                    "pub struct WsfStartupAsyncShortReady",
                    "impl WsfStartupAsyncShortReady",
                ),
            ),
        ):
            source = JOBS / f"{name}.rs"
            text = source.read_text()
            # the exact test-only annotations expire when these consumers join the harness
            for definition in markers:
                assert text.count(definition) == 1
                text = text.replace(
                    definition,
                    f"#[expect(dead_code, {omitted_reason})]\n{definition}",
                    1,
                )
            copy = scratch / source.name
            copy.write_text(text)
            copies[name] = copy
        root = scratch / "root.rs"
        # use the actual existing scheduler fixture graph, with all business dependencies unmounted
        module_text = "".join(
            f'#[path = r"{copies.get(name, JOBS / f"{name}.rs")}"] pub mod {name};\n'
            for name in modules
        )
        persistence = "".join(
            f'#[path = r"{PERSISTENCE / f"{name}.rs"}"] pub mod {name};\n'
            for name in (
                "admin_operation_sql",
                "supporter_reconcile_lease",
                "revenuecat_webhook_processor",
                "supporter_pending_recovery",
                "ad_exposure_cleanup_sql",
                "supporter_provider_action_window_cleanup_sql",
            )
        )
        root.write_text(
            "#![forbid(unsafe_code)]\n"
            f'pub mod api {{ #[path = r"{admin}"] pub mod admin_operations_route; }}\n'
            f'pub mod contract {{ #[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter; }}\n'
            f"pub mod persistence {{ {persistence} }}\n"
            "pub mod openai_camera_refresh { pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000; pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000; }\n"
            f"{module_text}\npub mod jobs {{ pub use crate::{{{', '.join(modules)}}}; }}\n"
        )
        flags = ["--edition=2024", "--test", "-Dwarnings", root]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "root.rmeta",
        )
        # run the new actual route coverage and old direct ownership gate in both profiles
        for profile in ("0", "3"):
            binary = scratch / f"test-{profile}"
            run(RUST / "rustc", *flags, "-C", f"opt-level={profile}", "-o", binary)
            assert (
                passed_tests(
                    run(
                        binary,
                        "current_scheduler_job_sink::tests::actual_scheduled_supporter_recovery_",
                    ),
                    "actual supporter recovery",
                )
                == 4
            )
            assert (
                passed_tests(
                    run(
                        binary,
                        "current_scheduler_job_sink::tests::stale_direct_work_stops_before_business_effects",
                    ),
                    "old direct admission",
                )
                == 1
            )
            # the common selector must preserve all actual direct source occurrences and stale custody
            assert (
                passed_tests(
                    run(
                        binary,
                        "current_scheduler_job_sink::tests::common_direct_scheduler_dispatch_",
                    ),
                    "actual common direct dispatch",
                )
                == 2
            )
    verify()
    print(
        "Actual scheduled supporter recovery: 4 source routing/custody tests, 1 existing stale direct regression and 2 common direct dispatch tests per profile"
    )


if __name__ == "__main__":
    check()
