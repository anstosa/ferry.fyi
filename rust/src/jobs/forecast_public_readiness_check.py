#!/usr/bin/env python3
"""Verify public forecast readiness against the actual TypeScript source."""

from __future__ import annotations

import hashlib
import json
import runpy
import struct
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
CHECK_ENV = JOBS / "forecast_slot_pipeline_check.py"
PINS = JOBS / "forecast_public_readiness_pins.json"
ORACLE = JOBS / "forecast_public_readiness_node_fixture.cjs"
SOURCE = JOBS / "forecast_public_readiness.rs"
TESTS = JOBS / "forecast_public_readiness_tests.rs"
ISO = JOBS / "forecast_public_iso_syntax.rs"
NAMED = JOBS / "forecast_public_named_zone.rs"
PACIFIC_TZIF = Path("/usr/share/zoneinfo/America/Los_Angeles")


def verify_pins() -> None:
    """Check every held tool, source and calendar evidence identity."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # hash each selected input before dynamic loading and after validation
    for name, expected_digest in expected.items():
        with (ROOT / name).open("rb") as artifact:
            digest = hashlib.file_digest(artifact, "sha256").hexdigest()
        assert digest == expected_digest, f"public-readiness input changed: {name}"


def verify_source_shape() -> None:
    """Reject ambient timezone access and prove permissive date ingress."""
    source = SOURCE.read_text(encoding="utf-8")
    # no host timezone or date package may replace explicit reviewed evidence
    for forbidden in ("std::env", "chrono::", "time::", "unsafe"):
        assert forbidden not in source, f"ambient readiness path: {forbidden}"
    # check source wiring rather than deriving the semantics from test copy
    for required in (
        "pub fn is_public_forecast_ready",
        "pub fn needs_public_forecast_refresh",
        "pub fn is_public_service_date_future",
        "ReviewedPublicForecastNamedZones",
        "parse_public_forecast_iso(input)",
    ):
        assert required in source, f"missing readiness contract: {required}"
    controller = (ROOT / "server/controllers/api/schedule.ts").read_text(
        encoding="utf-8"
    )
    updater = (ROOT / "server/lib/wsf/updateSchedules.ts").read_text(encoding="utf-8")
    # route dates pass through unchanged and become the cached schedule date
    assert "const date = dateInput || toWsfDate();" in controller
    assert "getPublicSchedule({ arrivingId, date, departingId })" in controller
    assert "const data = {\n    date," in updater


def verify_pacific_offset_bounds() -> None:
    """Prove the far-date bound from every offset and the pinned continuation rule."""
    source = PACIFIC_TZIF.read_bytes()

    def block(header: int, time_width: int) -> tuple[int, set[int]]:
        """Read one frozen TZif block's complete offset-kind list and end address."""
        assert source[header : header + 5] == b"TZif2"
        ut, std, leaps, transitions, kinds, abbreviations = struct.unpack_from(
            ">6I", source, header + 20
        )
        entries = header + 44 + transitions * (time_width + 1)
        offsets = {
            struct.unpack_from(">i", source, entries + kind * 6)[0]
            for kind in range(kinds)
        }
        end = entries + kinds * 6 + abbreviations + leaps * (time_width + 4) + ut + std
        return end, offsets

    first_end, first_offsets = block(0, 4)
    second_end, second_offsets = block(first_end, 8)
    assert first_offsets | second_offsets == {-28_800, -28_378, -25_200}
    assert source[second_end:] == b"\nPST8PDT,M3.2.0,M11.1.0\n"  # -08 / -07


def write_crate(path: Path, generated: Path) -> None:
    """Compose the real generated contract, calendar authority and readiness module."""
    candidates = JOBS / "forecast_historical_candidates.rs"
    weight = JOBS / "forecast_historical_sample_weight.rs"
    schedule_read = JOBS / "forecast_schedule_read_prepare.rs"
    calendar = JOBS / "forecast_local_calendar.rs"
    pacific = ROOT / "rust/src/ssr/pacific_projection.rs"
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        "#![allow(dead_code)]\n"
        f'#[path = r"{pacific}"] pub mod pacific_projection;\n'
        "pub mod contract {\n"
        f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
        "    pub use generated_schedule::*;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{candidates}"] pub mod forecast_historical_candidates;\n'
        f'    #[path = r"{weight}"] pub mod forecast_historical_sample_weight;\n'
        "    pub mod forecast_schedule_coordinator {\n"
        "        #[derive(Clone, Copy, Debug)]\n"
        "        pub struct HeldForecastSlotClock {\n"
        "            pub time_milliseconds: f64,\n"
        "            pub hour_seconds: f64,\n"
        "            pub local_hour: f64,\n"
        "            pub local_minute: f64,\n"
        "        }\n"
        "    }\n"
        f'    #[path = r"{schedule_read}"] pub mod forecast_schedule_read_prepare;\n'
        f'    #[path = r"{calendar}"] pub mod forecast_local_calendar;\n'
        f'    #[path = r"{ISO}"] pub mod forecast_public_iso_syntax;\n'
        f'    #[path = r"{NAMED}"] pub mod forecast_public_named_zone;\n'
        "    pub mod forecast_exact_async_custody {\n"
        "        use crate::contract::Schedule;\n"
        "        pub struct ExactForecastLiveSchedule {\n"
        "            pub schedule: Schedule,\n"
        "            pub forecast_source_updated_at: Option<Option<f64>>,\n"
        "        }\n"
        "    }\n"
        f'    #[path = r"{SOURCE}"] pub mod forecast_public_readiness;\n'
        "}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def protocol(output: str) -> str:
    """Extract one exact marker-delimited readiness protocol."""
    begin = "forecast public readiness oracle begin\n"
    end = "forecast public readiness oracle end"
    assert output.count(begin) == output.count(end) == 1, output
    return output.split(begin, 1)[1].split(end, 1)[0]


def check() -> None:
    """Compile both profiles and compare supported source behavior byte exactly."""
    verify_pins()
    verify_source_shape()
    verify_pacific_offset_bounds()
    config = runpy.run_path(str(CHECK_ENV))
    run = config["run"]
    rust, node = config["RUST"], config["NODE"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--check", "--no-cache", __file__)
    run(rust / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS, ISO, NAMED)
    run(node, "--check", ORACLE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    expected = protocol(run(node, ORACLE))
    assert len(expected.splitlines()) == 86
    with tempfile.TemporaryDirectory(
        prefix="forecast-public-readiness-", dir="/dev/shm"
    ) as folder:
        crate = Path(folder) / "forecast_public_readiness.rs"
        binary = crate.with_suffix("")
        write_crate(crate, config["GENERATED"])
        # lint both production-shaped and test-enabled compilation units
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
        # compare extracted TypeScript with debug and optimized Rust execution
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
                "jobs::forecast_public_",
                "--nocapture",
                "--test-threads=1",
            )
            assert "14 passed; 0 failed" in result, result
            actual = protocol(result)
            assert actual == expected, f"Rust:\n{actual}\nTypeScript:\n{expected}"
    verify_pins()
    print(
        "public forecast readiness: 86 byte-exact TypeScript cases, named-zone authority and Pacific TZif continuation; 14 tests and lint passed in debug and optimized checks"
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
