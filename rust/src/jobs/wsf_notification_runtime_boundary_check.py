#!/usr/bin/env python3
"""Verify held full refresh, asynchronous queue and settings persistence boundaries."""

from __future__ import annotations

import hashlib
import json
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PERSISTENCE = ROOT / "rust/src/persistence"
LAUNCH = JOBS / "wsf_notification_launch_check.py"
QUEUE_ORACLE = JOBS / "push_queue_submit_async_node_oracle.cjs"
SQL_ORACLE = PERSISTENCE / "notification_user_settings_sql_node_oracle.cjs"
FULL_SHORT_TESTS = JOBS / "wsf_notification_full_short_composition_tests.rs"
NEW_JOBS = (
    "wsf_notification_cache_source",
    "push_queue_submit_async",
    "wsf_notification_sql_recipients_port",
)
SQL_MODULE = "notification_user_settings_sql"
DIRECT_INPUTS = (
    LAUNCH,
    QUEUE_ORACLE,
    SQL_ORACLE,
    ROOT / "server/lib/push.ts",
    ROOT / "server/lib/pushSubscriptions.ts",
    ROOT / "server/models/UserSettings.ts",
    ROOT / "server/migrations/20260701000100-create-user-settings.js",
    ROOT / "server/migrations/20260714000100-add-user-settings-favorite-routes.js",
    ROOT / "node_modules/sequelize/package.json",
    ROOT / "node_modules/sequelize/lib/model.js",
    ROOT / "node_modules/sequelize/lib/sequelize.js",
    ROOT / "node_modules/sequelize/lib/dialects/postgres/query-generator.js",
    ROOT / "node_modules/sequelize/lib/dialects/abstract/query-generator.js",
    ROOT / "node_modules/sequelize/lib/dialects/abstract/query-interface.js",
    FULL_SHORT_TESTS,
    *(JOBS / f"{module}.rs" for module in NEW_JOBS),
    *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
    PERSISTENCE / f"{SQL_MODULE}.rs",
    PERSISTENCE / f"{SQL_MODULE}_tests.rs",
)
PINNED_HASHES: tuple[str, ...] = (
    "f5964cfb9b10af32706f7bebf5d0795d3623a4158553edcf1b79c5c478e8f1cf",
    "90accd9378e6660df19163bcfd553146363e3819e92135d5a4a3d24da6791942",
    "a712b94b9fd08f7e8cf20204b4f3d1a8024d368fb5e561e6c9e5de4353109999",
    "4e0dba1ba9d18d8810c3eb1b9e33c04e4930a73940deb3dd0b73bea5f7ef7d1a",
    "dae37438d63f77378a1d5c9d5b42955c0cacf76b9d656ee341c8f68adc4db3a8",
    "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
    "a47fef577b16d1bba2beb91a94b5cf63cab2fa374fbee88e29dc709a04be4fd8",
    "4ed5b6478ebe8d8d2eafd48585f2ed7376d73909e97d8f38571490c7a6f708b3",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "83af861ca252252a04c762e90cee10728db3525bc9c7bfe7d2ec4f88a7712232",
    "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88",
    "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    "c53809de57de56b9ca1a5009012a92a0b7d44ad5d57bded9b64b8105698d4ee4",
    "a7a5591b738459da2280eb15df6febc618d37144ee205b7f07568c165992fec6",
    "19c9c42a29e161b1aeafe2eab1dfc11bf865abfd8403df606c29c310fee73da3",
    "47e69bb620d6993e1555f547590236e4d6522c853f6e825fdcd42a1ba922abe3",
    "21664fb7fef86763e877c1eea0eaea07f7070bbda9f8b85c8c52d604a48e86c9",
    "a602624f84ec559f2e7273e487bef199f2216fc013a871bc77f3b47ab69cf097",
    "a9f8117f7f01ea63ad899320cc142e1c10b72eb2ddb1923520b21cccd39ccef5",
    "47a20f04d6a9ea6900e1c6d930ab556ac6ebb4c17de2969c1d8f4216881173af",
    "b4e8fcbe7d46dbbfbb848cc180a5f9916167c5ae98104ea0475480cd142f4de4",
)
FOCUSED_COUNTS: tuple[tuple[str, int], ...] = (
    ("push_queue_submit::tests::", 7),
    ("push_queue_submit_async::tests::", 9),
    ("wsf_notification_recipients::tests::", 7),
    ("wsf_notification_cache_source::tests::", 4),
    (
        "notification_full_short_composition::admitted_full_composition_preserves_transition_state_and_manual_policy",
        1,
    ),
    ("persistence::notification_user_settings_sql::tests::", 11),
    ("wsf_notification_sql_recipients_port::tests::", 1),
)


