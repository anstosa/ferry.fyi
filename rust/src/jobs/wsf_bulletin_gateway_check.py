#!/usr/bin/env python3
"""Verify held bulletin model, persistence and shared notification gateway."""

from __future__ import annotations

import hashlib
import json
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PERSISTENCE = ROOT / "rust/src/persistence"
RUNTIME = JOBS / "wsf_notification_runtime_boundary_check.py"
MODEL_ORACLE = JOBS / "wsf_bulletin_cache_node_oracle.cjs"
SQL_ORACLE = PERSISTENCE / "wsf_bulletin_sql_node_oracle.cjs"
CONTRACT_GENERATOR = ROOT / "rust/tools/generate-schedule-contract.mjs"
GENERATED_CONTRACT = ROOT / "rust/src/contract/generated_schedule.rs"
CONTRACT_ROOT = ROOT / "rust/src/contract/source_graph.rs"
NEW_JOBS = ("wsf_bulletin_cache", "wsf_notification_async_queue_gateway")
# the bulletin parser reads aliases from the held static terminal authority
ROUTE_ALIAS_JOBS = ("wsf_terminal_model_cache", "wsf_terminal_static_authority")
HARNESS_JOBS = (*NEW_JOBS, *ROUTE_ALIAS_JOBS)
SQL_MODULE = "wsf_bulletin_sql"
DIRECT_INPUTS = (
    RUNTIME,
    MODEL_ORACLE,
    SQL_ORACLE,
    ROOT / "server/models/Bulletin.ts",
    ROOT / "server/models/PersistedBulletin.ts",
    ROOT / "server/models/Terminal.ts",
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/migrations/20260627000100-create-bulletins.js",
    ROOT / "shared/lib/bulletins.ts",
    ROOT / "shared/lib/ssrRouteMatch.ts",
    ROOT / "shared/data/terminals.json",
    ROOT / "shared/contracts/bulletins.ts",
    CONTRACT_GENERATOR,
    GENERATED_CONTRACT,
    CONTRACT_ROOT,
    ROOT / "node_modules/html-to-text/package.json",
    ROOT / "node_modules/html-to-text/lib/html-to-text.cjs",
    *(JOBS / f"{module}.rs" for module in NEW_JOBS),
    *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
    PERSISTENCE / f"{SQL_MODULE}.rs",
    PERSISTENCE / f"{SQL_MODULE}_tests.rs",
    *(JOBS / f"{module}.rs" for module in ROUTE_ALIAS_JOBS),
    *(JOBS / f"{module}_tests.rs" for module in ROUTE_ALIAS_JOBS),
    JOBS / "wsf_terminal_static_authority_data.rs",
)
PINNED_HASHES: tuple[str, ...] = (
    "af57e795ee4363caea1daef399b200ca074f150fa03cc52e4f836e2f0a70d3c2",
    "88a25211ca66457a51241b27005a786f0be4da372131d9e84e491059481611f2",
    "1fd821e377fa9d9ee48d951406dfe52839cab3c62230152598274d4951e36b41",
    "756e1b83d252cccb20daa6611ad55e07980523295927595dd78a2d9b1f4a94a1",
    "8c12f909cbd75cd6c8880fbef887d00593c2ede0b79cbe642ac803e61fba6edb",
    "a6a216a920ffb460d022d0ce151a8cb71b688d4f36048c49afd04d42d4cc5219",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "7a4c8f6459b86f3a403507b4a9abb2ee1ad64cfd0c430557288802e20fbb14de",
    "8d10470f6f0d356fbc4c0e558d61cc0a5584413174185515b6c1825129d24e58",
    "dd3cce8d0ecdb84d162cd1c65423c40c7b5c3817608fad0cc4281aa4b90d9a9f",
    "50cb9d00563bdfefb78e226a5b126e1408bdae09e527e64811ef9c6113ae6d36",
    "f2b25401e31997708ccd198094cd6b72399c1756d48364a525aa624c7cc9eda5",
    "0802113e1a8dde5f5650c9c39a59f273d45e7e581cb9697107d39785c4b60a4e",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    "29ed7a8fc180e25a0e31bd83a393c4a344b400a81c5d6a23e084a3d62a4dec4b",
    "8f7b99b99af36cf43da3546917f7d44b12c66746afd4c7cf717226c4a821aefa",
    "a78b826046990b7d98c307068116bfd456a67e7c6d8f45ac2fe897aeee1a0cb2",
    "2f2ef7b2e26d7f31c4fcd1f76c1a8de722cf9da01982a5a0f489c892d8f4f4ed",
    "2febb717b09ff33d469009ee55e5ab4ed7c1755873df09ddd9789c8cdc216d60",
    "f20c83a560f3ea33ba59d794a24e7ecb72e6ac11f6bdb6e3a622ce5ed33c1c77",
    "043f6693cfb2b941a8ddbb136299a4d902bfafcdc20929f53598aeb6209a0be2",
    "49230cac662b29e74b38ebb41d85e4f57121b0549e601f7e21aec909c60eb9a7",
    "07092624a8a18fb3956e3a8ddbf804b5a428d9dbc93ca831a85a2ff43fe64330",
    "62c4e1ee1406763085c68787cd7e6889a0accb9da1f8b2ab8b10de30da69668b",
    "98440652598db9a70c25823fb8f1fb4a9931521eec1d5ea33360ce2bd5796a86",
    "7cef2288c6f663a1d0c5615eda9e1e669441d621526e51bca1663f0fea39d0fe",
    "78b2968c3e51ff983fd2a63fcaad1e6faf4a7d3ee46ff75df7bb2678d7b70394",
)
FOCUSED_COUNTS: tuple[tuple[str, int], ...] = (
    ("push_queue_submit_async::tests::", 9),
    ("wsf_notification_async_queue_gateway::tests::", 5),
    ("wsf_notification_sql_recipients_port::tests::", 1),
    ("wsf_bulletin_notifications::tests::", 6),
    ("wsf_bulletin_cache::tests::", 8),
    ("persistence::wsf_bulletin_sql::tests::", 11),
)


