#!/usr/bin/env python3
"""Compile the common admitted registry against real sealed source fixtures."""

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

APPROVED_CAMERA_HASHES = {
    "admitted_camera_line_detection_refresh_check.py": (
        "a3510448c50b287bd27162eb07748554798d874540482a54db884634326ab354"
    ),
    "admitted_camera_line_detection_refresh.rs": (
        "b466ad7a37fe58094a9d2f60dd9aee813e68d3a06d46b59132f45837b745b791"
    ),
    "admitted_camera_line_detection_refresh_tests.rs": (
        "1e953fd1574c371bdb1ec7fc71542446dec488b2cfe252e9cf56dccf9f248a24"
    ),
    "camera_line_detection_refresh.rs": (
        "904287ba583592c57bd3c38ec39588a7f80f4325c4451d9c68f0284b57cba710"
    ),
    "public_camera_line_detection_cache.rs": (
        "0710d1030e4f30de7c54e97c2df33275ffdfe0073edb86fb3ef3395d704c6f2e"
    ),
    "public_camera_line_detection_cache_tests.rs": (
        "172d73835cb790922cae9501c6c70b68b92fb0b4eb3955c2345da98b62e3ba4e"
    ),
}


APPROVED_OPENAI_CAMERA_HASHES = {
    "admitted_openai_camera_refresh.rs": "5824ddffe0a5e6cee8858ebbb0be56f47426129b9ded752c65f6de75b6db4a8c",
    "admitted_openai_camera_refresh_tests.rs": "0073d9a5682c1680efda50f061ee4587e05d06823347f4f5d90ab8d997508bf2",
    "admitted_openai_camera_refresh_check.py": "c4b9b2a7076ec466bba3541369ddfbe927a4985421ae4edc6003b48c7c8ddfcb",
    "admitted_openai_camera_refresh_source_fixture.cjs": "7a3316f5eb451cb87bd74fc1f1f88e34485000bdf402d0b3fad06793c84413df",
    "openai_camera_refresh.rs": "0215ac8cc88bd2fd23447e8ee4937b1dc7c3b8756f40a87773972e0b4ef3fe5d",
    "openai_camera_frame.rs": "499fe4c743df5baa1d04d94948f1d1e9674561c74376654ed5ae4b76aec54fa3",
    "openai_camera_lane.rs": "557dd80c57b34cd42a91ef1f59adbaf825ea963688326cd79053178516820a0b",
    "openai_camera_round.rs": "584879d4a7f62c7976d31defa99914441cd898cb63b726ab98d9519ca2d52798",
    "openai_camera_batch.rs": "c219d0433798d540a05861b2bce2e8f52c3505f143db574684c697a2d822f3aa",
    "openai_camera_signature.rs": "6ae418cf3098f0645dd5e0931a0b7dac2090e9711847fb1e657857748eb731d7",
    "openai_camera_tail.rs": "39222705e525fc019487b32f3e28ddc146f3f2d8fddaae4afd01d84028cf5a1f",
    "openai_camera_run.rs": "0f85cf260aa39a1a7610826617bd74601f7d799df7602f67f165e8e1e5330cc7",
    "openai_camera_scheduled_driver.rs": "ab9a3ba032b238ee201b1e9b302e82a8a30f6618549eb20b110f1310ecdb5f73",
    "openai_camera_scheduled_join.rs": "a6bc967de933e975873ae97a5c1d1cc42f3393b1c686b66b26b17ea2d713f25c",
    "openai_camera_scheduled_composition.rs": "1d808868cba0445bb6606054f8d3d8d2b97f5285b906a9da5069e9017405d020",
}


APPROVED_SUPPORTER_AND_FIXTURE_HASHES = {
    "rust/src/jobs/admitted_supporter_action_window_cleanup.rs": "46e4ad7ecd4ebbb99df079e108b323b11fc24224e34e471bc89206394569b736",
    "rust/src/jobs/admitted_supporter_action_window_cleanup_check.py": "1ec2bcb788d5d81e8ed04d6869973c6ddeb7bd62f1b5c8b104cb9527406f97a9",
    "rust/src/jobs/admitted_supporter_action_window_cleanup_tests.rs": "a51091e3cebc897bb2638f580990d45db679fe3777f6cd3f781393403ebcca48",
    "rust/src/jobs/admitted_supporter_reconcile_actual.rs": "11956fa148ede214b181d2c2f89e5eec9db88d5183c5f8b9483f65447fc8bf8b",
    "rust/src/jobs/admitted_supporter_reconcile_actual_tests.rs": "05040b5dec3e46ed438ec164b474060bf3a6af5f17b8bc4d0bdf4652f9ea67ef",
    "rust/src/jobs/admitted_supporter_reconcile_actual_check.py": "84fd5b03626efdf57369968f569bb36dd480bcbe339127de7a730099143ce23e",
    "rust/src/persistence/supporter_pending_recovery.rs": "d8529a01feccd52903c0d49a1f7a5d8c58b2dd5b86b6ad6e3e620aa58ebb7db6",
    "rust/src/persistence/supporter_provider_action_window_cleanup_sql.rs": "b38b523be107e348ad8af6474ca5a8ead0bb5b864981ba3bcc674e63e95b9983",
    "rust/src/persistence/supporter_pending_recovery_check.py": "e0adcdb8873b4c7ae3c6a9332f2bb475967cba7042c91f2140e633a590f18448",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/src/jobs/wsf_normal_route_vessels.rs": "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    "rust/src/jobs/wsf_admitted_short_body.rs": "dc79f9afc6c68f2d473a1826f4ac59a420e40b39b9363f00ece47c572b75ac33",
    "rust/src/jobs/wsf_admitted_startup_children.rs": "5376b7c4f670b009fa64a7508d03dcb4cafb7d77a44a041dfa9bc9fc2e867d71",
}


