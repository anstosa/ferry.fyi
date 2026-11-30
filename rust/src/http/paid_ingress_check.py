#!/usr/bin/env python3
"""Check paid ingress composition against the current TypeScript route order."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HTTP = ROOT / "rust/src/http"
SOURCE = HTTP / "paid_ingress.rs"
TESTS = HTTP / "paid_ingress_tests.rs"
ORACLE = HTTP / "paid_ingress_node_oracle.cjs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
EXPECTED = """earlier\t204\tearlier
address\t200\tparser,cors,wrapper,origin,minute,daily,handler
v1\t200\tparser,cors,wrapper,origin,minute,daily,handler
v2\t200\tparser,cors,wrapper,origin,minute,daily,handler
parser-error\t400\tparser,error
origin-denied\t403\tparser,cors,wrapper,origin
minute-limited\t429\tparser,cors,wrapper,origin,minute
daily-limited\t429\tparser,cors,wrapper,origin,minute,daily
options\t204\tparser,cors
unmatched\t404\tparser,cors,wrapper,origin,minute,not-found
unmatched-head\t404\tparser,cors,wrapper,origin,minute,not-found
unmatched-limited\t429\tparser,cors,wrapper,origin,minute
"""


def run(*command: object) -> str:
    """Run one bounded local checker command."""
    return subprocess.check_output(
        [str(value) for value in command],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


def check() -> None:
    """Verify exact source order and both Rust optimization profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    observed = run(NODE, ORACLE)
    if observed != EXPECTED:
        raise RuntimeError(f"unexpected TypeScript order oracle:\n{observed}")
    source = SOURCE.read_text()
    # require direct existing owners in their installed effect order
    needles = (
        "parser.decode(bytes)",
        "apply_api_origin_policy(ApiOriginRequest",
        ".admit_minute(route.limit_route()",
        ".admit_address_daily(trusted_partition",
        "serve_address_suggestion_json_route(runtime",
    )
    positions = [source.index(needle) for needle in needles]
    if positions != sorted(positions):
        raise RuntimeError("paid ingress source owners are out of order")
    if (
        "match_public_operation" not in source
        or "PaidIngressBody::Unselected" not in source
    ):
        raise RuntimeError(
            "paid ingress bypasses canonical matching or parser fallthrough"
        )
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-paid-ingress."
    ) as directory:
        scratch = Path(directory)
        # rebuild internal source crates per code-generation profile
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            if profile == "0":
                run(
                    RUST / "clippy-driver",
                    "--edition=2024",
                    "--test",
                    "-Dwarnings",
                    GRAPH,
                    *dependencies,
                    "--emit=metadata",
                    "-o",
                    scratch / "graph.rmeta",
                )
            binary = scratch / f"tests-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                GRAPH,
                *dependencies,
                "-o",
                binary,
            )
            output = run(binary, "http::paid_ingress::tests::", "--test-threads=1")
            if "test result: ok. 11 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "Paid ingress composition: 11 tests/profile and 12 TypeScript-checked order cases"
    )


if __name__ == "__main__":
    check()
