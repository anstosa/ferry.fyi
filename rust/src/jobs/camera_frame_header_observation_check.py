#!/usr/bin/env python3
"""Compile and run the camera frame HTTP-date bridge offline."""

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
HTTP_DATE_SHA256 = "3ffb601bcb7992a33910cd03c3b8618a746580c0f2ad67f9196bb8795a31f401"


def verify_typescript_source() -> None:
    """Pin the source Date.parse, response-status and failure boundaries."""
    source = (ROOT / "server/lib/cameraFrames.ts").read_text(encoding="utf-8")
    compact = "".join(source.split())
    obligations = {
        "native parse": "consttime=Date.parse(value)",
        "invalid parse": "if(Number.isNaN(time)){returnnull;}",
        "floor seconds": "returnMath.floor(time/1000)",
        "status before headers": "if(!response.ok){thrownewError(`HEAD${response.status}`);}",
        "last modified": 'constlastModifiedAt=parseHttpDate(getHeader(response,"last-modified"))',
        "provider error": "getErrorMessage(error)",
    }
    # each source semantic anchor fails closed on drift
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"camera frame date source drifted: {label}")
    # response rejection must remain earlier than Date.parse header consumption
    if compact.index(obligations["status before headers"]) > compact.index(
        obligations["last modified"]
    ):
        raise RuntimeError("camera frame status/date order drifted")


def verify_frozen_owner(path: Path, expected: str, label: str) -> None:
    """Reject any drift in one independently accepted owner module."""
    with path.open("rb") as source:
        actual = hashlib.file_digest(source, "sha256").hexdigest()
    if actual != expected:
        raise RuntimeError(f"accepted {label} changed")


def main() -> None:
    """Format, lint, compile and execute exact date-bridge contracts."""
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
    bridge = jobs / "camera_frame_header_observation.rs"
    tests = jobs / "camera_frame_header_observation_tests.rs"
    http_date = ROOT / "rust/src/http/http_date.rs"
    verify_frozen_owner(tracker, TRACKER_SHA256, "camera frame tracker")
    verify_frozen_owner(http_date, HTTP_DATE_SHA256, "HTTP date decoder")
    run(RUST / "rustfmt", "--edition=2024", "--check", bridge, tests)
    # harness metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-frame-header-observation-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            "pub mod http {\n"
            f'#[path = r"{http_date}"] pub mod http_date;\n'
            "}\n"
            f'#[path = r"{tracker}"] pub mod camera_frame_status_tracker;\n'
            f'#[path = r"{bridge}"] pub mod camera_frame_header_observation;\n'
            "pub mod jobs {\n"
            "pub use crate::{camera_frame_header_observation,camera_frame_status_tracker};\n"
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
        bridge_output = run(binary, "camera_frame_header_observation::tests::")
        tracker_output = run(binary, "camera_frame_status_tracker::tests::")
        date_output = run(binary, "http::http_date::tests::")
        optimized_bridge_output = run(
            optimized_binary, "camera_frame_header_observation::tests::"
        )
        optimized_tracker_output = run(
            optimized_binary, "camera_frame_status_tracker::tests::"
        )
        optimized_date_output = run(optimized_binary, "http::http_date::tests::")
    bridge_count = passed_tests(bridge_output, "camera frame header observation")
    tracker_count = passed_tests(tracker_output, "camera frame tracker regression")
    date_count = passed_tests(date_output, "HTTP date regression")
    optimized_bridge_count = passed_tests(
        optimized_bridge_output, "optimized camera frame header observation"
    )
    optimized_tracker_count = passed_tests(
        optimized_tracker_output, "optimized camera frame tracker regression"
    )
    optimized_date_count = passed_tests(
        optimized_date_output, "optimized HTTP date regression"
    )
    # fixed counts prevent filtered suites from silently shrinking
    if (bridge_count, tracker_count, date_count) != (6, 9, 3):
        raise RuntimeError(
            "camera frame date counts changed: "
            f"bridge={bridge_count}, tracker={tracker_count}, date={date_count}"
        )
    if (
        optimized_bridge_count != bridge_count
        or optimized_tracker_count != tracker_count
        or optimized_date_count != date_count
    ):
        raise RuntimeError("optimized camera frame date counts differ from debug")
    print(
        f"camera frame header observation: {bridge_count} bridge, {tracker_count} frozen "
        f"tracker and {date_count} frozen date tests passed in debug and opt-level=3 "
        "(no process, HTTP, timer, provider, database, credential or network)"
    )


if __name__ == "__main__":
    main()
