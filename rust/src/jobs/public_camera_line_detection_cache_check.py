#!/usr/bin/env python3
"""Compile and run public camera cached-only read tests offline."""

from __future__ import annotations

import hashlib
import tempfile
from pathlib import Path

from admitted_demand_event_refresh_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    passed_tests,
    run,
)


def verify_typescript_sources() -> None:
    """Pin the only caller options and singular public route contract."""
    caller = (ROOT / "server/services/public/cameras.ts").read_text(encoding="utf-8")
    compact = "".join(caller.split())
    if (
        "getCameraLineDetections(cameraIds,{includeDetections:false,refresh:false,})"
        not in compact
    ):
        raise RuntimeError("public cached-only camera caller drifted")
    operations = (ROOT / "shared/contracts/publicApiOperations.ts").read_text(
        encoding="utf-8"
    )
    if 'path: "/api/cameras/line-detection"' not in operations:
        raise RuntimeError("public singular camera line-detection route drifted")


def main() -> None:
    """Format, lint, compile and execute exact public cache contracts."""
    # replaced compiler tools invalidate evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_typescript_sources()
    jobs = ROOT / "rust/src/jobs"
    core = jobs / "camera_line_detection_refresh.rs"
    adapter = jobs / "public_camera_line_detection_cache.rs"
    key_order = jobs / "javascript_object_key_order.rs"
    tests = jobs / "public_camera_line_detection_cache_tests.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        core,
        adapter,
        key_order,
        tests,
    )
    # all generated metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-camera-cache-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            "pub mod api {\n"
            f'#[path = r"{ROOT / "rust/src/api/camera_line_detection.rs"}"] pub mod camera_line_detection;\n'
            "}\n"
            f'#[path = r"{core}"] pub mod camera_line_detection_refresh;\n'
            f'#[path = r"{key_order}"] pub mod javascript_object_key_order;\n'
            f'#[path = r"{adapter}"] pub mod public_camera_line_detection_cache;\n'
            "pub mod jobs { pub use crate::{camera_line_detection_refresh,javascript_object_key_order,public_camera_line_detection_cache}; }\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(
            RUST / "rustc",
            *flags,
            "-C",
            "opt-level=3",
            "-o",
            optimized_binary,
        )
        adapter_output = run(binary, "public_camera_line_detection_cache::tests::")
        core_output = run(binary, "camera_line_detection_refresh::tests::")
        optimized_adapter_output = run(
            optimized_binary, "public_camera_line_detection_cache::tests::"
        )
        optimized_core_output = run(
            optimized_binary, "camera_line_detection_refresh::tests::"
        )
    adapter_count = passed_tests(adapter_output, "public camera cache")
    core_count = passed_tests(core_output, "camera line cache core")
    optimized_adapter_count = passed_tests(
        optimized_adapter_output, "optimized public camera cache"
    )
    optimized_core_count = passed_tests(
        optimized_core_output, "optimized camera line cache core"
    )
    # fixed counts prevent filtered suites from silently shrinking
    if adapter_count != 7:
        raise RuntimeError(f"public camera cache test count changed: {adapter_count}")
    if core_count != 9:
        raise RuntimeError(f"camera line core test count changed: {core_count}")
    if optimized_adapter_count != adapter_count or optimized_core_count != core_count:
        raise RuntimeError("optimized public camera counts differ from debug")
    print(
        f"public camera cache: {adapter_count} adapter and {core_count} core tests passed "
        "in debug and opt-level=3 (no provider, store, lease, database, timer or network)"
    )


if __name__ == "__main__":
    main()
