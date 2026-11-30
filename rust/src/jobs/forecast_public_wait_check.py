#!/usr/bin/env python3
"""Verify the public forecast wait race against the actual TypeScript source."""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
MODULE = JOBS / "forecast_public_wait.rs"
TESTS = JOBS / "forecast_public_wait_tests.rs"
FIXTURE = JOBS / "forecast_public_wait_node_fixture.cjs"
ORACLE_BEGIN = "forecast public wait oracle begin\n"
ORACLE_END = "\nforecast public wait oracle end"
ORACLE_TEST = "jobs::forecast_public_wait::tests::source_race_protocol"
SUITE = "jobs::forecast_public_wait::tests::"


def run(*command: object) -> str:
    """Run one bounded process and preserve its complete first diagnostic."""
    completed = subprocess.run(
        [str(value) for value in command],
        check=False,
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    # retries could hide a changed event order or compiler result
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(map(str, command))}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def write_harness(path: Path) -> None:
    """Compile only the owned wait primitive and its focused tests."""
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        "pub mod jobs {\n"
        f'    #[path = r"{MODULE}"] pub mod forecast_public_wait;\n'
        "}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> str:
    """Return exactly one marker-delimited event-order protocol."""
    # duplicate markers could hide an unfiltered or repeated oracle result
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"public wait oracle markers changed:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed_tests(output: str) -> int:
    """Read the exact nonzero focused test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an absent or empty summary is not executable evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"public wait test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape() -> None:
    """Reject runtimes, locks, worker cancellation, or polling-priority fallbacks."""
    text = MODULE.read_text(encoding="utf-8")
    forbidden = (
        "std::net",
        "std::process",
        "std::thread",
        "Arc<",
        "Mutex",
        "RwLock",
        "unsafe",
        "tokio",
        "spawn",
        "sleep",
    )
    # this owner-loop primitive may not acquire timer, executor, or worker custody
    for snippet in forbidden:
        if snippet in text:
            raise RuntimeError(f"public wait boundary widened: {snippet}")
    required = (
        "pub const PUBLIC_FORECAST_WAIT_MILLIS: u64 = 800;",
        "#[derive(Clone)]\npub struct PublicForecastSignal",
        "pub fn channel() -> (Self, PublicForecastNotifier)",
        "pub fn observe(&self) -> (PublicForecastWaiter, PublicForecastTimeout)",
        "impl PublicForecastNotifier {\n    /// Record worker completion",
        "type Output = PublicForecastWaitOutcome;",
        "pub fn report_elapsed(self)",
        "std::mem::take(&mut state.observers)",
        "observation.outcome.is_none()",
        "self.observation.borrow_mut().waker = None",
        "Rc::downgrade(&observation)",
    )
    # each anchor protects one explicit ownership or first-notification invariant
    for snippet in required:
        if snippet not in text:
            raise RuntimeError(f"public wait invariant changed: {snippet}")


def check() -> None:
    """Compare both Rust profiles with the extracted TypeScript promise race."""
    verify_source_shape()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--check", "--edition=2024", MODULE, TESTS)
    run(NODE, "--check", FIXTURE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected_protocol = extract_protocol(run(NODE, FIXTURE))
    with tempfile.TemporaryDirectory(
        prefix="forecast-public-wait-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "wait.rs"
        binary = crate.with_suffix("")
        write_harness(crate)
        # production and focused test compilation must both remain warning-free
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                binary,
            )
        # debug and optimized binaries must preserve the same event ordering
        for level in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
            )
            focused = run(binary, SUITE, "--test-threads=1")
            if passed_tests(focused) != 6:
                raise RuntimeError(f"public wait test count changed:\n{focused}")
            observed_protocol = extract_protocol(
                run(
                    binary,
                    ORACLE_TEST,
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                )
            )
            if observed_protocol != expected_protocol:
                raise RuntimeError(
                    "public wait differs from actual TypeScript Promise.race\n"
                    f"--- expected ---\n{expected_protocol}\n"
                    f"--- actual ---\n{observed_protocol}"
                )
    verify_source_shape()
    print(
        "forecast public wait: actual TypeScript race matched; "
        "6 debug + 6 optimized observer tests, Clippy/rustfmt/Ruff/Prettier passed"
    )


def main() -> None:
    """Enter the read-only no-network boundary before any checker helper runs."""
    command = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/dev/shm",
        "--tmpfs",
        "/tmp",
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
        f"PATH={RUST}:/usr/bin:/bin",
        "HOME=/nonexistent",
        "LC_ALL=C",
        "NODE_DISABLE_COMPILE_CACHE=1",
        "PYTHONDONTWRITEBYTECODE=1",
        "TMPDIR=/dev/shm",
        "TZ=UTC",
        "/usr/bin/python3",
        "-I",
        __file__,
        "--inside",
    ]
    subprocess.run(command, cwd=ROOT, check=True, env={"PATH": "/usr/bin:/bin"})


if __name__ == "__main__":
    # the outer process establishes isolation exactly once
    if sys.argv[1:] == ["--inside"]:
        check()
    else:
        main()
