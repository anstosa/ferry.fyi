#!/usr/bin/env python3
"""Compile the ordinary camera transport contract in a pinned offline harness."""

from __future__ import annotations

import hashlib
import tempfile
from pathlib import Path

from admitted_demand_event_refresh_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    passed_tests,
    run,
)


def main() -> None:
    """Format, lint, compile and run only pure camera transport fixtures."""
    # replaced compiler tools invalidate the evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    transport = jobs / "camera_line_detection_transport.rs"
    transport_tests = jobs / "camera_line_detection_transport_tests.rs"
    projection = jobs / "camera_detection_projection.rs"
    refresh = jobs / "camera_line_detection_refresh.rs"
    generated_types = ROOT / "rust/src/contract/generated_schedule.rs"
    generated_config = ROOT / "rust/src/contract/generated_camera_detection_config.rs"
    transport_source = transport.read_text(encoding="utf-8")
    # transport contracts cannot execute IO or read runtime configuration
    for forbidden in (
        "reqwest",
        "TcpStream",
        "std::env",
        "Command::new",
        "fetch(",
        "retry(",
    ):
        # reject accidental transport execution
        if forbidden in transport_source:
            raise RuntimeError(
                f"camera transport contains forbidden primitive: {forbidden}"
            )
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        transport,
        transport_tests,
    )

    # keep extracted authority, harness and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-line-transport-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin.rs"
        harness = scratch / "harness.rs"
        debug_binary = scratch / "camera-transport-debug"
        optimized_binary = scratch / "camera-transport-optimized"
        admin.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text(
                    encoding="utf-8"
                )
            ),
            encoding="utf-8",
        )
        harness.write_text(
            f'#[path = r"{generated_types}"]\n'
            "pub mod generated_schedule;\n"
            "pub mod contract {\n"
            "    pub use crate::generated_schedule::*;\n"
            "    #[allow(clippy::approx_constant)]\n"
            "    pub mod generated_camera_detection_config {\n"
            f'        include!(r"{generated_config}");\n'
            "    }\n"
            "    pub use generated_camera_detection_config::*;\n"
            "}\n"
            "pub mod api {\n"
            f'    #[path = r"{admin}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            f'#[path = r"{refresh}"]\n'
            "pub mod camera_line_detection_refresh;\n"
            f'#[path = r"{projection}"]\n'
            "pub mod camera_detection_projection;\n"
            f'#[path = r"{transport}"]\n'
            "pub mod camera_line_detection_transport;\n"
            "pub mod jobs {\n"
            "    pub use crate::{camera_detection_projection, "
            "camera_line_detection_refresh, camera_line_detection_transport};\n"
            "}\n",
            encoding="utf-8",
        )
        common = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "camera-transport.rmeta",
        )
        run(RUST / "rustc", *common, "-o", debug_binary)
        run(RUST / "rustc", "-O", *common, "-o", optimized_binary)
        debug_output = run(debug_binary, "camera_line_detection_transport::tests::")
        optimized_output = run(
            optimized_binary, "camera_line_detection_transport::tests::"
        )

    debug_count = passed_tests(debug_output, "camera transport debug")
    optimized_count = passed_tests(optimized_output, "camera transport optimized")
    # fixed counts keep every provider boundary in the evidence set
    if debug_count != 10 or optimized_count != 10:
        raise RuntimeError(
            "camera transport test count changed: "
            f"debug={debug_count}, optimized={optimized_count}"
        )
    print(
        "camera line detection transport: "
        f"{debug_count} debug and {optimized_count} optimized tests passed "
        "(pure requests and observed responses; no HTTP, DNS, provider, env, "
        "credential, timer, database or network IO)"
    )


if __name__ == "__main__":
    main()
