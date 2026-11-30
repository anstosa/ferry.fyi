#!/usr/bin/python3
"""Check operational forecast factors against extracted TypeScript functions."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
MODULE = JOBS / "forecast_operational_factors.rs"
TESTS = JOBS / "forecast_operational_factors_tests.rs"
FIXTURE = JOBS / "forecast_operational_factors_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
NUMBER_TEXT = ROOT / "rust/spikes/js_number_text.rs"
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ACTUAL_SOURCES = {
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "shared/lib/tidalCancellationRisk.ts": "b1c51a025c13a145d5d073ebcbd743ca21212c33288013ecba26eabb5a05a7e1",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    NUMBER_TEXT: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    FIXTURE: "8a3a4f9dc3b545922bfb5537399f6c2cea3c4bc10790e73afd80533cedfc6609",
}
ENVIRONMENT = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
ORACLE_BEGIN = "forecast operational factors oracle begin"
ORACLE_END = "forecast operational factors oracle end"


# hash one executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    """Return one exact SHA-256 validation identity."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command under the scrubbed local environment
def run(
    command: list[str],
    *,
    capture: bool = False,
    environment: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    """Execute one checker command and retain diagnostics on failure."""
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment or ENVIRONMENT,
        text=True,
        capture_output=capture,
        check=True,
    )


