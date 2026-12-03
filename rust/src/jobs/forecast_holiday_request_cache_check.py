#!/usr/bin/env python3
"""Verify source-equivalent holiday request cache and in-flight custody."""

from __future__ import annotations

import hashlib
import json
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
PINS = JOBS / "forecast_holiday_request_cache_pins.json"
PINS_SHA256 = "1b20919750464f86ec93e0ad50c3f1a095d8ff1afb641296db0d50b0cfc5b79f"
MODULE = JOBS / "forecast_holiday_request_cache.rs"
TESTS = JOBS / "forecast_holiday_request_cache_tests.rs"
FIXTURE = JOBS / "forecast_holiday_request_cache_node_fixture.cjs"
YEARS = JOBS / "forecast_holiday_years.rs"
CANDIDATES = JOBS / "forecast_historical_candidates.rs"
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
ORACLE_BEGIN = "forecast holiday request cache oracle begin\n"
ORACLE_END = "\nforecast holiday request cache oracle end"
ORACLE_TEST = "jobs::forecast_holiday_request_cache::tests::source_cache_protocol"
SUITE = "jobs::forecast_holiday_request_cache::tests::"


def digest(path: Path) -> str:
    """Hash one complete exact checker input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject source, test, tool, or actual TypeScript drift."""
    if digest(PINS) != PINS_SHA256:
        raise RuntimeError("forecast holiday request cache pins changed")
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # every used input must retain its reviewed byte identity
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        # the first mismatch invalidates both compiler profiles
        if digest(path) != expected_digest:
            raise RuntimeError(f"unrecognized holiday cache input: {name}")


def run(*command: object) -> str:
    """Run one process after the read-only networkless boundary is active."""
    completed = subprocess.run(
        [str(value) for value in command],
        check=False,
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    # preserve the first complete diagnostic rather than retrying a changed command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(map(str, command))}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def write_harness(path: Path) -> None:
    """Compose only the actual checked date, year, and cache sources."""
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        "pub mod contract {\n"
        f'    #[path = r"{GENERATED}"] pub mod generated_schedule;\n'
        "    pub use generated_schedule::*;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{CANDIDATES}"] pub mod forecast_historical_candidates;\n'
        f'    #[path = r"{YEARS}"] pub mod forecast_holiday_years;\n'
        f'    #[path = r"{MODULE}"] pub mod forecast_holiday_request_cache;\n'
        "}\n"
        "pub use jobs::forecast_historical_candidates;\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> str:
    """Return the single marker-delimited cache lifecycle protocol."""
    # duplicated markers could hide an unfiltered or repeated oracle test
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"holiday cache oracle markers changed:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed_tests(output: str) -> int:
    """Read the exact nonzero focused test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an absent or empty summary is not test evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"holiday cache test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape() -> None:
    """Reject effect ownership, locks, or an unshared settlement fallback."""
    text = MODULE.read_text(encoding="utf-8")
    forbidden = (
        "std::net",
        "std::process",
        "std::thread",
        "Mutex",
        "RwLock",
        "unsafe",
        "tokio",
        "reqwest",
        "fetch",
    )
    # the cache owns no executor, network, process, or blocking synchronization
    for snippet in forbidden:
        if snippet in text:
            raise RuntimeError(f"holiday cache widened its boundary: {snippet}")
    required = (
        "Arc<OnceLock<BTreeSet<ForecastLocalDate>>>",
        "ForecastHolidayCacheState::Pending(start())",
        "Arc::ptr_eq(&self.identity, &ticket.cache_identity)",
        "entry.state = ForecastHolidayCacheState::Cached",
        "self.entries.remove(&ticket.year)",
        "DuplicateSettlement",
        "StaleTicket",
        "ForeignCache",
    )
    # each anchor protects one explicit custody or failure-state invariant
    for snippet in required:
        if snippet not in text:
            raise RuntimeError(f"holiday cache invariant changed: {snippet}")


def check() -> None:
    """Compare actual TypeScript lifecycle and both Rust compiler profiles."""
    verify_pins()
    verify_source_shape()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--check", "--edition=2024", MODULE, TESTS)
    run(NODE, "--check", FIXTURE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected = run(NODE, FIXTURE)
    expected_protocol = extract_protocol(expected)
    with tempfile.TemporaryDirectory(
        prefix="forecast-holiday-cache-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "cache.rs"
        binary = crate.with_suffix("")
        write_harness(crate)
        # lint both production and focused test compilation independently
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
        # debug and optimized builds must produce the same source lifecycle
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
            if passed_tests(focused) != 5:
                raise RuntimeError(f"holiday cache test count changed:\n{focused}")
            observed = run(
                binary,
                ORACLE_TEST,
                "--exact",
                "--nocapture",
                "--test-threads=1",
            )
            if extract_protocol(observed) != expected_protocol:
                raise RuntimeError(
                    "holiday request cache differs from actual TypeScript\n"
                    f"--- expected ---\n{expected_protocol}\n"
                    f"--- actual ---\n{extract_protocol(observed)}"
                )
    verify_pins()
    print(
        "forecast holiday request cache: actual TypeScript lifecycle matched; "
        "5 debug + 5 optimized custody/cache tests, Clippy/rustfmt/Ruff/Prettier passed"
    )


def main() -> None:
    """Enter the read-only, no-network runtime before running any checker helper."""
    verify_pins()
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
    verify_pins()


if __name__ == "__main__":
    if sys.argv[1:] == ["--inside"]:
        check()
    else:
        main()
