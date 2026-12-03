#!/usr/bin/env python3
"""Verify Google usage custody and causal fill reads against actual TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
SOURCES = {
    "rust/src/persistence/google_routes_usage.rs": "c5148f02e03a6caa18afdfd978dc7c29820471e159a7f4768f76629b7c0882dd",
    "rust/src/persistence/google_routes_usage_tests.rs": "b7985bf6ecbcc4bb50ef3a328251a55e891d062805d2120dc7b4644c5371310d",
    "rust/src/persistence/fill_timing_observation_read.rs": "aa04fedd840d621b704e84d6bca750f32aadf50e63de73d5ab9a5c16bdd77627",
    "rust/src/persistence/fill_timing_observation_read_tests.rs": "3fc124d6b0f96b68412f7fb11af424b6f2f8db813565ecde2b96ff6c7e669467",
    "rust/src/persistence/google_usage_observation_node_oracle.cjs": "bcc0ab016d15d8c2d74c8dce56a6934d9020aa183bf0415dc4b13a5e355357bc",
    "server/lib/googleRoutesUsage.ts": "415ff79eba90a724d9b5cc5b2fe59a8baac93d68c7f4c0185d18e97e28d9802b",
    "server/lib/capacityObservations.ts": "f85e0b99111f4417c7bc89e628980c485befc19ae87b0ace9ecf113226dfa8ab",
    "server/models/GoogleRoutesUsageMonth.ts": "66e5ba565c28d4504cb962cd6596be748a5eae9037f2cce1700816e42dd6aae9",
    "server/models/CapacityObservation.ts": "6c16e5e867e40899385e81e2dc6686e8201ed4b2fc34a32cc998175d451f7afb",
    "server/migrations/20261003000100-create-capacity-observations.js": "ec6f725de7765ec30bf11d6f61863843e402b0caaf0b2459c32a421763ddcd28",
    "server/migrations/20261003000200-create-google-routes-usage-months.js": "0a7125eeece41f5adfbe2d3998cae41a439320a8f7b39c3d72b086bb57b785f7",
    "server/migrations/20261003000300-allow-autocomplete-usage.js": "a85948ea6fdd759d63e8cd350e1e7f73456f6198cef62feca50fb7d1c6f722a8",
    "rust/src/api/fill_timing.rs": "e6a3a79ed00e06684d2824d089f5ce3454d7ba2fd5d3c6a2144aed71a9a98c70",
    "rust/src/api/sailing_chance.rs": "6d5789faebe3197fad8d872b08388e832f621eb620933480c98c9d7fad623f6f",
    "rust/src/api/generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    "rust/src/jobs/google_routes_usage_export.rs": "51e5a2540d3883350f6a10da7c4140a1d521cb36c8295bacaf6f0ebc54d9a94e",
    "rust/src/jobs/schedule.rs": "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b",
}
EXPECTED_NODE = (
    'GOOGLE_USAGE\t{"handle":{"month":"2026-11","sku":"compute_routes_essentials"},'
    '"month":"2026-11","snapshot":{"attemptCount":5,"estimatedBillable":5,'
    '"knownFailureCount":1,"month":"2026-11","sku":"compute_routes_pro",'
    '"successCount":2,"unresolvedCount":2},"trace":["begin",'
    '"findOrCreate:2026-11:compute_routes_essentials","increment:attemptCount",'
    '"reload","alert:80:8000","save","commit",'
    '"complete:successCount:2026-11:compute_routes_essentials"]}\n'
    'FILL_OBSERVATIONS\t{"empty":[],"observations":[{"allocationGroupId":'
    '"00000000-0000-4000-8000-000000000001","arrivalId":"8",'
    '"departureEstimateDriveUpSpaces":null,"departureId":"12",'
    '"departureTime":1000,"driveUpDisplayed":true,"driveUpSpaces":12,'
    '"forecastFullProbability":null,"forecastFullRisk":null,"forecastSource":null,'
    '"isCancelled":false,"maxSpaceCount":100,"modelInputSchemaVersion":'
    '"capacity-input-v1","pollId":"00000000-0000-4000-8000-000000000002",'
    '"projectedDepartureAt":null,"providerReportedAt":null,"receivedAt":900,'
    '"repairReason":null,"reportingStartedAtReceipt":null,'
    '"reportingStateAtReceipt":"inactive-all-open","reservableDisplayed":false,'
    '"reservableSpaces":null,"sourceKind":"wsf-direct",'
    '"triggerAllocationGroupId":null,"triggerPollId":null,'
    '"usableForFillLabel":false,"vesselId":"vessel"}],"queries":[{'
    '"arrivalId":"8","asOf":2500.75,"departureId":"12",'
    '"departureTimes":[1000,2000],"order":[["departureTime","ASC"],'
    '["receivedAt","ASC"],["id","ASC"]]}]}\n'
)


def run(*command: object) -> str:
    """Run one offline validation command with bounded environment state."""
    completed = subprocess.run(
        [*ISOLATION, *(str(value) for value in command)],
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
        },
        check=False,
        capture_output=True,
        text=True,
    )
    # surface the complete first failing compiler or oracle boundary.
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed: {' '.join(str(value) for value in command)}\n"
            f"{completed.stdout}\n{completed.stderr}"
        )
    return completed.stdout


def verify_sources() -> None:
    """Reject drift in every source, schema, and generated type under test."""
    for relative, expected in SOURCES.items():
        with (ROOT / relative).open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        # stop rather than silently validating a different authority graph.
        if actual != expected:
            raise RuntimeError(f"changed source authority: {relative}")


def passed(output: str, expected: int) -> None:
    """Require the complete nonempty Rust test inventory."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored;", output)
    if match is None or int(match[1]) != expected:
        raise RuntimeError(output)


