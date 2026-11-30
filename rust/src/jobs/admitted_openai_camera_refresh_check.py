#!/usr/bin/env python3
"""Compile admitted OpenAI camera tests and read current TypeScript parity offline."""

from __future__ import annotations

import hashlib
import json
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

NODE = Path("/home/ubuntu/n/bin/node")
NODE_SHA256 = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd"


def main() -> None:
    """Format, lint, compile and execute only admitted OpenAI camera contracts."""
    # replaced compiler tools invalidate local validation evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before compilation at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    with NODE.open("rb") as tool:
        node_hash = hashlib.file_digest(tool, "sha256").hexdigest()
    # direct TypeScript evidence also requires the pinned local Node binary
    if node_hash != NODE_SHA256:
        raise RuntimeError("unrecognized node")

    jobs = ROOT / "rust/src/jobs"
    actor = jobs / "admitted_openai_camera_refresh.rs"
    actor_tests = jobs / "admitted_openai_camera_refresh_tests.rs"
    source_fixture = jobs / "admitted_openai_camera_refresh_source_fixture.cjs"
    formatted = [
        actor,
        actor_tests,
        jobs / "openai_camera_scheduled_composition.rs",
        jobs / "openai_camera_scheduled_driver.rs",
    ]
    run(RUST / "rustfmt", "--edition=2024", "--check", *formatted)

    parity = json.loads(run(NODE, source_fixture))
    expected_runtime_order = [
        "const configuration = getOpenaiCameraConfiguration();",
        "if (!configuration.active)",
        "const definitions = getOpenaiCameraDefinitions();",
        "const client = new OpenaiCameraImageClient({",
        "const provider = new OpenaiCameraProvider({",
        "const inferenceKey = getOpenaiCameraInferenceKey(",
        "const pipeline = new OpenaiCameraPipeline({",
        "await pipeline.run();",
    ]
    expected_pipeline_order = [
        "if (this.inProgress) {\n      return this.inProgress;\n    }",
        "this.inProgress = this.runScheduledRound().finally(() =>",
        "const slot = getOpenaiCameraSlot(this.now());",
        "if (this.now() - slot > 30_000)",
        "await this.options.store.beginRound(slot)",
    ]
    # direct source facts must all remain true and in their exact reviewed order
    if parity != {
        "operation": True,
        "adminAllowed": True,
        "fixedLease": True,
        "runtimeOrder": expected_runtime_order,
        "dedicatedConfiguration": True,
        "pipelineOrder": expected_pipeline_order,
        "recurringSchedule": True,
    }:
        raise RuntimeError(f"OpenAI camera TypeScript parity drifted: {parity!r}")

    # generated contracts, fixture and binary remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-openai-camera-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "admitted_openai_camera_refresh_harness.rs"
        binary = scratch / "admitted-openai-camera-refresh-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text(
                    encoding="utf-8"
                )
            ),
            encoding="utf-8",
        )
        sink_test_text = (jobs / "current_scheduler_job_sink_tests.rs").read_text(
            encoding="utf-8"
        )
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # the copied fixture retains existing startup-child tests by absolute path
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child test include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        omitted_reason = (
            'reason = "focused OpenAI fixture omits sibling async and registry consumers"'
        )
        # fixture-only helper accessors are consumed by sibling focused checkers
        for marker in (
            "pub(crate) fn borrows(&self)",
            "pub(crate) fn leaderboard_calls(&self)",
        ):
            if sink_test_text.count(marker) != 1:
                raise RuntimeError(f"changed scheduler fixture helper: {marker}")
            sink_test_text = sink_test_text.replace(
                marker,
                f"#[expect(dead_code, {omitted_reason})]\n    {marker}",
                1,
            )
        combined_tests.write_text(
            sink_test_text
            + "\n"
            + actor_tests.read_text(encoding="utf-8"),
            encoding="utf-8",
        )
        sink_source = jobs / "current_scheduler_job_sink.rs"
        sink_text = sink_source.read_text(encoding="utf-8")
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # the copied sink alone mounts the expanded admitted OpenAI fixture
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
        ]
        # omitted async consumers leave their private permits intentionally unused here
        scoped: dict[str, Path] = {}
        for module, markers in (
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
            source = jobs / f"{module}.rs"
            scoped_source = scratch / source.name
            source_text = source.read_text(encoding="utf-8")
            # each exact source declaration must still exist once before fixture annotation
            for marker in markers:
                if source_text.count(marker) != 1:
                    raise RuntimeError(f"changed scoped WSF declaration: {marker}")
                source_text = source_text.replace(
                    marker,
                    f"#[expect(dead_code, {omitted_reason})]\n{marker}",
                    1,
                )
            scoped_source.write_text(source_text, encoding="utf-8")
            scoped[module] = scoped_source
        # the copied sink is the sole module with an overridden relative test include
        module_text = "".join(
            f'#[path = r"{copied_sink if name == "current_scheduler_job_sink" else scoped.get(name, jobs / f"{name}.rs")}"]\n'
            f"pub mod {name};\n"
            for name in modules
        )
        harness.write_text(
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{ROOT / "rust/src/persistence/admin_operation_sql.rs"}"]\n'
            "    pub mod admin_operation_sql;\n"
            "}\n"
            f"{module_text}"
            "pub mod jobs {\n"
            "    pub use crate::{"
            + ",".join(modules)
            + "};\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "admitted-openai-camera-refresh.rmeta",
        )
        run(
            RUST / "rustc",
            "-C",
            "opt-level=3",
            *flags,
            "-o",
            binary,
        )
        actor_output = run(binary, "current_scheduler_job_sink::tests::admitted_openai_")
        composition_output = run(binary, "openai_camera_scheduled_composition::tests::")
        driver_output = run(binary, "openai_camera_scheduled_driver::tests::")

    actor_count = passed_tests(actor_output, "admitted OpenAI camera")
    composition_count = passed_tests(composition_output, "OpenAI camera composition")
    driver_count = passed_tests(driver_output, "OpenAI camera scheduled driver")
    # fixed counts keep focused actor and altered lazy-admission tests from disappearing
    if (actor_count, composition_count, driver_count) != (7, 3, 4):
        raise RuntimeError(
            "OpenAI camera focused test count changed: "
            f"actor={actor_count}, composition={composition_count}, driver={driver_count}"
        )
    print(
        "admitted OpenAI camera refresh: "
        f"{actor_count} actor, {composition_count} composition and {driver_count} driver "
        "tests passed at opt-level=3 with direct TypeScript parity "
        "(inert effects only; no database, provider, credential, timer or network I/O)"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
