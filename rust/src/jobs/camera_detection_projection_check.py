#!/usr/bin/env python3
"""Compile canonical camera projection types and behavior in a pinned offline harness."""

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


def main() -> None:
    """Format, lint, compile and execute the isolated camera projection."""
    # replaced compiler tools invalidate the isolated evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first tool identity mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    contract = ROOT / "rust/src/contract/mod.rs"
    jobs_module = jobs / "mod.rs"
    projection = jobs / "camera_detection_projection.rs"
    projection_source = projection.read_text(encoding="utf-8")
    jobs_module_source = jobs_module.read_text(encoding="utf-8")
    duplicate_declarations = [
        "pub struct VehicleDetectionBox",
        "pub struct VehicleDetection",
        "pub struct CameraDetectionArea",
        "pub enum CameraLineDetectionDisposition",
        "pub struct CameraLineVehicleDetection",
        "pub enum CameraAreaOccupancyState",
        "pub struct CameraAreaOccupancy",
        "pub struct CameraLineDetectionResult",
        "pub struct CameraLineDetectionStatus",
    ]
    # handwritten public wire shapes would reopen contract drift
    for declaration in duplicate_declarations:
        if declaration in projection_source:
            raise RuntimeError(f"duplicate camera contract remains: {declaration}")
    # keep the staged config name while borrowing the complete canonical shape
    if "CameraDetectionCameraConfig as CameraDetectionConfig" not in projection_source:
        raise RuntimeError("camera config no longer aliases the generated full shape")
    reexport_start = "pub use camera_detection_projection::{"
    # one exact staged export block proves compatibility without mounting the jobs root
    if jobs_module_source.count(reexport_start) != 1:
        raise RuntimeError("camera projection re-export boundary drifted")
    reexport_offset = jobs_module_source.index(reexport_start)
    reexport_end = jobs_module_source.index("};", reexport_offset) + len("};")
    projection_reexport = jobs_module_source[reexport_offset:reexport_end]

    run(RUST / "rustfmt", "--edition=2024", "--check", projection)
    # keep harness, metadata and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-detection-projection-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "camera_detection_projection_harness.rs"
        debug_binary = scratch / "camera-detection-projection-debug"
        optimized_binary = scratch / "camera-detection-projection-optimized"
        harness.write_text(
            f'#[path = r"{contract}"]\n'
            "pub mod contract;\n"
            f'#[path = r"{projection}"]\n'
            "pub mod camera_detection_projection;\n"
            f"{projection_reexport}\n",
            encoding="utf-8",
        )
        common = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "camera-detection-projection.rmeta",
        )
        run(RUST / "rustc", *common, "-o", debug_binary)
        debug_output = run(debug_binary)
        run(RUST / "rustc", *common, "-O", "-o", optimized_binary)
        optimized_output = run(optimized_binary)

    debug_count = passed_tests(debug_output, "camera detection projection debug")
    optimized_count = passed_tests(
        optimized_output, "camera detection projection optimized"
    )
    # fixed counts keep canonical behavior cases from silently disappearing
    if debug_count != 7 or optimized_count != 7:
        raise RuntimeError(
            "camera detection projection test count changed: "
            f"debug={debug_count}, optimized={optimized_count}"
        )
    print(
        "camera detection projection: "
        f"{debug_count} debug and {optimized_count} optimized tests passed "
        "with generated camera DTOs (no providers, IO, timers, database or network)"
    )


if __name__ == "__main__":
    main()