def main() -> None:
    """Format, lint, compile and run the pure post-acquisition dispatch matrix."""
    # replaced compiler tools invalidate local validation evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before compilation at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    # dispatcher evidence is valid only against the independently approved actor and core
    for name, expected in APPROVED_CAMERA_HASHES.items():
        with (jobs / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # stop before compilation on the first actor drift
        if actual != expected:
            raise RuntimeError(f"approved camera source drifted: {name}")
    # fixed-slot dispatch must compile only against the independently accepted actor graph
    for name, expected in APPROVED_OPENAI_CAMERA_HASHES.items():
        with (jobs / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"approved OpenAI camera source drifted: {name}")
    # require the reviewed actual supporter leaf and the exact held WSF scalar dependencies
    for name, expected in APPROVED_SUPPORTER_AND_FIXTURE_HASHES.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"approved supporter/fixture source drifted: {name}")
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    wsf_tests = jobs / "wsf_admitted_registry_dispatch_tests.rs"
    dispatch_source = jobs / "admitted_registry_dispatch.rs"
    dispatch_tests = jobs / "admitted_registry_dispatch_tests.rs"
    camera_actor_tests = jobs / "admitted_camera_line_detection_refresh_tests.rs"
    supporter_actor = jobs / "admitted_supporter_reconcile_actual.rs"
    supporter_actor_tests = jobs / "admitted_supporter_reconcile_actual_tests.rs"
    supporter_cleanup_actor = jobs / "admitted_supporter_action_window_cleanup.rs"
    supporter_cleanup_actor_tests = (
        jobs / "admitted_supporter_action_window_cleanup_tests.rs"
    )
    persistence = ROOT / "rust/src/persistence"
    contract = ROOT / "rust/src/contract"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        dispatch_source,
        dispatch_tests,
        supporter_cleanup_actor,
        supporter_cleanup_actor_tests,
    )
    source_text = dispatch_source.read_text(encoding="utf-8")
    # selection owns neither acquisition nor actor execution
    for forbidden in (
        "acquire_admin_operation_lease",
        ".execute(",
        ".start(",
        "start_new_effect",
    ):
        # an execution primitive here would violate the post-acquisition boundary
        if forbidden in source_text:
            raise RuntimeError(
                f"registry dispatch contains forbidden primitive: {forbidden}"
            )

    # copied fixtures, compiler metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-registry-dispatch-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        copied_supporter = scratch / "admitted_supporter_reconcile_actual.rs"
        copied_supporter_cleanup = (
            scratch / "admitted_supporter_action_window_cleanup.rs"
        )
        empty_supporter_tests = scratch / "empty_supporter_tests.rs"
        empty_supporter_cleanup_tests = scratch / "empty_supporter_cleanup_tests.rs"
        copied_short = scratch / "wsf_admitted_short_body.rs"
        copied_startup = scratch / "wsf_admitted_startup_children.rs"
        harness = scratch / "admitted_registry_dispatch_harness.rs"
        debug_binary = scratch / "admitted-registry-dispatch-debug"
        optimized_binary = scratch / "admitted-registry-dispatch-optimized"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        # sibling-only accessors are intentionally unused by this registry fixture
        for method, declaration in (
            ("borrows", "fn"),
            ("leaderboard_calls", "fn"),
            ("acquisition_calls", "const fn"),
            ("begin_calls", "const fn"),
            ("mark_calls", "const fn"),
        ):
            marker = f"    pub(crate) {declaration} {method}"
            if sink_test_text.count(marker) != 1:
                raise RuntimeError(f"direct fixture accessor boundary drifted: {marker}")
            sink_test_text = sink_test_text.replace(
                marker,
                f'    #[expect(dead_code, reason = "registry fixture excludes direct worker composition")]\n{marker}',
                1,
            )
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # the copied fixture retains existing startup-child tests by absolute path
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child test include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        # the actual supporter actor tests share the existing sealed scheduler fixture
        supporter_source = supporter_actor.read_text(encoding="utf-8")
        supporter_include = '#[path = "admitted_supporter_reconcile_actual_tests.rs"]'
        if supporter_source.count(supporter_include) != 1:
            raise RuntimeError("supporter actor fixture include drifted")
        empty_supporter_tests.write_text("", encoding="utf-8")
        empty_supporter_cleanup_tests.write_text("", encoding="utf-8")
        copied_supporter.write_text(
            supporter_source.replace(
                supporter_include, f'#[path = r"{empty_supporter_tests}"]'
            ),
            encoding="utf-8",
        )
        cleanup_source = supporter_cleanup_actor.read_text(encoding="utf-8")
        cleanup_include = (
            '#[path = "admitted_supporter_action_window_cleanup_tests.rs"]'
        )
        # the copied cleanup actor joins its tests through the shared fixture below
        if cleanup_source.count(cleanup_include) != 1:
            raise RuntimeError("supporter cleanup fixture include drifted")
        copied_supporter_cleanup.write_text(
            cleanup_source.replace(
                cleanup_include, f'#[path = r"{empty_supporter_cleanup_tests}"]'
            ),
            encoding="utf-8",
        )
        # the selection harness does not mount the three accepted async WSF permit consumers
        omitted_reason = 'reason = "the registry selection fixture excludes the actual WSF async consumers"'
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
            # annotate only exact held permit definitions in the temporary fixture copies
            for marker in markers:
                if text.count(marker) != 1:
                    raise RuntimeError(f"WSF held permit boundary drifted: {marker}")
                text = text.replace(
                    marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
                )
            copy.write_text(text, encoding="utf-8")
        combined_tests.write_text(
            sink_test_text
            + "\n"
            + wsf_tests.read_text(encoding="utf-8")
            + "\n"
            + dispatch_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{camera_actor_tests}"]\n'
            + "mod admitted_camera_dispatch_dependency_tests;\n",
            encoding="utf-8",
        )
        # execute the actual recovery actor tests within that same sealed fixture
        with combined_tests.open("a", encoding="utf-8") as combined:
            combined.write("\n" + supporter_actor_tests.read_text(encoding="utf-8"))
            combined.write(
                "\n" + supporter_cleanup_actor_tests.read_text(encoding="utf-8")
            )
        sink_text = sink_source.read_text(encoding="utf-8")
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # the isolated sink copy alone mounts the expanded registry fixtures
        if sink_text.count(sink_include) != 1:
            raise RuntimeError("scheduler sink test include boundary drifted")
        copied_sink.write_text(
            sink_text.replace(sink_include, f'#[path = r"{combined_tests}"]'),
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
            "push_queue_submit",
            "wsf_short_refresh",
            "wsf_notifying_refresh",
            "wsf_long_refresh",
            "wsf_schedule_refresh",
            "wsf_normal_route_vessels",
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
            "wsf_admitted_standalone_bodies",
            "wsf_admitted_registry_dispatch",
            "capacity_observation_retention",
            "admitted_capacity_observation_retention",
            "camera_line_detection_refresh",
            "admitted_camera_line_detection_refresh",
            "public_camera_line_detection_cache",
            "clear_wsf_memory_cache",
            "admitted_clear_wsf_memory_cache",
            "demand_event_refresh",
            "admitted_demand_event_refresh",
            "fare_catalog_refresh",
            "admitted_fare_catalog_refresh",
            "google_routes_usage_export",
            "admitted_google_routes_usage_export",
            "leaderboard_rebuild",
            "admitted_leaderboard_rebuild",
            "tide_forecast_refresh",
            "admitted_tide_forecast_refresh",
            "weather_forecast_refresh",
            "admitted_weather_forecast_refresh",
            "admitted_supporter_reconcile_actual",
            "admitted_supporter_action_window_cleanup",
            "openai_camera_refresh",
            "openai_camera_frame",
            "openai_camera_lane",
            "openai_camera_round",
            "openai_camera_batch",
            "openai_camera_signature",
            "openai_camera_tail",
            "openai_camera_run",
            "openai_camera_scheduled_driver",
            "openai_camera_scheduled_join",
            "openai_camera_scheduled_composition",
            "admitted_openai_camera_refresh",
            "admitted_registry_dispatch",
        ]
        # preserve the real module graph except the explicit temporary fixture copies
        copies = {
            "current_scheduler_job_sink": copied_sink,
            "admitted_supporter_reconcile_actual": copied_supporter,
            "admitted_supporter_action_window_cleanup": copied_supporter_cleanup,
            "wsf_admitted_short_body": copied_short,
            "wsf_admitted_startup_children": copied_startup,
        }
        module_text = "".join(
            f'#[path = r"{copies.get(name, jobs / f"{name}.rs")}"]\npub mod {name};\n'
            for name in modules
        )
        reexports = ", ".join(modules)
        harness.write_text(
            "pub mod contract {\n"
            f'#[path = r"{contract / "mod.rs"}"] mod base;\n'
            "pub use base::*;\n"
            f'#[path = r"{contract / "generated_supporter.rs"}"] pub mod generated_supporter;\n'
            "}\n"
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            f'    #[path = r"{ROOT / "rust/src/api/camera_line_detection.rs"}"]\n'
            "    pub mod camera_line_detection;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            f'#[path = r"{persistence / "supporter_reconcile_lease.rs"}"] pub mod supporter_reconcile_lease;\n'
            f'#[path = r"{persistence / "revenuecat_webhook_processor.rs"}"] pub mod revenuecat_webhook_processor;\n'
            f'#[path = r"{persistence / "supporter_pending_recovery.rs"}"] pub mod supporter_pending_recovery;\n'
            f'#[path = r"{persistence / "supporter_provider_action_window_cleanup_sql.rs"}"] pub mod supporter_provider_action_window_cleanup_sql;\n'
            "}\n"
            f"{module_text}"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n",
            encoding="utf-8",
        )
        # the actual normal-route owner now depends on the accepted scalar text implementation
        number_source = ROOT / "rust/spikes/js_number_text.rs"
        number_library = scratch / "libjs_number_text.rlib"
        run(
            RUST / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            number_source,
            "-o",
            number_library,
        )
        flags = [
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            "--extern",
            f"js_number_text={number_library}",
            harness,
        ]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "admitted-registry-dispatch.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        debug_common_output = run(
            debug_binary,
            "current_scheduler_job_sink::tests::common_admitted_registry_dispatch_",
        )
        optimized_common_output = run(
            optimized_binary,
            "current_scheduler_job_sink::tests::common_admitted_registry_dispatch_",
        )
        debug_wsf_output = run(
            debug_binary,
            "current_scheduler_job_sink::tests::admitted_registry_dispatch_",
        )
        optimized_wsf_output = run(
            optimized_binary,
            "current_scheduler_job_sink::tests::admitted_registry_dispatch_",
        )
        debug_camera_public_output = run(
            debug_binary,
            "admitted_publish_flows_to_public_waiter_without_latest_cache_lookup",
        )
        optimized_camera_public_output = run(
            optimized_binary,
            "admitted_publish_flows_to_public_waiter_without_latest_cache_lookup",
        )
        debug_supporter_output = run(debug_binary, "admitted_supporter_actual_")
        optimized_supporter_output = run(optimized_binary, "admitted_supporter_actual_")
        debug_supporter_cleanup_output = run(
            debug_binary, "admitted_supporter_action_window_cleanup_"
        )
        optimized_supporter_cleanup_output = run(
            optimized_binary, "admitted_supporter_action_window_cleanup_"
        )

    counts = (
        passed_tests(debug_common_output, "debug common admitted registry dispatch"),
        passed_tests(
            optimized_common_output, "optimized common admitted registry dispatch"
        ),
        passed_tests(debug_wsf_output, "debug nested WSF admitted registry dispatch"),
        passed_tests(
            optimized_wsf_output, "optimized nested WSF admitted registry dispatch"
        ),
        passed_tests(debug_camera_public_output, "debug camera-to-public round trip"),
        passed_tests(
            optimized_camera_public_output, "optimized camera-to-public round trip"
        ),
        passed_tests(debug_supporter_output, "debug actual supporter actor dependency"),
        passed_tests(
            optimized_supporter_output, "optimized actual supporter actor dependency"
        ),
        passed_tests(
            debug_supporter_cleanup_output, "debug actual supporter cleanup actor"
        ),
        passed_tests(
            optimized_supporter_cleanup_output,
            "optimized actual supporter cleanup actor",
        ),
    )
    # exact counts protect scheduler, manual, rejection and nested passive-source boundaries
    if counts != (4, 4, 3, 3, 1, 1, 6, 6, 7, 7):
        raise RuntimeError(f"admitted registry dispatch test counts changed: {counts}")
    print(
        "admitted registry dispatch: 4 common and 3 nested WSF tests passed in debug "
        "and optimized builds; 1 exact camera-to-public round trip passed in each "
        "(selection only; no database beyond fixture acquisition, provider, timer, "
        f"credential or network I/O); exact fixed-slot OpenAI scheduler/manual selection; "
        f"{counts[6]} recovery and {counts[8]} cleanup Supporter actor tests/profile"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
