#!/usr/bin/env python3
"""Verify the actual sailing recommendation compute source in isolated memory."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUSTC = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc")
SCRATCH = Path("/dev/shm/ferry-sailing-recommendation-compute")
PINS = {
    "shared/data/boardingRules.ts": "f549aa3d31c74ca42b427db3c92c361ed9f8b9e4021794ab2f7f8b473e5bfb9b",
    "shared/data/route-terminal-ids.json": "b95e49daaf81e7ef2d3055a5e8e2fbff08f844b105a1ae36599fe612d6b42b43",
    "server/lib/sailingRecommendations.ts": "45c4ee230a713aa0556441ee7fd7583e54d977abed6723423b50b3a1bd1b69cd",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/src/contract/source_graph.rs": "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "rust/src/api/sailing_recommendations.rs": "0b72a74e1b740b3ee25ff17790bc55c9ab80e3fe414a6dd81da9e5b35db3e6bb",
    "rust/src/api/generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    "rust/src/api/sailing_chance.rs": "6d5789faebe3197fad8d872b08388e832f621eb620933480c98c9d7fad623f6f",
    "rust/src/api/sailing_recommendation_compute.rs": "0e774c795b7567e7ca74fd0a9578b5c742e2df1a4a831da3db26f8676278155b",
    "rust/src/api/sailing_recommendation_compute_tests.rs": "26b27f5ed37c9f217ae52df0ce593dcf64f42e616e184f914ed814abe5060a23",
    "rust/src/api/generated_boarding_rules.rs": "48d63dd0bcfc5cd7c0d71340f409b9e770be6a47a41d9773e84e06a36574fb2e",
    "rust/src/api/generate-boarding-rules.mjs": "2c3386e42118353dd2f4bffc0ffe327de9bff2b09989c76aac0fc8b3329006ec",
    "rust/src/api/generate-boarding-rules.test.mjs": "4e621bfeff5a22179a8ae34a3da2b008e9e08dad440cd61ca62376a9861fd11b",
    "rust/src/api/sailing_recommendation_compute_node_oracle.cjs": "86adb7f6e23ca967ec3682aa069fb4c6276096a82e0c542b6ec93c167284e284",
    "rust/src/api/sailing_recommendation_compute_cases.tsv": "fba5186226e97070502fc9a0c76fd46e0dd3751b75dbe742c6c8c5ea858d4dd6",
    "rust/src/jobs/forecast_live_crossing.rs": "bdd7fac3942e651d15742e57b73aae680b0eba20536aa8fbba1d1c0a559a69c4",
    "rust/src/jobs/wsf_schedule_pair_refresh.rs": "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    "rust/src/jobs/wsf_public_schedule_record.rs": "fb183c2ae0b088286319d86b15f107e4309a6dbd289ed591b8b32c8c014a4ceb",
    "rust/src/jobs/wsf_capacity_projected_timing.rs": "b87d4a6c00d4f76587f77c929ff494f967206c79625870d893b651793e6ccfe0",
}


# run one checked command and retain its complete output
def run(command: list[str], *, cwd: Path = ROOT) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=cwd,
        check=True,
        text=True,
        capture_output=True,
    )


# verify every direct source edge before compiling the fixture graph
def verify_pins() -> None:
    # compare exact source bytes for every owned edge
    for relative, expected in PINS.items():
        actual = hashlib.sha256((ROOT / relative).read_bytes()).hexdigest()
        # reject any stale or silently widened dependency
        if actual != expected:
            raise RuntimeError(f"source pin drift: {relative}: {actual}")


# construct the smallest actual source graph needed by the compute owner
def write_root() -> Path:
    source = f'''#![forbid(unsafe_code)]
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
 #[path="{ROOT / "rust/src/api/sailing_recommendation_compute.rs"}"] pub mod sailing_recommendation_compute;
}}
'''
    root = SCRATCH / "root.rs"
    root.write_text(source)
    return root


# compile and execute the exact Rust graph in both required profiles
def verify_rust(root: Path) -> None:
    number = SCRATCH / "libjs_number_text.rlib"
    run(
        [
            str(RUSTC),
            "--edition",
            "2024",
            "--crate-type",
            "rlib",
            "--crate-name",
            "js_number_text",
            str(ROOT / "rust/spikes/js_number_text.rs"),
            "-o",
            str(number),
        ]
    )
    # verify unoptimized and optimized semantics separately
    for level in ("0", "3"):
        binary = SCRATCH / f"compute-tests-{level}"
        run(
            [
                str(RUSTC),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                "-C",
                f"opt-level={level}",
                "--extern",
                f"js_number_text={number}",
                str(root),
                "-o",
                str(binary),
            ]
        )
        executed = run([str(binary), "--quiet"])
        # require the exact current aggregate test count
        if "33 passed" not in executed.stdout:
            raise RuntimeError(f"unexpected Rust test result: {executed.stdout}")
        print(f"Sailing recommendation compute opt-level={level}: 33 tests passed")


# verify generated and TypeScript differential authorities
def verify_node() -> None:
    run(["node", "rust/src/api/generate-boarding-rules.mjs", "--check"])
    run(["node", "--test", "rust/src/api/generate-boarding-rules.test.mjs"])
    oracle = run(
        ["node", "rust/src/api/sailing_recommendation_compute_node_oracle.cjs"]
    ).stdout
    expected = (
        ROOT / "rust/src/api/sailing_recommendation_compute_cases.tsv"
    ).read_text()
    # reject semantic drift from the exact TypeScript selection source
    if oracle != expected:
        raise RuntimeError(
            "TypeScript sailing recommendation differential fixture drift"
        )


# execute the bounded isolated verification and always clean private memory
def main() -> None:
    verify_pins()
    verify_node()
    shutil.rmtree(SCRATCH, ignore_errors=True)
    SCRATCH.mkdir()
    try:
        verify_rust(write_root())
    finally:
        shutil.rmtree(SCRATCH, ignore_errors=True)


if __name__ == "__main__":
    main()
