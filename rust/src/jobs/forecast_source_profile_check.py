#!/usr/bin/env python3
"""Compare the composed Rust forecast profile with actual TypeScript and Luxon."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
PIPELINE = JOBS / "forecast_slot_pipeline_check.py"
BRIDGE = JOBS / "forecast_schedule_held_slot_check.py"
COORDINATOR = JOBS / "forecast_schedule_coordinator_check.py"
FIXTURE = JOBS / "forecast_source_profile_node_fixture.cjs"
PARITY = "jobs::forecast_source_profile::tests::forecast_source_profile_differential"
BEGIN = "forecast source profile oracle begin\n"
END = "\nforecast source profile oracle end"
PINS = {
    JOBS
    / "forecast_schedule_coordinator_pins.json": "6a84f7d4d79faa620a6bd22c07e34159c73b36618443e1078ee4cc36dbab1a56",
    PIPELINE: "80f3724f4b3d38f08dbb43d48670f89732ce96c7273a59b1ab9ce1d1aa353f30",
    BRIDGE: "22d13727b03cf1387163dfa7ed5dbc9640fb8878e044369cd32139f1068adc3e",
    COORDINATOR: "f0878f59ba769d9b2879c00238a7f80f3a7d8dabadf20bae4db0ca3680f2a667",
    ROOT
    / "rust/src/ssr/pacific_projection.rs": "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    ROOT
    / "rust/src/ssr/refresh_window_transitions.rs": "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    JOBS
    / "forecast_local_calendar.rs": "bcee748606af0d5056113d7133b8bebd06d09f431995d46195e67b1bb0afd026",
    JOBS
    / "forecast_local_calendar_tests.rs": "cd0e136c6eb225197678758d736e327fe22717740ac90203004fc415f7dec57b",
    JOBS
    / "forecast_source_demand_calendar.rs": "de3b855a13204d865e86c39d80e7cb67dbbfefab8a2d36a9e51277526b385f43",
    JOBS
    / "forecast_source_demand_calendar_tests.rs": "806fdedb6963abf9a770823dbc383fbf1a56c5bd382432b2ad3d51a382135158",
    JOBS
    / "forecast_source_holiday_profile.rs": "a7268e5aecfc391dfeee1858fdb03888e731bef97bd81080269c51cbc79d00c0",
    JOBS
    / "forecast_source_holiday_profile_tests.rs": "9988259c773820206550dff7867913a31a3914f7eb8059fdcd9d49d4511f6f54",
    ROOT
    / "server/lib/demandCalendar.ts": "a94c36a7901cfb3852326b4123a0671d4acc10a2dde94fac76cfff9c649316ec",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    JOBS
    / "forecast_source_profile.rs": "d643f7a2620c61e7efe8d2fa6ce0c7c397c8258d19e754179a71e93ce3c1e32c",
    JOBS
    / "forecast_source_profile_tests.rs": "d5f53fd7a03bd054f416a8c33010646c537c62e3d30914dad0e5292f707221ed",
    FIXTURE: "c31fa882df877152bf50c1e395aeffa0c78cd10464c427899002d59e39df729b",
}


def verify_pins() -> None:
    """Verify exact selected sources and existing transitive tool identities."""
    # verify the inherited manifest itself before referencing its entries
    for path, expected in PINS.items():
        with path.open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path
    ancestry = json.loads(
        (JOBS / "forecast_schedule_coordinator_pins.json").read_text(encoding="utf-8")
    )
    # compare the same source and tools on both sides of isolated execution
    for name, expected in ancestry.items():
        with (ROOT / name).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, name


def check() -> None:
    """Compile the actual source graph, then compare all profile fields and labels."""
    pipeline = runpy.run_path(str(PIPELINE))
    bridge = runpy.run_path(str(BRIDGE))
    coordinator = runpy.run_path(str(COORDINATOR))
    run = pipeline["run"]
    rust = pipeline["RUST"]
    node = pipeline["NODE"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(
        rust / "rustfmt",
        "--check",
        "--edition=2024",
        JOBS / "forecast_source_profile.rs",
    )
    run(node, "--check", FIXTURE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected = run(node, FIXTURE).splitlines()
    assert len(expected) == len({line.split(";", 1)[0] for line in expected}) == 7
    modules = (
        *pipeline["MODULES"],
        *bridge["ADDED_MODULES"],
        *coordinator["MODULES"],
        "forecast_local_calendar",
        "forecast_source_demand_calendar",
        "forecast_source_holiday_profile",
        "forecast_source_profile",
    )
    with tempfile.TemporaryDirectory(
        prefix="forecast-source-profile-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "profile.rs"
        binary = crate.with_suffix("")
        bridge["write_crate"](crate, pipeline["GENERATED"], modules)
        with crate.open("a", encoding="utf-8") as harness:
            projection = ROOT / "rust/src/ssr/pacific_projection.rs"
            harness.write(f'\n#[path = "{projection}"] pub mod pacific_projection;\n')
        run(
            rust / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            crate,
            "-o",
            binary,
        )
        # require independent debug and optimized results from the same source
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
            output = run(binary, PARITY, "--exact", "--nocapture", "--test-threads=1")
            assert output.count(BEGIN) == output.count(END) == 1, output
            actual = output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()
            assert actual == expected, (
                f"opt={level}\nexpected {expected!r}\nactual {actual!r}"
            )
            assert "1 passed; 0 failed" in output, output
    print(
        "forecast source profile: 7 exact TypeScript/Luxon target profiles in debug and optimized Rust"
    )


if __name__ == "__main__":
    verify_pins()
    pipeline = runpy.run_path(str(PIPELINE))
    subprocess.run(
        [
            *pipeline["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
    verify_pins()
