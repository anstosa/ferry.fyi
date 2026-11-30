#!/usr/bin/env python3
"""Check paid limiter source parity and its actual unified Rust owner offline."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST_SOURCE = ROOT / "rust/src"
GRAPH = RUST_SOURCE / "supporter_source_library.rs"
GRAPH_CHECK = RUST_SOURCE / "supporter_source_library_check.py"
HTTP_POLICY = ROOT / "server/lib/httpApiPolicy.ts"
SAILING_CONTROLLER = ROOT / "server/controllers/api/sailingRecommendations.ts"
ADDRESS_CONTROLLER = ROOT / "server/controllers/api/addressSuggestions.ts"
SAILING_SERVICE = ROOT / "server/services/public/sailingRecommendations.ts"


def require(source: Path, fragment: str) -> None:
    """Reject a changed TypeScript policy instead of silently accepting stale Rust limits."""
    # fail closed when the installed source no longer contains the reviewed policy
    if fragment not in source.read_text():
        raise RuntimeError(f"missing source policy in {source}: {fragment}")


def verify_typescript_policy() -> None:
    """Pin the installed minute, daily, and independent process limiter configuration."""
    require(
        HTTP_POLICY,
        '"paid-provider": {\n    limitEnv: "API_PAID_PROVIDER_LIMIT",\n    limit: 15,\n    windowMs: 60_000,',
    )
    require(
        SAILING_CONTROLLER,
        'identifier: "sailing-recommendations-daily",\n    legacyHeaders: false,\n    limit: 200,\n    standardHeaders: "draft-8",\n    windowMs: 24 * 60 * 60 * 1000,',
    )
    require(SAILING_CONTROLLER, 'router.post(\n    ["/", "/v2"],\n    dailyLimiter,')
    require(
        ADDRESS_CONTROLLER,
        'identifier: "address-suggestions-daily",\n        legacyHeaders: false,\n        limit: 200,\n        standardHeaders: "draft-8",\n        windowMs: 24 * 60 * 60 * 1000,',
    )
    require(
        SAILING_SERVICE, "const defaultAdmitCall = createRecommendationCallLimiter();"
    )
    require(
        ADDRESS_CONTROLLER,
        "const defaultAdmitCall = createRecommendationCallLimiter();",
    )


def run(helper: dict[str, object], *command: object) -> str:
    """Run through the unified check environment while retaining failed diagnostics."""
    # preserve the shared runner environment while making its captured output actionable
    try:
        return helper["run"](*command)
    except subprocess.CalledProcessError as error:
        # surface the compiler diagnostic that the shared helper captured
        raise RuntimeError(error.output) from error


def mounted_graph(scratch: Path) -> Path:
    """Create an ephemeral source-tree view with the new owner mounted exactly once."""
    source = GRAPH.read_text()
    declaration = "    pub mod paid_rate_limits;\n"
    # inject only until the root-owned canonical graph mount lands
    if declaration not in source:
        anchor = "    pub mod rate_limit;\n"
        # refuse to guess which module boundary owns rate limiting
        if source.count(anchor) != 1:
            raise RuntimeError("ambiguous rate-limit graph mount")
        source = source.replace(anchor, anchor + declaration)
    graph_root = scratch / "source"
    graph_root.mkdir()
    # preserve every original relative module and include path without copying source bytes
    for entry in RUST_SOURCE.iterdir():
        # replace only the graph root whose module list may need temporary injection
        if entry != GRAPH:
            (graph_root / entry.name).symlink_to(entry)
    mounted = graph_root / GRAPH.name
    mounted.write_text(source)
    return mounted


def check() -> None:
    """Compile, lint, and run only the paid limiter tests in both code-generation profiles."""
    verify_typescript_policy()
    helper = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-paid-rate-limits-"
    ) as directory:
        scratch = Path(directory)
        source = mounted_graph(scratch)
        for profile in ("0", "3"):
            # rebuild the already audited internal source crates for the selected profile
            dependencies = helper["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            binary = scratch / f"tests-{profile}"
            common = (
                "--crate-name=ferry_paid_rate_limits_check",
                "--edition=2024",
                "-Dwarnings",
                "--test",
                source,
                *dependencies,
                "-C",
                f"opt-level={profile}",
            )
            # strict Clippy covers the actual unified type relationships once
            if profile == "0":
                run(
                    helper,
                    helper["RUST"] / "clippy-driver",
                    *common,
                    "--emit=metadata",
                    "-o",
                    scratch / "graph.rmeta",
                )
            run(helper, helper["RUST"] / "rustc", *common, "-o", binary)
            result = run(
                helper,
                binary,
                "http::paid_rate_limits::tests::",
                "--test-threads=1",
            )
            # accept only the complete focused test module
            if "7 passed; 0 failed" not in result:
                raise RuntimeError(result)
            print(f"Paid rate-limit owner opt-level={profile}: 7 tests passed")


# execute only explicit checker invocation, never module inspection
if __name__ == "__main__":
    check()