# write one production-shaped generated-contract ancestry on tmpfs
def write_harness(path: pathlib.Path) -> None:
    """Create a focused crate root without mounting the new module."""
    path.write_text(
        "#![allow(dead_code)]\n"
        "#![forbid(unsafe_code)]\n"
        f'#[path = r"{GENERATED}"]\n'
        "mod generated_schedule;\n"
        "mod contract { pub use crate::generated_schedule::*; }\n"
        "mod jobs {\n"
        f'#[path = r"{MODULE.with_name("forecast_live_crossing.rs")}"] pub mod forecast_live_crossing;\n'
        f'#[path = r"{MODULE}"]\n'
        "pub mod forecast_operational_factors;\n"
        "}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


# extract the marker-delimited Rust differential protocol
def extract_protocol(output: str) -> str:
    """Return exact oracle bytes or fail on missing custody markers."""
    # missing markers indicate a filtered or drifted harness
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise SystemExit("forecast operational-factor Rust oracle markers missing")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


# reject approximate numeric formatting or reordered factor phases
def verify_source_shape() -> None:
    """Require source ordering and unrestricted exact JavaScript number copy."""
    module_text = MODULE.read_text(encoding="utf-8")
    forbidden = (
        ".round()",
        'format!("{:',
        "std::net",
        "std::process",
        "tokio",
        "unsafe",
        "admit_finite",
        "NonFinite",
        "RoundedTextOutOfRange",
        "ToFixedOutOfRange",
    )
    # reject the first approximate formatter or runtime escape
    for snippet in forbidden:
        # every forbidden primitive changes this held pure slice
        if snippet in module_text:
            raise SystemExit(f"unexpected operational-factor primitive: {snippet}")
    required = (
        "ForecastFactorImpact",
        "SlotTide",
        "SlotWeather",
        '#[path = "../../spikes/js_number_text.rs"]',
        "pub use js_number_text::Error as OperationalForecastNumberTextError",
        "NumberText(OperationalForecastNumberTextError)",
        "js_number_text::number_to_string(value)?",
        "if !value.is_finite() || value.abs() >= TO_FIXED_DECIMAL_LIMIT",
        "value != 0.0 && !value.is_nan()",
        "if left.is_nan() || right.is_nan()",
        "fn javascript_math_round",
        "fn javascript_to_fixed",
        "fn round_binary_fraction",
        "if tide_level_m >= VERY_LOW_TIDE_M",
        'title: "Sailing Cancelled".to_owned()',
    )
    # require generated contracts and unrestricted JavaScript number authority
    for snippet in required:
        # missing structure weakens parity or admits silent approximation
        if snippet not in module_text:
            raise SystemExit(f"missing operational-factor contract: {snippet}")
    ordered = (
        "let mut factors = input.historical_factors",
        "// live source classification",
        "let weather_delta =",
        "let tidal_cancellation_risk =",
        "// a disrupted nonzero slot delay",
        "// positive carry is explained",
    )
    positions = [module_text.index(snippet) for snippet in ordered]
    # factor append order is externally visible forecast copy
    if positions != sorted(positions):
        raise SystemExit("operational-factor append order changed")
    risk_order = (
        "if !is_tide_sensitive_route",
        "let tide_level_m = get_slot_lowest_tide_level",
        "if is_confirmed_tidal_cancellation",
        "if is_cancelled",
        "if slot.has_passed",
        "if tide_level_m >= VERY_LOW_TIDE_M",
    )
    # select the standalone past guard rather than the earlier cancellation tense branch
    risk_positions = [
        module_text.rindex(snippet)
        if snippet == "if slot.has_passed"
        else module_text.index(snippet)
        for snippet in risk_order
    ]
    # cancellation objects must precede past and threshold guards
    if risk_positions != sorted(risk_positions):
        raise SystemExit("tidal cancellation result ordering changed")


# refuse silently changed tools, source authority, or generated types
for path, expected in (*TOOLS.items(), *ACTUAL_SOURCES.items()):
    # every executable and extracted source participates in the proof
    if digest(path) != expected:
        raise SystemExit(f"unexpected pinned bytes: {path}")

verify_source_shape()
with tempfile.TemporaryDirectory(
    prefix="ferry-forecast-operational-factors.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    harness = temp / "root.rs"
    write_harness(harness)
    run([str(RUFF), "format", "--check", "--no-cache", str(CHECKER)])
    run([str(RUFF), "check", "--no-cache", str(CHECKER)])
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(MODULE),
            str(TESTS),
        ]
    )
    run([str(NODE), "--check", str(FIXTURE)])
    # lint both ordinary and test roots through the generated contract ancestry
    for arguments, output in (
        (("--crate-type", "bin"), "ordinary.rmeta"),
        (("--test",), "tests.rmeta"),
    ):
        run(
            [
                str(RUST / "clippy-driver"),
                "--edition",
                "2024",
                *arguments,
                "-D",
                "warnings",
                "--emit",
                "metadata",
                str(harness),
                "-o",
                str(temp / output),
            ]
        )
    binaries = []
    # compile identical focused tests in debug and optimized profiles
    for name, optimization in (("debug", []), ("optimized", ["-O"])):
        binary = temp / f"tests-{name}"
        run(
            [
                str(RUST / "rustc"),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                *optimization,
                str(harness),
                "-o",
                str(binary),
            ]
        )
        binaries.append(binary)
    isolate = [
        "/usr/bin/timeout",
        "15s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        "/usr/bin/unshare",
        "--user",
        "--map-current-user",
        "--net",
        "--pid",
        "--fork",
    ]
    # require five operational tests plus six accepted number-text tests
    for binary in binaries:
        result = run([*isolate, str(binary)], capture=True)
        # an exact count rejects filtered or partially compiled tests
        if "11 passed; 0 failed" not in result.stdout:
            raise SystemExit("operational-factor Rust test count changed")
    fixture_sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        str(BWRAP),
        "--unshare-user",
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--size",
        "1048576",
        "--tmpfs",
        "/",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--ro-bind",
        str(NODE),
        str(NODE),
        "--ro-bind",
        str(ROOT),
        str(ROOT),
        "--chdir",
        str(ROOT),
        "--setenv",
        "HOME",
        "/nonexistent",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--",
        str(NODE),
        str(FIXTURE),
        "--emit",
    ]
    node_protocol = run(fixture_sandbox, capture=True).stdout.strip()
    rust_environment = ENVIRONMENT | {"FORECAST_OPERATIONAL_FACTORS_EMIT_ORACLE": "1"}
    rust_protocols = []
    # both compiler modes must emit the same exact actual-source protocol
    for binary in binaries:
        result = run(
            [
                *isolate,
                str(binary),
                "jobs::forecast_operational_factors::tests::closed_vectors_match_actual_typescript",
                "--exact",
                "--nocapture",
            ],
            capture=True,
            environment=rust_environment,
        )
        rust_protocols.append(extract_protocol(result.stdout))
    # twelve cases include exceptional, large, and ordinary number domains
    if len(node_protocol.splitlines()) != 12:
        raise SystemExit("operational-factor TypeScript case count changed")
    if any(protocol != node_protocol for protocol in rust_protocols):
        raise SystemExit("operational factors diverged from extracted TypeScript")

print(
    "forecast operational factors: 12 extracted TypeScript differential cases and "
    "11 debug + 11 optimized Rust tests passed"
)
# report every frozen artifact without changing durable runtime state
for source in (MODULE, TESTS, FIXTURE, CHECKER):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
