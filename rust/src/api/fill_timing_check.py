#!/usr/bin/env python3
"""Verify fill timing computation against canonical TypeScript offline."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
TOOL_HASHES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
}
SOURCE_HASHES = {
    ROOT
    / "server/lib/fillTiming.ts": "671ad23239a565171383de61c71a156537919e7fa967850836ff97997ffcb992",
    ROOT
    / "shared/contracts/sailingRecommendations.ts": "c9d013ad202c33694ea33651ab6b8721f60a36416a2c1f5a8bdc1941e9821194",
    ROOT
    / "rust/src/api/generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    ROOT
    / "rust/src/api/sailing_chance.rs": "6d5789faebe3197fad8d872b08388e832f621eb620933480c98c9d7fad623f6f",
}


def run(*command: object, home: Path) -> str:
    """Run one pinned command without network access."""
    # normalize path-like arguments before isolation
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env={
            "HOME": str(home),
            "LC_ALL": "C",
            "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
        },
        capture_output=True,
        text=True,
    )
    # surface complete diagnostics at the first failing boundary
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def passed_tests(output: str, profile: str) -> int:
    """Read a nonempty successful Rust test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing summary cannot prove the estimator
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{profile} test summary missing or empty:\n{output}")
    return int(match.group(1))


def verify_hashes() -> None:
    """Reject replaced tools, canonical sources, or generated types."""
    # every exact tool and authority participates in the evidence boundary
    for path, expected in {**TOOL_HASHES, **SOURCE_HASHES}.items():
        with path.open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # stop at the first unreviewed replacement or source drift
        if actual != expected:
            label = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
            raise RuntimeError(f"unrecognized or drifted {label}")


def verify_actual_integration(scratch: Path) -> None:
    """Compile the real fill adapter through recommendation selection and assessment."""
    root = scratch / "actual-root.rs"
    number = scratch / "libjs_number_text.rlib"
    root.write_text(
        f'''#![forbid(unsafe_code)]
#[path="{ROOT / "rust/src/contract/source_graph.rs"}"] pub mod contract;
pub mod jobs {{
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/forecast_live_crossing.rs"}"] pub mod forecast_live_crossing;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_schedule_pair_refresh.rs"}"] pub mod wsf_schedule_pair_refresh;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_public_schedule_record.rs"}"] pub mod wsf_public_schedule_record;
 #[allow(dead_code)] #[path="{ROOT / "rust/src/jobs/wsf_capacity_projected_timing.rs"}"] pub mod wsf_capacity_projected_timing;
}}
pub mod api {{
 #[path="{ROOT / "rust/src/api/sailing_recommendations.rs"}"] pub mod sailing_recommendations;
 #[path="{ROOT / "rust/src/api/sailing_chance.rs"}"] pub mod sailing_chance;
 #[path="{ROOT / "rust/src/api/fill_timing.rs"}"] pub mod fill_timing;
 #[path="{ROOT / "rust/src/api/sailing_recommendation_compute.rs"}"] pub mod sailing_recommendation_compute;
 #[path="{ROOT / "rust/src/api/fill_timing_adapter.rs"}"] pub mod fill_timing_adapter;
}}
''',
        encoding="utf-8",
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-type=rlib",
        "--crate-name=js_number_text",
        ROOT / "rust/spikes/js_number_text.rs",
        "-o",
        number,
        home=scratch,
    )
    common = [
        "--edition=2024",
        "--test",
        "-D",
        "warnings",
        "--extern",
        f"js_number_text={number}",
        root,
    ]
    run(
        RUST / "clippy-driver",
        *common,
        "--emit=metadata",
        "-o",
        scratch / "actual.rmeta",
        home=scratch,
    )
    # prove the exact production graph in both compiler profiles
    for level in ("0", "3"):
        binary = scratch / f"actual-tests-{level}"
        run(
            RUST / "rustc",
            *common,
            "-C",
            f"opt-level={level}",
            "-o",
            binary,
            home=scratch,
        )
        count = passed_tests(
            run(
                binary,
                "api::fill_timing_adapter::tests::",
                "--quiet",
                home=scratch,
            ),
            f"actual adapter opt-level={level}",
        )
        # one focused test proves both selection and assessment composition
        if count != 1:
            raise RuntimeError(f"actual adapter test count changed: {count}")


def main() -> None:
    """Format, lint, test, and compare both compiler profiles to TypeScript."""
    verify_hashes()
    api = ROOT / "rust/src/api"
    source = api / "fill_timing.rs"
    adapter = api / "fill_timing_adapter.rs"
    parity = api / "fill_timing_parity.rs"
    oracle = api / "fill_timing_node_oracle.cjs"
    generator = api / "generate-sailing-recommendation-request.mjs"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-fill-timing-"
    ) as directory:
        scratch = Path(directory)
        test_debug = scratch / "tests-debug"
        test_optimized = scratch / "tests-optimized"
        parity_debug = scratch / "parity-debug"
        parity_optimized = scratch / "parity-optimized"
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            source,
            adapter,
            parity,
            home=scratch,
        )
        run(NODE, generator, "--check", home=scratch)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            parity,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
            home=scratch,
        )
        test_flags = ["--edition=2024", "--test", "-D", "warnings", parity]
        run(RUST / "rustc", *test_flags, "-o", test_debug, home=scratch)
        run(
            RUST / "rustc",
            *test_flags,
            "-C",
            "opt-level=3",
            "-o",
            test_optimized,
            home=scratch,
        )
        debug_count = passed_tests(
            run(test_debug, "fill_timing::tests::", "--quiet", home=scratch),
            "debug",
        )
        optimized_count = passed_tests(
            run(test_optimized, "fill_timing::tests::", "--quiet", home=scratch),
            "optimized",
        )
        # profile disagreement invalidates deterministic estimator evidence
        if optimized_count != debug_count:
            raise RuntimeError("optimized fill timing test count differs from debug")
        binary_flags = ["--edition=2024", "-D", "warnings", parity]
        run(RUST / "rustc", *binary_flags, "-o", parity_debug, home=scratch)
        run(
            RUST / "rustc",
            *binary_flags,
            "-C",
            "opt-level=3",
            "-o",
            parity_optimized,
            home=scratch,
        )
        expected = run(NODE, oracle, home=scratch)
        debug_parity = run(parity_debug, home=scratch)
        optimized_parity = run(parity_optimized, home=scratch)
        # compare every generated output field and binary64 value exactly
        if debug_parity != expected:
            raise RuntimeError("debug Rust fill timing output differs from TypeScript")
        if optimized_parity != expected:
            raise RuntimeError(
                "optimized Rust fill timing output differs from TypeScript"
            )
        verify_actual_integration(scratch)
    print(
        f"fill timing compute: {debug_count} tests/profile and 10 exact TypeScript "
        "differential cases plus 1 actual adapter integration/profile passed "
        "(no network, provider, database, credential or runtime)"
    )


# run only as a direct checker command
if __name__ == "__main__":
    main()