def main() -> None:
    """Lint, compile, test both profiles, and execute actual TypeScript fixtures."""
    verify_sources()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--check", "--no-cache", __file__)
    oracle = ROOT / "rust/src/persistence/google_usage_observation_node_oracle.cjs"
    run(NODE, "--check", oracle)
    observed = run(NODE, oracle)
    if observed != EXPECTED_NODE:
        raise RuntimeError(f"changed actual TypeScript observations:\n{observed}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-google-usage-observation-"
    ) as directory:
        scratch = Path(directory)
        usage = scratch / "usage.rs"
        usage.write_text(
            f'''#![forbid(unsafe_code)]
pub mod jobs {{
#[path = r"{ROOT / "rust/src/jobs/schedule.rs"}"] pub mod schedule;
#[path = r"{ROOT / "rust/src/jobs/google_routes_usage_export.rs"}"] pub mod google_routes_usage_export;
}}
pub mod persistence {{ #[path = r"{ROOT / "rust/src/persistence/google_routes_usage.rs"}"] pub mod google_routes_usage; }}
'''
        )
        fill = scratch / "fill.rs"
        fill.write_text(
            f'''#![forbid(unsafe_code)]
pub mod api {{
#[path = r"{ROOT / "rust/src/api/generated_sailing_recommendation_request.rs"}"] pub(crate) mod canonical_generated;
pub mod sailing_recommendations {{ pub(crate) use super::canonical_generated as generated_request; }}
#[path = r"{ROOT / "rust/src/api/sailing_chance.rs"}"] pub mod sailing_chance;
#[path = r"{ROOT / "rust/src/api/fill_timing.rs"}"] pub mod fill_timing;
}}
pub mod persistence {{ #[path = r"{ROOT / "rust/src/persistence/fill_timing_observation_read.rs"}"] pub mod fill_timing_observation_read; }}
'''
        )
        rust_sources = [
            ROOT / "rust/src/persistence/google_routes_usage.rs",
            ROOT / "rust/src/persistence/google_routes_usage_tests.rs",
            ROOT / "rust/src/persistence/fill_timing_observation_read.rs",
            ROOT / "rust/src/persistence/fill_timing_observation_read_tests.rs",
        ]
        run(RUST / "rustfmt", "--edition=2024", "--check", *rust_sources)
        # strict Clippy covers both real source graphs before profile execution.
        for root in (usage, fill):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                root,
                "--emit=metadata",
                "-o",
                scratch / f"{root.stem}.rmeta",
            )
        for profile in ("0", "3"):
            usage_binary = scratch / f"usage-{profile}"
            fill_binary = scratch / f"fill-{profile}"
            for root, binary in ((usage, usage_binary), (fill, fill_binary)):
                run(
                    RUST / "rustc",
                    "--edition=2024",
                    "--test",
                    "-Dwarnings",
                    "-C",
                    f"opt-level={profile}",
                    root,
                    "-o",
                    binary,
                )
            passed(run(usage_binary, "--test-threads=1"), 13)
            passed(run(fill_binary, "--test-threads=1"), 15)
    verify_sources()
    print(
        "Google usage/observations: 13 usage and 15 fill tests/profile; "
        "atomic SQL custody and two exact TypeScript source observations passed"
    )


if __name__ == "__main__":
    main()
