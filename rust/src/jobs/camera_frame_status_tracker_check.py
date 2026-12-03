#!/usr/bin/env python3
"""Compile and run the process-local camera frame tracker offline."""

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


def verify_typescript_source() -> None:
    """Pin the source concurrency, timing, transport and fallback obligations."""
    source = (ROOT / "server/lib/cameraFrames.ts").read_text(encoding="utf-8")
    compact = "".join(source.split())
    obligations = {
        "concurrent input map": "conststatuses=awaitPromise.all(cameras.map(async(camera)=>{returnawaitthis.getStatus(camera);}))",
        "in-flight join": "if(state?.inProgress){returnawaitstate.inProgress;}",
        "cached status": "state?.status&&nowMs-state.lastCheckedAtMs<this.minCheckIntervalMs",
        "start-anchored interval": "constDEFAULT_MIN_CHECK_INTERVAL_MS=9500",
        "strict stale threshold": "returncheckedAt*1000-frameUpdatedAt*1000>staleThresholdMs",
        "HEAD request": 'this.fetchImpl(camera.image.url,{method:"HEAD",signal:controller.signal,})',
        "request timeout": "constDEFAULT_TIMEOUT_MS=5000",
        "validator order": '[getHeader(response,"etag"),getHeader(response,"last-modified"),getHeader(response,"content-length"),].filter',
        "prior fallback": "return{...previous,checkedAt,error,isStale:isFrameStale(checkedAt,previous.frameUpdatedAt,this.staleThresholdMs),}",
    }
    # each exact semantic anchor fails closed on source drift
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"camera frame source obligation drifted: {label}")
    # joining must remain earlier than the cache-age decision
    if compact.index(obligations["in-flight join"]) > compact.index(
        obligations["cached status"]
    ):
        raise RuntimeError("camera frame in-flight/cache order drifted")


def main() -> None:
    """Format, lint, compile and execute exact tracker contracts."""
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
    tests = jobs / "camera_frame_status_tracker_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", tracker, tests)
    # all generated harness artifacts stay on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-frame-status-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            "pub mod http {\n"
            f'#[path = r"{ROOT / "rust/src/http/http_date.rs"}"] pub mod http_date;\n'
            "}\n"
            f'#[path = r"{tracker}"] pub mod camera_frame_status_tracker;\n',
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
        debug_output = run(binary, "camera_frame_status_tracker::tests::")
        optimized_output = run(optimized_binary, "camera_frame_status_tracker::tests::")
    debug_count = passed_tests(debug_output, "camera frame status tracker")
    optimized_count = passed_tests(
        optimized_output, "optimized camera frame status tracker"
    )
    # fixed counts prevent a filtered suite from silently shrinking
    if debug_count != 9:
        raise RuntimeError(f"camera frame tracker test count changed: {debug_count}")
    if optimized_count != debug_count:
        raise RuntimeError("optimized camera frame tracker count differs from debug")
    print(
        f"camera frame status tracker: {debug_count} tests passed in debug and "
        "opt-level=3 (no HTTP, provider, database, timer, credential or network)"
    )


if __name__ == "__main__":
    main()