def digest(path: Path) -> str:
    """Hash one exact source or installed reference artifact."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def parent() -> dict[str, object]:
    """Load the held actual notification runtime graph."""
    return runpy.run_path(str(RUNTIME), run_name="bulletin_gateway_parent")


def verify_pins() -> None:
    """Reject source drift before evaluating the inherited verification graph."""
    # incomplete pin sets cannot authorize compiler or oracle execution
    if len(PINNED_HASHES) != len(DIRECT_INPUTS):
        raise RuntimeError("bulletin gateway pins are not frozen")
    # each actual new owner and reference is checked before importing parent code
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed bulletin gateway input: {artifact}")
    parent()["verify_pins"]()


def harness_text(scratch: Path) -> str:
    """Add actual bulletin and queue-gateway owners to the inherited runtime graph."""
    base = parent()["harness_text"](scratch)
    legacy_contract = str(ROOT / "rust/src/contract/mod.rs")
    # mount the complete canonical contract root required by actual notification owners
    if base.count(legacy_contract) != 1:
        raise RuntimeError("unexpected bulletin contract root")
    base = base.replace(legacy_contract, str(CONTRACT_ROOT), 1)
    job_marker = "pub mod jobs {"
    reexports = "pub use crate::{"
    persistence_marker = "pub mod persistence {"
    # the inherited graph must expose these owning namespaces exactly once
    if any(
        base.count(marker) != 1
        for marker in (job_marker, reexports, persistence_marker)
    ):
        raise RuntimeError("unexpected bulletin gateway module graph")
    modules = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};'
        for module in HARNESS_JOBS
    ]
    source = base.replace(job_marker, "\n".join((*modules, job_marker)), 1)
    source = source.replace(reexports, f"{reexports}{', '.join(HARNESS_JOBS)}, ", 1)
    return source.replace(
        persistence_marker,
        f'{persistence_marker}\n#[path = r"{PERSISTENCE / f"{SQL_MODULE}.rs"}"] pub mod {SQL_MODULE};',
        1,
    )


def trace_map(output: str, marker: str = "") -> dict[str, str]:
    """Split only LF so literal ECMAScript Unicode line separators remain in JSON."""
    observations = {}
    # unlike splitlines, LF splitting preserves U+2028/U+2029 in model string fixtures
    for line in output.split("\n"):
        if marker:
            if marker not in line:
                continue
            line = line.split(marker, 1)[1]
        elif not line:
            continue
        label, _ = json.loads(line)
        if label in observations:
            raise RuntimeError(f"duplicate bulletin trace: {label}")
        observations[label] = line
    return observations


def check() -> None:
    """Compare actual source evidence and run affected held code in both profiles."""
    verify_pins()
    runtime = parent()
    launch = runtime["launch"]()
    short, _, categories = launch["parents"]()
    run = short["run"]
    rust = short["RUST"]
    node = short["NODE"]
    ruff = short["RUFF"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    # both actual source oracles remain deterministic and filesystem-read-only
    for oracle in (MODEL_ORACLE, SQL_ORACLE):
        run(node, "--check", oracle)
        run(node, categories["PRETTIER"], "--check", oracle)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        *(JOBS / f"{module}.rs" for module in NEW_JOBS),
        *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
        PERSISTENCE / f"{SQL_MODULE}.rs",
        PERSISTENCE / f"{SQL_MODULE}_tests.rs",
    )
    model_source = run(node, MODEL_ORACLE)
    sql_source = run(node, SQL_ORACLE)
    queue_source = run(node, runtime["QUEUE_ORACLE"])
    # preserve exact source observations before any Rust comparison
    if (
        model_source != run(node, MODEL_ORACLE)
        or sql_source != run(node, SQL_ORACLE)
        or queue_source != run(node, runtime["QUEUE_ORACLE"])
    ):
        raise RuntimeError("bulletin gateway source observations are not deterministic")
    model_expected = trace_map(model_source)
    sql_expected = trace_map(sql_source, "TRACE ")
    queue_expected = trace_map(queue_source)
    prior_bulletins = trace_map(run(node, launch["ORACLE"]))
    prior_bulletins = {
        label: prior_bulletins[label]
        for label in ("bulletin-notifications", "wait-time-classification")
    }
    if len(model_expected) != 4 or not sql_expected or len(queue_expected) != 4:
        raise RuntimeError("bulletin gateway source observations are incomplete")
    # the held model owns a constructor notification handoff, not queue I/O;
    # project the actual source's one detached query/push into that handoff
    label, values = json.loads(model_expected["bulletin-model-cache"])
    (
        created,
        updated,
        was_created,
        update_created,
        same_handle,
        before,
        after,
        keys,
        serialized,
    ) = values
    if before != ["query:service-alerts"] or after != ["query:service-alerts", "push"]:
        raise RuntimeError("source constructor notification custody changed")
    model_expected[label] = json.dumps(
        [
            label,
            {
                "created": created,
                "updated": updated,
                "wasCreated": was_created,
                "updateCreated": update_created,
                "sameHandle": same_handle,
                "creationHandoff": True,
                "preparedOriginal": [
                    created[3],
                    created[4],
                    created[5],
                    created[6],
                    created[2],
                    created[7],
                ],
                "keys": keys,
                "serialized": serialized,
            },
        ],
        separators=(",", ":"),
    )
    # all new and affected test owners require their exact reviewed counts
    if not FOCUSED_COUNTS or any(count <= 0 for _, count in FOCUSED_COUNTS):
        raise RuntimeError("bulletin gateway test counts are not frozen")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-bulletin-gateway-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(scratch), encoding="utf-8")
        dependencies = short["compile_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "bulletin.rmeta",
        )
        # compile and execute the same actual graph without debug-only behavior
        for profile in ("0", "3"):
            binary = scratch / f"bulletin-gateway-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            observed = {}
            # collect exact emitted source and runtime evidence from each focused suite
            for name, count in FOCUSED_COUNTS:
                result = run(binary, name, "--nocapture", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in result:
                    raise RuntimeError(result)
                traces = trace_map(result, "TRACE ")
                if observed.keys() & traces.keys():
                    raise RuntimeError("duplicate bulletin gateway trace across suites")
                observed.update(traces)
            # retain source comparisons across model, SQL and the existing queue core
            for expected in (
                model_expected,
                sql_expected,
                queue_expected,
                prior_bulletins,
            ):
                actual = {label: observed.get(label) for label in expected}
                # normalization compares exact decoded string values; JSON permits
                # escaping the literal Unicode separators emitted by the source oracle
                if expected is model_expected:
                    label = "bulletin-normalization"
                    if actual[label] is None or json.loads(actual[label]) != json.loads(
                        expected[label]
                    ):
                        raise RuntimeError(
                            "bulletin normalization source values changed"
                        )
                    actual[label] = expected[label]
                if actual != expected:
                    raise RuntimeError(
                        f"bulletin gateway trace mismatch:\n{actual}\n{expected}"
                    )
    print(
        f"WSF bulletin gateway: {len(model_expected) + len(sql_expected) + len(queue_expected) + len(prior_bulletins)} source observations and "
        f"{sum(count for _, count in FOCUSED_COUNTS)} focused Rust tests passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    # use the accepted no-network/read-only/volatile-output execution boundary
    command = parent()["launch"]()["parents"]()[2]["isolated_command"]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
