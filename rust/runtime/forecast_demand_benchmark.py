#!/usr/bin/env python3
"""Compare current production Node and optimized Rust over the frozen demand fixture."""

import argparse
import difflib
import json
import math
import os
import runpy
import statistics
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
CHECKER = ROOT / "rust/src/supporter_source_library_check.py"
RUST_SOURCE = HERE / "forecast_demand_benchmark.rs"
NODE_SOURCE = HERE / "forecast_demand_benchmark_node.ts"
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")


def command_output(command: list[object], *, timeout: int = 180) -> str:
    """Run one bounded local command and preserve diagnostics on failure."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                **os.environ,
                "NODE_DISABLE_COMPILE_CACHE": "1",
                "NODE_ENV": "production",
                "TMPDIR": "/dev/shm",
            },
            stderr=subprocess.STDOUT,
            text=True,
            timeout=timeout,
        )
    except subprocess.CalledProcessError as error:
        # surface the isolated child diagnostic with the failed command
        raise RuntimeError(error.output) from error


def build(scratch: Path, application_directory: Path | None) -> Path:
    """Build the audited application graph and standalone optimized benchmark."""
    graph = runpy.run_path(str(CHECKER))
    rustc = graph["RUST"] / "rustc"
    # either reuse one exact optimized graph or build it wholly in tmpfs
    if application_directory is not None:
        application = application_directory / "libferry_application.rlib"
        if not application.is_file():
            raise RuntimeError(f"missing optimized application rlib: {application}")
        dependencies: tuple[str, ...] = (
            "-L",
            f"dependency={application_directory}",
        )
    else:
        dependencies = graph["compile_internal_source_libraries"](
            scratch / "internal", "3", compiler=rustc
        )
        application = scratch / "libferry_application.rlib"
        graph["run"](
            rustc,
            "--edition=2024",
            "--crate-name=ferry_application",
            "--crate-type=rlib",
            "-Dwarnings",
            "-C",
            "opt-level=3",
            graph["SOURCE"],
            *dependencies,
            "-o",
            application,
            timeout=300,
        )
    binary = scratch / "forecast-demand-benchmark"
    graph["run"](
        rustc,
        "--edition=2024",
        "-Dwarnings",
        "-C",
        "opt-level=3",
        "-L",
        f"dependency={scratch}",
        "--extern",
        f"ferry_application={application}",
        RUST_SOURCE,
        *dependencies,
        "-o",
        binary,
        timeout=120,
    )
    return binary


def isolated(command: list[object]) -> list[object]:
    """Run a prepared artifact without network or writable repository access."""
    return [
        BWRAP,
        "--unshare-net",
        "--unshare-pid",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--ro-bind",
        "/dev/shm",
        "/dev/shm",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--chdir",
        ROOT / "server",
        "--",
        *command,
    ]


def node_command(*arguments: object) -> list[object]:
    """Select the repository's TypeScript loader and production Node source."""
    return [
        NODE,
        ROOT / "scripts/register-esbuild.js",
        NODE_SOURCE,
        *arguments,
    ]


def verify(binary: Path) -> None:
    """Require every binary64 result and nullable field to match before timing."""
    node = command_output(isolated(node_command("verify")))
    rust = command_output(isolated([binary, "verify"]))
    # report the first useful exact divergence instead of timing incomparable work
    if node != rust:
        difference = "".join(
            difflib.unified_diff(
                node.splitlines(keepends=True),
                rust.splitlines(keepends=True),
                fromfile="node",
                tofile="rust",
                n=2,
            )
        )
        raise RuntimeError(f"Node/Rust output parity failed\n{difference[:4000]}")
    lines = node.splitlines()
    # prevent an empty or truncated oracle from passing by equality
    if len(lines) != 48 or any(line.split("|", 1)[0] != str(index) for index, line in enumerate(lines)):
        raise RuntimeError("invalid 48-target parity oracle")


def percentile(values: list[int], probability: float) -> int:
    """Return the nearest-rank percentile used for the short benchmark report."""
    ordered = sorted(values)
    rank = max(1, math.ceil(probability * len(ordered)))
    return ordered[rank - 1]


def summary(values: list[int]) -> dict[str, float | int]:
    """Summarize one nanosecond sample series without hiding its sample count."""
    return {
        "count": len(values),
        "median_ms": statistics.median(values) / 1_000_000,
        "p95_ms": percentile(values, 0.95) / 1_000_000,
        "min_ms": min(values) / 1_000_000,
        "max_ms": max(values) / 1_000_000,
    }


def measure(binary: Path, warmups: int, samples: int) -> dict[str, object]:
    """Measure the parity-gated production subphases in isolated processes."""
    node = json.loads(
        command_output(
            isolated(node_command("time", warmups, samples)),
            timeout=300,
        )
    )
    rust = json.loads(
        command_output(
            isolated([binary, "time", warmups, samples]),
            timeout=300,
        )
    )
    report: dict[str, object] = {
        "scope": "pure demand-shock component; not a whole forecast job",
        "fixture": {
            "history_rows": 5_110,
            "base_samples": 16,
            "adjustment_targets": 48,
        },
        "measurement": {"warmups": warmups, "samples": samples},
        "parity": "48/48 outputs match at binary64/property level",
        "phases": {},
    }
    # report the same two production phases independently
    for phase in (
        "history_index_build_ns",
        "reused_index_adjustment_batch_ns",
    ):
        node_summary = summary(node[phase])
        rust_summary = summary(rust[phase])
        report["phases"][phase.removesuffix("_ns")] = {
            "node": node_summary,
            "optimized_rust": rust_summary,
            "median_speedup": node_summary["median_ms"]
            / rust_summary["median_ms"],
            "p95_speedup": node_summary["p95_ms"] / rust_summary["p95_ms"],
        }
    return report


def main() -> None:
    """Build in tmpfs, parity-gate, and optionally run coordinated timings."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--time", action="store_true", help="run timings after parity")
    parser.add_argument(
        "--application-dir",
        type=Path,
        help="reuse a prepared optimized application rlib and sibling dependencies",
    )
    parser.add_argument("--warmups", type=int, default=5)
    parser.add_argument("--samples", type=int, default=30)
    options = parser.parse_args()
    # reject accidental empty or excessive ad hoc timing requests
    if options.warmups <= 0 or options.samples <= 0 or options.samples > 1_000:
        parser.error("warmups and samples must be positive; samples must not exceed 1000")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-demand-shock-benchmark-"
    ) as directory:
        binary = build(Path(directory), options.application_dir)
        verify(binary)
        # compile and parity-check freely while keeping timing explicit
        if not options.time:
            print("Node/Rust demand-shock parity passed for all 48 targets")
            return
        print(json.dumps(measure(binary, options.warmups, options.samples), indent=2))


if __name__ == "__main__":
    main()
