#!/usr/bin/env python3
"""Compile and run public camera-frame service composition offline."""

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

TRACKER_SHA256 = "b5db343f36585766aa32e51185cccbebe4901dcbfed5c7567e3ec100beef2ecf"


def verify_typescript_source() -> None:
    """Pin the model selection, single tracker call and Math.min behavior."""
    source = (ROOT / "server/services/public/cameras.ts").read_text(encoding="utf-8")
    compact = "".join(source.split())
    obligations = {
        "ordered model lookup": ".map((cameraId)=>Camera.getByIndex(cameraId))",
        "unknown filter": ".filter((camera):cameraisCamera=>Boolean(camera))",
        "single tracker call": "constframes=awaitgetCameraFrameStatuses(cameras)",
        "numeric source filter": '.filter((time):timeisnumber=>typeoftime==="number")',
        "source minimum": "sourceUpdatedAt:sourceTimes.length?Math.min(...sourceTimes):null",
    }
    # every semantic anchor fails closed if the source service changes
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"public camera frame source drifted: {label}")
    # the service must invoke its tracker exactly once, including empty selections
    if compact.count("getCameraFrameStatuses(cameras)") != 1:
        raise RuntimeError("public camera frame tracker invocation count drifted")


def main() -> None:
    """Format, lint, compile and execute the exact service and tracker contracts."""
    # replaced compiler tools invalidate all local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_typescript_source()
    jobs = ROOT / "rust/src/jobs"
    tracker = jobs / "camera_frame_status_tracker.rs"
    service = jobs / "public_camera_frame_service.rs"
    key_order = jobs / "javascript_object_key_order.rs"
    tests = jobs / "public_camera_frame_service_tests.rs"
    api = ROOT / "rust/src/api/camera_frames.rs"
    # the independently accepted tracker remains immutable in this composition slice
    with tracker.open("rb") as tracker_file:
        tracker_hash = hashlib.file_digest(tracker_file, "sha256").hexdigest()
    if tracker_hash != TRACKER_SHA256:
        raise RuntimeError("accepted camera frame tracker changed")
    run(RUST / "rustfmt", "--edition=2024", "--check", api, key_order, service, tests)
    # harness metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-camera-frame-service-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            "pub mod api {\n"
            f'#[path = r"{api}"] pub mod camera_frames;\n'
            "}\n"
            "pub mod http {\n"
            f'#[path = r"{ROOT / "rust/src/http/http_date.rs"}"] pub mod http_date;\n'
            "}\n"
            f'#[path = r"{tracker}"] pub mod camera_frame_status_tracker;\n'
            f'#[path = r"{key_order}"] pub mod javascript_object_key_order;\n'
            f'#[path = r"{service}"] pub mod public_camera_frame_service;\n'
            "pub mod jobs {\n"
            "pub use crate::{camera_frame_status_tracker,javascript_object_key_order,public_camera_frame_service};\n"
            "}\n",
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
        service_output = run(binary, "public_camera_frame_service::tests::")
        tracker_output = run(binary, "camera_frame_status_tracker::tests::")
        optimized_service_output = run(
            optimized_binary, "public_camera_frame_service::tests::"
        )
        optimized_tracker_output = run(
            optimized_binary, "camera_frame_status_tracker::tests::"
        )
    service_count = passed_tests(service_output, "public camera frame service")
    tracker_count = passed_tests(tracker_output, "camera frame tracker regression")
    optimized_service_count = passed_tests(
        optimized_service_output, "optimized public camera frame service"
    )
    optimized_tracker_count = passed_tests(
        optimized_tracker_output, "optimized camera frame tracker regression"
    )
    # fixed counts prevent filtered suites from silently shrinking
    if service_count != 6 or tracker_count != 9:
        raise RuntimeError(
            f"camera frame counts changed: service={service_count}, tracker={tracker_count}"
        )
    if (
        optimized_service_count != service_count
        or optimized_tracker_count != tracker_count
    ):
        raise RuntimeError("optimized camera frame counts differ from debug")
    print(
        f"public camera frame service: {service_count} service and {tracker_count} frozen "
        "tracker tests passed in debug and opt-level=3 (no HTTP, model, timer, database, "
        "credential or network)"
    )


if __name__ == "__main__":
    main()
