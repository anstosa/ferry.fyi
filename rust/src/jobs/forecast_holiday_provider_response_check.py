#!/usr/bin/env python3
"""Verify decoded Washington holiday normalization against actual TypeScript."""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
MODULE = JOBS / "forecast_holiday_provider_response.rs"
TESTS = JOBS / "forecast_holiday_provider_response_tests.rs"
FIXTURE = JOBS / "forecast_holiday_provider_response_node_fixture.cjs"
YEARS = JOBS / "forecast_holiday_years.rs"
CANDIDATES = JOBS / "forecast_historical_candidates.rs"
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
PINS = JOBS / "forecast_holiday_provider_response_pins.json"
PINS_SHA256 = "e20f97bd7657685b289b3f903cc6346898a7528c8e49f6299574f59df717f74c"
BEGIN = "forecast holiday provider response oracle begin\n"
END = "\nforecast holiday provider response oracle end"
TEST = "jobs::forecast_holiday_provider_response::tests::provider_response_differential"


def digest(path: Path) -> str:
    """return one exact SHA-256 identity"""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """reject changed source, fixture, tools or decoded dependencies"""
    if digest(PINS) != PINS_SHA256:
        raise RuntimeError("holiday provider response pin manifest changed")
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # check every reviewed compiler and oracle input
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        # reject the first unreviewed byte identity
        if digest(path) != expected_digest:
            raise RuntimeError(f"holiday provider response input changed: {name}")


def run(scratch: Path, *command: object) -> str:
    """run one command read-only without network and with tmpfs outputs"""
    arguments = [str(value) for value in command]
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/dev/shm",
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
        f"HOME={scratch}",
        "LC_ALL=C",
        f"PATH={RUST}:{NODE.parent}:/usr/bin:/bin",
        "NODE_DISABLE_COMPILE_CACHE=1",
        "PYTHONDONTWRITEBYTECODE=1",
        "RUST_BACKTRACE=0",
        f"TMPDIR={scratch}",
        "TZ=Asia/Kathmandu",
        *arguments,
    ]
    completed = subprocess.run(
        isolated,
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
        timeout=30,
    )
    # preserve complete diagnostics from the first isolated failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def write_harness(path: Path) -> None:
    """write one focused crate through real schedule and calendar types"""
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        f'#[path = r"{GENERATED}"] mod generated;\n'
        "pub mod contract { pub use super::generated::*; }\n"
        "pub mod jobs {\n"
        f'  #[path = r"{CANDIDATES}"] pub mod forecast_historical_candidates;\n'
        f'  #[path = r"{YEARS}"] pub mod forecast_holiday_years;\n'
        f'  #[path = r"{MODULE}"] pub mod forecast_holiday_provider_response;\n'
        "}\nfn main() {}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> str:
    """extract one uniquely marker-delimited Rust protocol"""
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"holiday provider response markers missing:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0].strip()


def passed_tests(output: str) -> int:
    """return one exact nonzero focused test count"""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing summary provides no evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"holiday provider response summary missing:\n{output}")
    return int(match.group(1))


def main() -> None:
    """run pinned source, lint, differential and focused tests"""
    verify_pins()
    with tempfile.TemporaryDirectory(
        prefix="forecast-holiday-provider-response-", dir="/dev/shm"
    ) as directory:
        scratch = Path(directory)
        crate = scratch / "provider.rs"
        binary = scratch / "provider-test"
        write_harness(crate)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(scratch, RUFF, "format", "--no-cache", "--check", __file__)
        run(scratch, RUST / "rustfmt", "--check", "--edition=2024", MODULE, TESTS)
        run(scratch, NODE, "--check", FIXTURE)
        run(
            scratch,
            NODE,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            FIXTURE,
        )
        expected = run(scratch, NODE, FIXTURE).strip()
        if len(expected.splitlines()) != 17:
            raise RuntimeError("holiday provider response fixture count changed")
        # lint both production and test ancestry before execution
        for flags in ((), ("--test",)):
            run(
                scratch,
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                binary,
            )
        counts = []
        # require byte-identical debug and optimized results
        for level in ("0", "3"):
            run(
                scratch,
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
            )
            output = run(scratch, binary, TEST, "--exact", "--nocapture")
            if extract_protocol(output) != expected:
                raise RuntimeError(
                    f"holiday provider response mismatch at opt-level={level}"
                )
            all_output = run(
                scratch,
                binary,
                "jobs::forecast_holiday_provider_response::tests::",
                "--test-threads=1",
            )
            counts.append(passed_tests(all_output))
        if counts != [3, 3]:
            raise RuntimeError(
                f"holiday provider response test count changed: {counts}"
            )
    verify_pins()
    print(
        "forecast holiday provider response: 17 actual TypeScript cases and "
        "3+3 Rust tests passed"
    )


if __name__ == "__main__":
    main()