def digest(path: Path) -> str:
    """Hash one actual source or installed reference artifact."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def launch() -> dict[str, object]:
    """Load the exact accepted actual short and notification graph."""
    return runpy.run_path(str(LAUNCH), run_name="notification_runtime_graph")


def verify_pins() -> None:
    """Reject source or dependency drift before evaluating inherited checks."""
    # do not execute a partially frozen validation graph
    if len(DIRECT_INPUTS) != len(PINNED_HASHES):
        raise RuntimeError("notification runtime boundary pins are not frozen")
    # direct evidence includes the original SQL source and all new actual owners
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed notification runtime input: {artifact}")
    launch()["verify_pins"]()


def harness_text(scratch: Path) -> str:
    """Attach actual new job and SQL modules to the accepted short graph."""
    base = launch()["harness_text"](scratch)
    # the full-short fixture reuses the actual accepted provider/admitted test owners
    with (scratch / "current_scheduler_job_sink.rs").open(
        "a", encoding="utf-8"
    ) as output:
        output.write(
            "\npub(crate) use crate::{leaderboard_vessel_snapshot_ingestion, "
            "wsf_vessel_status_projection};\n"
        )
    with (scratch / "current_scheduler_job_sink_tests.rs").open(
        "a", encoding="utf-8"
    ) as output:
        output.write(
            f'\n#[path = r"{FULL_SHORT_TESTS}"] mod notification_full_short_composition;\n'
        )
    job_marker = "pub mod jobs {"
    reexports = "pub use crate::{"
    persistence_marker = "pub mod persistence {"
    # each boundary is owned exactly once by the frozen parent graph
    if any(
        base.count(marker) != 1
        for marker in (job_marker, reexports, persistence_marker)
    ):
        raise RuntimeError("unexpected notification runtime module graph")
    # add actual job owners at the root used by the admitted fixture graph
    additions = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};' for module in NEW_JOBS
    ]
    source = base.replace(job_marker, "\n".join((*additions, job_marker)), 1)
    source = source.replace(reexports, f"{reexports}{', '.join(NEW_JOBS)}, ", 1)
    return source.replace(
        persistence_marker,
        f'{persistence_marker}\n#[path = r"{PERSISTENCE / f"{SQL_MODULE}.rs"}"] pub mod {SQL_MODULE};',
        1,
    )


def trace_map(output: str, marker: str = "") -> dict[str, str]:
    """Retain the exact bytes of one unique observation per actual trace label."""
    observations = {}
    # test harness output contains other lines; only explicit trace markers count
    for line in output.splitlines():
        if marker:
            if marker not in line:
                continue
            line = line.split(marker, 1)[1]
        label, _ = json.loads(line)
        # duplicate labels cannot substitute for missing source scenarios
        if label in observations:
            raise RuntimeError(f"duplicate notification trace: {label}")
        observations[label] = line
    return observations


def check() -> None:
    """Compile actual held owners and compare synthetic effects to source traces."""
    verify_pins()
    parent = launch()
    short, recipients, categories = parent["parents"]()
    run = short["run"]
    rust = short["RUST"]
    node = short["NODE"]
    ruff = short["RUFF"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    # each oracle runs only the actual pinned source and inert effect authorities
    for oracle in (QUEUE_ORACLE, SQL_ORACLE):
        run(node, "--check", oracle)
        run(node, categories["PRETTIER"], "--check", oracle)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        FULL_SHORT_TESTS,
        *(JOBS / f"{module}.rs" for module in NEW_JOBS),
        *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
        PERSISTENCE / f"{SQL_MODULE}.rs",
        PERSISTENCE / f"{SQL_MODULE}_tests.rs",
    )
    queue_source = run(node, QUEUE_ORACLE)
    sql_source = run(node, SQL_ORACLE)
    cache_source = run(node, categories["ORACLE"], "--lifecycle-cache-order")
    # retain all previously accepted actual category and recipient source evidence
    categories["run_oracle"]()
    prior_recipient_source = trace_map(run(node, recipients["ORACLE"]))
    prior_launch_source = trace_map(run(node, parent["ORACLE"]))
    # verify source observations are deterministic before comparing the new owners
    if (
        queue_source != run(node, QUEUE_ORACLE)
        or sql_source != run(node, SQL_ORACLE)
        or cache_source != run(node, categories["ORACLE"], "--lifecycle-cache-order")
    ):
        raise RuntimeError(
            "notification runtime source observations are not deterministic"
        )
    queue_expected = trace_map(queue_source)
    sql_expected = trace_map(sql_source, "TRACE ")
    cache_label, cache_events = json.loads(cache_source)
    # ordered_handles is a concrete cache read rather than an injected clock or
    # directory authority; its call precedes the clock by construction and is
    # independently tested. Compare the complete observable authority sequence.
    if cache_label != "lifecycle-cache-order" or cache_events[0] != "cache":
        raise RuntimeError("unexpected lifecycle cache source trace")
    cache_expected = {
        cache_label: json.dumps([cache_label, cache_events[1:]], separators=(",", ":"))
    }
    if len(queue_expected) != 4 or not sql_expected:
        raise RuntimeError("notification runtime source observations are incomplete")
    focused = (
        *FOCUSED_COUNTS,
        *(
            (name.removeprefix("jobs::"), count)
            for name, count in categories["FOCUSED_TESTS"]
        ),
        ("wsf_notification_actor_composition::tests::", 4),
        ("notification_short_refresh_launch::", 3),
    )
    if not focused or any(count <= 0 for _, count in focused):
        raise RuntimeError("notification runtime test counts are not frozen")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-runtime-"
    ) as directory:
        scratch = Path(directory)
        crate = scratch / "harness.rs"
        crate.write_text(harness_text(scratch), encoding="utf-8")
        dependencies = short["compile_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, crate)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "runtime.rmeta",
        )
        # prove identical async custody and storage projection in both build profiles
        for profile in ("0", "3"):
            binary = scratch / f"notification-runtime-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            observations = {}
            # require each focused test suite to execute its complete reviewed count
            for name, count in focused:
                result = run(binary, name, "--nocapture", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in result:
                    raise RuntimeError(result)
                new_observations = trace_map(result, "TRACE ")
                if observations.keys() & new_observations.keys():
                    raise RuntimeError(
                        "duplicate notification runtime trace across suites"
                    )
                observations.update(new_observations)
            # compare actual queue and SQL traces without relying on test ordering
            for expected in (queue_expected, sql_expected, cache_expected):
                actual = {label: observations.get(label) for label in expected}
                if actual != expected:
                    raise RuntimeError(
                        f"notification runtime source mismatch:\n{actual}\n{expected}"
                    )
            # retain the actual previously accepted recipient and supplied-time traces
            actual_recipient = {
                label: observations.get(label) for label in prior_recipient_source
            }
            if actual_recipient != prior_recipient_source:
                raise RuntimeError("affected prior recipient source trace changed")
            _, short_runs = json.loads(prior_launch_source["short-refresh-order"])
            # empty estimates and statically linked modules retain the parent's
            # explicit source-to-observable-Rust projection
            for label, effects in zip(
                (
                    "notification-launch-success",
                    "notification-launch-cancellation-error",
                    "notification-launch-manual",
                ),
                short_runs,
                strict=True,
            ):
                expected = json.dumps(
                    [
                        label,
                        [
                            event
                            for event in effects
                            if event not in ("estimate", "load")
                        ],
                    ],
                    separators=(",", ":"),
                )
                if observations.get(label) != expected:
                    raise RuntimeError(f"affected prior launch trace changed: {label}")
            # the actual composed Rust provider/cache/actor sequence must retain
            # the previously established source guards and transition state
            full_short = json.dumps(
                [
                    "notification-full-short",
                    [
                        ["vessel-provider", "capacity-provider"],
                        [
                            "vessel-provider",
                            "capacity-provider",
                            "recipient-scan",
                            "push",
                        ],
                        ["vessel-provider", "capacity-provider"],
                    ],
                ],
                separators=(",", ":"),
            )
            if observations.get("notification-full-short") != full_short:
                raise RuntimeError("actual full-short composition trace changed")
            # the concrete SQL port must hand detached custody back before provider work
            sql_port = json.dumps(
                [
                    "notification-sql-recipients",
                    [
                        "sql-load",
                        "sql-clock",
                        "sql-update",
                        "pacific-clock",
                        "url",
                        "queue-queued",
                        "queue-dequeued",
                        "queue-policy",
                        "provider-wsf",
                        "queue-finished",
                        "sql-load",
                        "local-clock",
                        "url",
                        "bulletin-return",
                        "queue-queued",
                        "queue-dequeued",
                        "queue-policy",
                        "provider-bulletin",
                        "queue-finished",
                    ],
                ],
                separators=(",", ":"),
            )
            if observations.get("notification-sql-recipients") != sql_port:
                raise RuntimeError("actual SQL recipient composition trace changed")
    print(
        f"WSF notification runtime: {len(queue_expected) + len(sql_expected) + len(cache_expected)} exact source observations and "
        f"{sum(count for _, count in focused)} focused Rust tests passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    # inherit the accepted no-network, read-only source and volatile build boundary
    command = launch()["parents"]()[2]["isolated_command"]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
