#!/usr/bin/env python3
"""Compile and run detached forecast compute custody offline."""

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

ESTIMATE_SHA256 = "d2dcb3c8258466885f34b27e359a76762bb86abcb890fa92dbce506204306c68"
MERGE_SHA256 = "055d55488c099961003e002ee6408f80fe0fc38e8b1ebf611b784043be1917ae"


def verify_typescript_sources() -> None:
    """Pin detached admission, worker/direct and same-object revision obligations."""
    wsf = "".join(
        (ROOT / "server/lib/wsf/index.ts").read_text(encoding="utf-8").split()
    )
    isolation = "".join(
        (ROOT / "server/lib/forecastIsolation.ts").read_text(encoding="utf-8").split()
    )
    wsf_obligations = {
        "empty guard": "if(!schedules.length){return;}",
        "overlap guard": "if(estimateRefreshPromise)",
        "clock after overlap": "constnow=Date.now()",
        "five minute interval": "constESTIMATE_REFRESH_INTERVAL_MS=5*60*1000",
        "detached assignment": "estimateRefreshPromise=updateEstimatesIsolated(schedules)",
        "no retry failure": ".catch((error:unknown)=>",
        "promise finally": ".finally(()=>",
        "exact release": "estimateRefreshPromise=null;",
    }
    isolation_obligations = {
        "same object capture": "constscheduleRevisions=schedules.map((schedule)=>",
        "captured object and revision": "return{schedule,sourceUpdatedAt:schedule.sourceUpdatedAt,}",
        "production worker": 'if(process.env.NODE_ENV==="production"){constsnapshots=awaitrunForecastWorker(schedules);applyForecastSnapshots(schedules,snapshots);}',
        "direct compute": "else{awaitupdateEstimates(schedules);}",
        "same object stamp": "scheduleRevisions.forEach(({schedule,sourceUpdatedAt})=>",
        "revision fence": "if(schedule.sourceUpdatedAt===sourceUpdatedAt){schedule.forecastSourceUpdatedAt=sourceUpdatedAt;}",
        "last schedule key": "constsnapshotsByKey=newMap(snapshots.map((snapshot)=>[snapshot.key,snapshot]))",
        "last sailing time": "constslotsByTime=newMap(snapshot.slots.map((slot)=>[slot.time,slot]))",
    }
    # each exact source anchor fails closed on behavior drift
    for label, obligation in wsf_obligations.items():
        if obligation not in wsf:
            raise RuntimeError(f"forecast detached source drifted: {label}")
    # empty and overlap checks both remain before the source clock read
    if not (
        wsf.index(wsf_obligations["empty guard"])
        < wsf.index(wsf_obligations["overlap guard"])
        < wsf.index(wsf_obligations["clock after overlap"])
    ):
        raise RuntimeError("forecast empty/overlap/clock order drifted")
    # worker/direct and same-object merge behavior remain separately pinned
    for label, obligation in isolation_obligations.items():
        if obligation not in isolation:
            raise RuntimeError(f"forecast isolation source drifted: {label}")


def verify_frozen_owner(path: Path, expected: str, label: str) -> None:
    """Reject any drift in one independently accepted forecast owner."""
    with path.open("rb") as source:
        actual = hashlib.file_digest(source, "sha256").hexdigest()
    if actual != expected:
        raise RuntimeError(f"accepted {label} changed")


def main() -> None:
    """Format, lint, compile and execute exact async custody contracts."""
    # replaced compiler tools invalidate all local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_typescript_sources()
    jobs = ROOT / "rust/src/jobs"
    estimate = jobs / "forecast_estimate_refresh.rs"
    merge = jobs / "forecast_snapshot_merge.rs"
    custody = jobs / "forecast_estimate_async_custody.rs"
    tests = jobs / "forecast_estimate_async_custody_tests.rs"
    verify_frozen_owner(estimate, ESTIMATE_SHA256, "forecast estimate refresh")
    verify_frozen_owner(merge, MERGE_SHA256, "forecast snapshot merge")
    run(RUST / "rustfmt", "--edition=2024", "--check", custody, tests)
    # harness metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-estimate-async-custody-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{estimate}"] pub mod forecast_estimate_refresh;\n'
            f'#[path = r"{merge}"] pub mod forecast_snapshot_merge;\n'
            f'#[path = r"{custody}"] pub mod forecast_estimate_async_custody;\n'
            "pub mod jobs {\n"
            "pub use crate::{forecast_estimate_async_custody,forecast_estimate_refresh,forecast_snapshot_merge};\n"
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
        custody_output = run(binary, "forecast_estimate_async_custody::tests::")
        estimate_output = run(binary, "forecast_estimate_refresh::tests::")
        merge_output = run(binary, "forecast_snapshot_merge::tests::")
        optimized_custody_output = run(
            optimized_binary, "forecast_estimate_async_custody::tests::"
        )
        optimized_estimate_output = run(
            optimized_binary, "forecast_estimate_refresh::tests::"
        )
        optimized_merge_output = run(
            optimized_binary, "forecast_snapshot_merge::tests::"
        )
    custody_count = passed_tests(custody_output, "forecast async custody")
    estimate_count = passed_tests(estimate_output, "forecast estimate regression")
    merge_count = passed_tests(merge_output, "forecast merge regression")
    optimized_custody_count = passed_tests(
        optimized_custody_output, "optimized forecast async custody"
    )
    optimized_estimate_count = passed_tests(
        optimized_estimate_output, "optimized forecast estimate regression"
    )
    optimized_merge_count = passed_tests(
        optimized_merge_output, "optimized forecast merge regression"
    )
    # fixed counts prevent filtered suites from silently shrinking
    if (custody_count, estimate_count, merge_count) != (7, 5, 3):
        raise RuntimeError(
            "forecast async counts changed: "
            f"custody={custody_count}, estimate={estimate_count}, merge={merge_count}"
        )
    if (
        optimized_custody_count != custody_count
        or optimized_estimate_count != estimate_count
        or optimized_merge_count != merge_count
    ):
        raise RuntimeError("optimized forecast async counts differ from debug")
    print(
        f"forecast estimate async custody: {custody_count} custody, {estimate_count} frozen "
        f"estimate and {merge_count} frozen merge tests passed in debug and opt-level=3 "
        "(no worker, process, provider, database, timer, credential or network)"
    )


if __name__ == "__main__":
    main()
