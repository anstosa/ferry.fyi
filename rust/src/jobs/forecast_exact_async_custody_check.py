#!/usr/bin/env python3
"""Verify exact detached forecast completion against the original TypeScript."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
CHECK_ENV = JOBS / "forecast_slot_pipeline_check.py"
PINS = JOBS / "forecast_exact_async_custody_pins.json"
ORACLE = JOBS / "forecast_exact_async_custody_node_fixture.cjs"
MODULES = (
    "forecast_estimate_async_custody",
    "forecast_estimate_refresh",
    "forecast_exact_async_custody",
    "forecast_exact_cache_identity",
    "forecast_live_crossing",
    "forecast_snapshot_merge",
    "forecast_worker_input",
)


def verify_pins() -> None:
    """Check exact tool, original source and integrated module identities."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # hash each selected input before dynamic loading and again after validation
    for name, expected_digest in expected.items():
        with (ROOT / name).open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        assert digest == expected_digest, f"detached-custody input changed: {name}"


def write_crate(path: Path, generated: Path) -> None:
    """Place the real generated contracts and job ancestry in bounded scratch."""
    modules = "\n".join(
        f'#[path = "{JOBS / (name + ".rs")}"] pub mod {name};' for name in MODULES
    )
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        f'#[path = "{generated}"] mod generated;\n'
        "pub mod contract { pub use super::generated::*; }\n"
        f"pub mod jobs {{ {modules} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Compile ordinary and test ancestry; compare real held completion in both profiles."""
    verify_pins()
    config = runpy.run_path(str(CHECK_ENV))
    run = config["run"]
    rust, node = config["RUST"], config["NODE"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--check", "--no-cache", __file__)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        JOBS / "forecast_exact_async_custody.rs",
        JOBS / "forecast_exact_async_custody_tests.rs",
    )
    run(node, "--check", ORACLE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    expected = run(node, ORACLE)
    assert len(expected.splitlines()) == 9
    with tempfile.TemporaryDirectory(
        prefix="exact-forecast-custody-", dir="/dev/shm"
    ) as folder:
        crate = Path(folder) / "forecast_exact_custody.rs"
        binary = crate.with_suffix("")
        write_crate(crate, config["GENERATED"])
        # lint the real production-shaped contracts as well as test integration
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                binary,
            )
        # compare exact numerical and custody outcomes in debug and optimized code
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
            )
            result = run(
                binary,
                "jobs::forecast_exact_async_custody::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "4 passed; 0 failed" in result, result
            begin, end = (
                "forecast exact custody oracle begin\n",
                "forecast exact custody oracle end",
            )
            assert result.count(begin) == result.count(end) == 1, result
            actual = result.split(begin, 1)[1].split(end, 1)[0]
            assert actual == expected, f"Rust:\n{actual}\nTypeScript:\n{expected}"
    verify_pins()
    print(
        "exact forecast worker completion: 9 byte-exact original TypeScript cases; 4 debug and 4 optimized Rust tests, actual ancestry and lint passed"
    )


if __name__ == "__main__":
    # the comparison always enters a scrubbed, read-only and networkless subprocess
    verify_pins()
    isolation = runpy.run_path(str(CHECK_ENV))["ISOLATION"]
    subprocess.run(
        [
            *isolation,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
