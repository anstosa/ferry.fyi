#!/usr/bin/env python3
"""Verify held notification launch, bulletin and cache source behavior together."""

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
SHORT = JOBS / "wsf_short_refresh_async_check.py"
RECIPIENTS = JOBS / "wsf_notification_recipients_check.py"
ORACLE = JOBS / "wsf_notification_launch_node_oracle.cjs"
NEW_MODULES = ("wsf_notification_short_refresh_launch", "wsf_bulletin_notifications")
DIRECT_INPUTS = (
    SHORT,
    RECIPIENTS,
    ORACLE,
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/models/Schedule.ts",
    ROOT / "server/models/Bulletin.ts",
    ROOT / "server/lib/wsf/index.ts",
    ROOT / "shared/lib/bulletins.ts",
    ROOT / "shared/contracts/bulletins.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "scripts/register-esbuild.js",
    ROOT / "tsconfig.json",
    ROOT / "server/tsconfig.json",
    JOBS / "wsf_public_schedule_cache.rs",
    JOBS / "wsf_public_schedule_cache_order_tests.rs",
    *(JOBS / f"{module}.rs" for module in NEW_MODULES),
    *(JOBS / f"{module}_tests.rs" for module in NEW_MODULES),
)
PINNED_HASHES: tuple[str, ...] = (
    "c89294034ba78a6499ef0ed911c9115071210733b8dc68afbb4dc520cb5978e2",
    "789a38c6ab996491ecc8bc66300baa0cb4c576b27e8acca22e76cdd605e8e4db",
    "f02cb6dbc459190975190363e18979b5512be9012f03f03c0b708bea6cc3feff",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "614897613aeb9f9268ec47b862764f194b20fba763b34f145c19cdab5bfa45ac",
    "756e1b83d252cccb20daa6611ad55e07980523295927595dd78a2d9b1f4a94a1",
    "4e9399a4d93bdcd4f097aa29d6eadb35c9f776633dc3a76c92e19e6e8bea862f",
    "5e25ca5e8cfaebbe91a359a505e2718926dfeab4dd3da7147e925e38572ed783",
    "f2b25401e31997708ccd198094cd6b72399c1756d48364a525aa624c7cc9eda5",
    "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
    "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    "a68d42f9b2d80946a211b6e6f34a95f8704f0fa2b1ceb633c383bab131c76815",
    "9e89d9f7f132a076cf0c9b73f9faf10b306b8c3e117b296c248de8a607a141f4",
    "0fe6ad44c1c2f4ed33dea76db1ab9503524231e6c23b6fb7eb74fe90606054db",
    "f9ad7ea163e837ee214054bd8815c279fbeba02e8550a075cfa6ad61cc601163",
    "6c96f551e7bae2a5398792fe45aeca704d40a90ef01c33e5c630b507acce1eb2",
    "e477eaae98c280fa89d6c994e5f57681b7c4ce9e447bf3bcacb59b9e09b7783a",
)
NEW_FOCUSED_TESTS: tuple[tuple[str, int], ...] = (
    ("wsf_public_schedule_cache::order_tests::", 3),
    ("notification_short_refresh_launch::", 3),
    ("wsf_bulletin_notifications::tests::", 6),
)


