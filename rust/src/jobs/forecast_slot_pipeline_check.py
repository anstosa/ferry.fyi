#!/usr/bin/env python3
"""Compare the unmounted full slot builder with original TypeScript in tmpfs."""

from __future__ import annotations

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
FIXTURE = JOBS / "forecast_slot_pipeline_node_fixture.cjs"
BWRAP = "/usr/bin/bwrap"
ISOLATION = [
    BWRAP,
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
    "PATH=/usr/bin:/bin",
    "LC_ALL=C",
    "TZ=UTC",
    "HOME=/nonexistent",
    "NODE_DISABLE_COMPILE_CACHE=1",
    "PYTHONDONTWRITEBYTECODE=1",
    "TMPDIR=/dev/shm",
]
MODULES = (
    "forecast_capacity_blend",
    "forecast_capacity_reporting",
    "forecast_coherence",
    "forecast_demand_shock_adjustment",
    "forecast_demand_shock_cohorts",
    "forecast_demand_shock_history",
    "forecast_demand_shock_signal",
    "forecast_historical_candidate_composition",
    "forecast_historical_capacity_statistics",
    "forecast_historical_numeric_pipeline",
    "forecast_live_crossing",
    "forecast_operational_factors",
    "forecast_peak_calibration",
    "forecast_slot_capacity_stage",
    "forecast_slot_context",
    "forecast_slot_estimate_contract",
    "forecast_slot_finalization",
    "forecast_slot_pipeline",
    "forecast_weather_capacity_adjustment",
)
FIELDS = (
    "coherenceRewritten",
    "confidence",
    "drive",
    "fullProbability",
    "fullRisk",
    "nextRolloverDemand",
    "preCoherenceProbability",
    "reserve",
    "routeClass",
    "sampleSize",
    "source",
)
SELECTED_TEST = "jobs::forecast_slot_pipeline::tests::held_slot_pipeline_differential"
BEGIN = "held slot pipeline corpus begin\n"
END = "\nheld slot pipeline corpus end"
PIN_FILE = JOBS / "forecast_slot_pipeline_pins.json"


def run(*arguments: object) -> str:
    """Run one command after the read-only sandbox is active."""
    return subprocess.check_output(
        [str(value) for value in arguments], cwd=ROOT, text=True
    )


def expected_protocol(output: str) -> list[str]:
    """Read the actual source fixture and encode every field without float conversion."""
    expected = []
    # put all generated fields in the Rust fixture's canonical comparison order
    for entry in output.splitlines():
        name, raw = entry.split(";", maxsplit=1)
        value = json.loads(raw)
        # no estimate remains distinct from a row of zero capacities
        if value is None:
            expected.append(f"{name}\tnull")
            continue
        assert value.keys() == {*FIELDS, "factors"}
        factors = value["factors"]
        fields = [
            name,
            *(
                json.dumps(value[key])
                if value[key] is None or isinstance(value[key], bool)
                else value[key]
                for key in FIELDS
            ),
            str(len(factors)),
        ]
        # match label detail and impact in source order without normalizing text
        for factor in factors:
            assert factor.keys() == {"label", "detail", "impact"}
            fields.extend(factor[key] for key in ("label", "detail", "impact"))
        expected.append("\t".join(fields))
    return expected


def write_crate(path: Path) -> None:
    """Bind the actual generated contracts and real job modules in canonical ancestry."""
    members = "\n".join(
        f'#[path = "{JOBS / (name + ".rs")}"] mod {name};' for name in MODULES
    )
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        # two independently frozen adapters import the same pinned formatter; before mounting they need a shared module owner
        '#![allow(clippy::duplicate_mod, reason = "isolated composition of two frozen adapters pinned to one formatter")]\n'
        f'#[path = "{GENERATED}"] mod generated;\n'
        "mod contract { pub use super::generated::*; }\n"
        f"mod jobs {{ {members} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def verify_pins() -> None:
    """Fail closed when a published local comparison input has changed."""
    pins = json.loads(PIN_FILE.read_text(encoding="utf-8"))
    # hash files in bounded chunks including compiler and original TypeScript
    for name, expected in pins.items():
        path = ROOT / name
        with path.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        assert digest == expected, f"input identity changed: {path}"


def check() -> None:
    """Verify shape, lint and exact behavior in debug and optimized builds."""
    verify_pins()
    run(NODE, "--check", FIXTURE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    run(
        RUST / "rustfmt",
        "--edition",
        "2024",
        "--check",
        JOBS / "forecast_slot_pipeline.rs",
        JOBS / "forecast_slot_pipeline_tests.rs",
    )
    ruff = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    expected = expected_protocol(run(NODE, FIXTURE))
    assert len(expected) == 12
    with tempfile.TemporaryDirectory(
        prefix="held-forecast-slot-", dir="/dev/shm"
    ) as scratch:
        folder = Path(scratch)
        crate = folder / "held_slot_fixture.rs"
        target = folder / "held_slot_fixture"
        write_crate(crate)
        for flags in ((), ("--test",)):
            # validate ordinary and test ancestry with the actual integrated module graph
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                crate,
                "-Dwarnings",
                "--emit",
                "metadata",
                "-o",
                target,
            )
        # compare the focused complete operation without rerunning accepted baseline suites
        for optimize in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={optimize}",
                crate,
                "-o",
                target,
            )
            actual = run(
                target, "--exact", SELECTED_TEST, "--nocapture", "--test-threads=1"
            )
            assert (
                "1 passed; 0 failed" in actual
                and actual.count(BEGIN) == actual.count(END) == 1
            ), actual
            recorded = actual.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()
            assert recorded == expected, (
                optimize,
                list(zip(recorded, expected, strict=True)),
            )
    verify_pins()
    print(
        "held full slot pipeline: 12 byte-exact upstream TypeScript cases in debug and optimized; actual Rust module ancestry, Clippy, rustfmt, Ruff, Node and Prettier passed"
    )


if __name__ == "__main__":
    # the outer entry always sets up read-only root and an isolated network
    subprocess.run(
        [
            *ISOLATION,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
