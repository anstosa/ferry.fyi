#!/usr/bin/python3
"""Check exact forecast slot mode, carry, and publication ordering."""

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
MODULE = JOBS / "forecast_schedule_slot_mode.rs"
TESTS = JOBS / "forecast_schedule_slot_mode_tests.rs"
FIXTURE = JOBS / "forecast_schedule_slot_mode_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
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
    FIXTURE: "12a00c344a4b940d9ade39d2b8bb1905a0341b739746083d24902c31dfbc73c1",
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


# hash one pinned executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    """Return the SHA-256 digest of one validation input."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic local command
def run(
    command: list[str],
    *,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    """Run one command in the scrubbed checker environment."""
    return subprocess.run(
        command,
        cwd=ROOT,
        env=ENVIRONMENT,
        text=True,
        capture_output=capture,
        check=True,
    )


# reject source drift that could mask carry or publication ordering
def verify_source_shape() -> None:
    """Require the move-only state machine and its exact phase ordering."""
    module_text = MODULE.read_text(encoding="utf-8")
    forbidden = (
        ".clone(",
        "Estimate: Clone",
        "unreachable!",
        ".unwrap_or(",
        ".unwrap_or_else(",
        "tokio",
        "unsafe",
    )
    # reject the first invented clone, fallback, or runtime boundary
    for snippet in forbidden:
        # every forbidden primitive changes the bounded held-state design
        if snippet in module_text:
            raise SystemExit(f"unexpected forecast slot-mode primitive: {snippet}")
    state_body = module_text.split("pub struct ForecastScheduleSlotModeState", 1)[
        1
    ].split("}\n", 1)[0]
    # per-slot estimates remain caller-owned rather than shared carry state
    if "estimate" in state_body:
        raise SystemExit("forecast slot-mode state retained a per-slot estimate")
    required = (
        "SkippedMissingBaseline",
        "Published {",
        "Cancellation: FnOnce() -> Option<Label>",
        "cancelled_run_labels: &'a [Label]",
        "rollover_demand: &'a Rollover",
        "slot: &'a Slot",
        ".ok_or(ForecastScheduleSlotModeError::CandidateMissing)?",
    )
    # require every typed skip, publication, and immutable-capture boundary
    for snippet in required:
        # missing structure would weaken the executable ordering proof
        if snippet not in module_text:
            raise SystemExit(f"missing forecast slot-mode contract: {snippet}")
    ordered = (
        "let baseline_result = baseline",
        "state.baseline_rollover_demand = next_baseline_rollover;",
        "let enabled_selection = match mode",
        "ForecastScheduleDemandShockMode::Off =>",
        "let candidate_result = candidate",
        ".record_candidate(&candidate_result)",
        "state.candidate_rollover_demand = next_candidate_rollover;",
    )
    positions = [module_text.index(snippet) for snippet in ordered]
    # source order is part of the partial-mutation contract
    if positions != sorted(positions):
        raise SystemExit("forecast slot-mode phase order changed")
    publish_body = module_text.split("fn publish_slot", 1)[1]
    # label formatting and mutation remain lazy until final publication
    if publish_body.count("cancelled_label()") != 1:
        raise SystemExit("cancelled label is not invoked exactly once at publication")


# refuse silently changed tools or extracted TypeScript authority
for path, expected in (*TOOLS.items(), *ACTUAL_SOURCES.items()):
    # every executable and source participates in the frozen proof
    if digest(path) != expected:
        raise SystemExit(f"unexpected pinned bytes: {path}")

verify_source_shape()
with tempfile.TemporaryDirectory(
    prefix="ferry-forecast-schedule-slot-mode.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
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
    # lint the ordinary library and test-only root independently
    for arguments, source, output in (
        (("--crate-type", "lib"), MODULE, "ordinary.rmeta"),
        (("--test",), TESTS, "tests.rmeta"),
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
                str(source),
                "-o",
                str(temp / output),
            ]
        )
    binaries = []
    # compile the same focused tests in debug and optimized profiles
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
                str(TESTS),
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
    # require all five focused Rust tests in both compiler profiles
    for binary in binaries:
        result = run([*isolate, str(binary)], capture=True)
        # an exact count prevents a filtered or partially compiled suite
        if "5 passed; 0 failed" not in result.stdout:
            raise SystemExit("forecast slot-mode Rust test count changed")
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
    ]
    fixture_result = run(fixture_sandbox, capture=True)
    # bind the runnable proof to all five extracted original-source cases
    if fixture_result.stdout.strip() != (
        "actual scheduled forecast slot mode: 5 cases passed"
    ):
        raise SystemExit("forecast slot-mode TypeScript fixture output changed")

print(
    "forecast schedule slot mode: 5 extracted TypeScript cases and "
    "5 debug + 5 optimized Rust tests passed"
)
# report every frozen owned artifact without changing runtime state
for source in (MODULE, TESTS, FIXTURE, CHECKER):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