def digest(path: Path) -> str:
    """Hash one exact implementation or verifier artifact."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def parents() -> tuple[dict[str, object], dict[str, object], dict[str, object]]:
    """Load the frozen short, recipient and category graph owners."""
    short = runpy.run_path(str(SHORT), run_name="notification_short_graph")
    recipients = runpy.run_path(
        str(RECIPIENTS), run_name="notification_recipient_graph"
    )
    return short, recipients, recipients["parent"]()


def verify_pins() -> None:
    """Require complete direct pins before executing the inherited verifiers."""
    # incomplete or changed source cannot be reported as verified
    if len(PINNED_HASHES) != len(DIRECT_INPUTS):
        raise RuntimeError("notification launch pins are not frozen")
    # check each direct source before runpy loads its executable checker
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed notification launch input: {artifact}")
    short, recipients, _ = parents()
    short["verify_pins"]()
    recipients["verify_pins"]()


def harness_text(scratch: Path) -> str:
    """Extend the actual admitted short graph with the actual notification actors."""
    short, recipients, categories = parents()
    base = short["harness_text"](scratch)
    # add the new admitted launch tests beside the existing generated sink tests,
    # where they reuse the exact scheduler admission and lease fixture authorities
    sink_tests = scratch / "current_scheduler_job_sink_tests.rs"
    with sink_tests.open("a", encoding="utf-8") as output:
        output.write("\n")
        output.write(
            (JOBS / "wsf_notification_short_refresh_launch_tests.rs").read_text(
                encoding="utf-8"
            )
        )
    marker = "pub mod jobs {"
    reexports = "pub use crate::{"
    # the pinned short harness owns the sole job namespace and reexport list
    if base.count(marker) != 1 or base.count(reexports) != 1:
        raise RuntimeError("unexpected admitted short module graph")
    requested = tuple(
        dict.fromkeys(
            (*categories["NOTIFICATION_MODULES"], *recipients["MODULES"], *NEW_MODULES)
        )
    )
    modules = tuple(module for module in requested if f"pub mod {module};" not in base)
    # add actual source owners at the root used by the admitted graph
    additions = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};' for module in modules
    ]
    return base.replace(marker, "\n".join((*additions, marker)), 1).replace(
        reexports, f"{reexports}{', '.join(modules)}, ", 1
    )


def run_trace(run, binary: Path, name: str) -> str:
    """Return only the actual trace emitted by one exact executed Rust test."""
    result = run(binary, name, "--nocapture", "--test-threads=1")
    if "test result: ok. 1 passed; 0 failed" not in result:
        raise RuntimeError(result)
    return "\n".join(
        line.split("TRACE ", 1)[1] for line in result.splitlines() if "TRACE " in line
    )


def check() -> None:
    """Compare source and Rust traces, then exercise the affected held graph."""
    verify_pins()
    short, recipients, categories = parents()
    run = short["run"]
    rust = short["RUST"]
    node = short["NODE"]
    ruff = short["RUFF"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(node, "--check", ORACLE)
    run(node, categories["PRETTIER"], "--check", ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        JOBS / "wsf_public_schedule_cache.rs",
        *(JOBS / f"{module}.rs" for module in NEW_MODULES),
        *(JOBS / f"{module}_tests.rs" for module in NEW_MODULES),
    )
    original = run(node, ORACLE)
    # all four source observations must remain deterministic and complete
    if original != run(node, ORACLE) or len(original.splitlines()) != 4:
        raise RuntimeError("notification launch source trace is not deterministic")
    cache_trace, short_trace, bulletin_trace, wait_trace = original.splitlines()
    short_label, short_runs = json.loads(short_trace)
    # the source fixture returns no affected schedules, so the estimate helper starts
    # nothing; Rust statically links notification modules instead of dynamically loading
    # them. Only these two source helper invocations lack an observable Rust effect.
    if short_label != "short-refresh-order":
        raise RuntimeError("unexpected short-refresh source trace label")
    projected_short = [
        [event for event in effects if event not in ("estimate", "load")]
        for effects in short_runs
    ]
    previous = run(node, recipients["ORACLE"])
    previous_recipient, previous_time = previous.rsplit("\n", 2)[:2]
    # every required new test must be present and counted
    if not NEW_FOCUSED_TESTS or any(count <= 0 for _, count in NEW_FOCUSED_TESTS):
        raise RuntimeError("notification launch test counts are not frozen")
    focused = (
        *short["FOCUSED_TESTS"],
        *(
            (name.removeprefix("jobs::"), count)
            for name, count in categories["FOCUSED_TESTS"]
        ),
        *(
            (f"{module}::tests::", count)
            for module, count in zip(
                recipients["MODULES"], recipients["FOCUSED_COUNTS"], strict=True
            )
            if module != "alert_subscription_rules"
        ),
        *NEW_FOCUSED_TESTS,
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-launch-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(scratch), encoding="utf-8")
        dependencies = short["compile_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "launch.rmeta",
        )
        # execute identical behavior in debug and optimized profiles
        for profile in ("0", "3"):
            binary = scratch / f"notification-launch-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # execute previous affected tests and new source-composition tests
            for name, count in focused:
                result = run(binary, name, "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in result:
                    raise RuntimeError(result)
            # require fresh source parity for the ordered cache and recipient data
            for name, expected in (
                ("source_schedule_cache_order_trace", cache_trace),
                ("source_bulletin_notification_trace", bulletin_trace),
                ("source_wait_time_classification_trace", wait_trace),
                ("source_recipient_trace", previous_recipient),
                ("source_rule_time_zone_trace", previous_time),
            ):
                actual = run_trace(run, binary, name)
                if actual != expected:
                    raise RuntimeError(
                        f"{name} source trace mismatch:\n{actual}\n{expected}"
                    )
            # each actual admitted Rust scenario emits its own recorded foreground trace
            for name, label, effects in zip(
                (
                    "source_short_notification_launch_trace_uses_real_category_composition",
                    "cancellation_failure_stops_later_categories_but_not_environment_finally",
                    "manual_and_fallback_short_paths_never_touch_notification_actors",
                ),
                (
                    "notification-launch-success",
                    "notification-launch-cancellation-error",
                    "notification-launch-manual",
                ),
                projected_short,
                strict=True,
            ):
                actual = run_trace(run, binary, name)
                expected = json.dumps([label, effects], separators=(",", ":"))
                if actual != expected:
                    raise RuntimeError(
                        f"{name} source trace mismatch:\n{actual}\n{expected}"
                    )
    print(
        "WSF notification launch: source/Rust traces and "
        f"{sum(count for _, count in focused)} focused tests passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    # keep source, provider fixtures, and all build products in the accepted isolation
    command = parents()[2]["isolated_command"]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
