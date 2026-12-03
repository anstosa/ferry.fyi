#!/usr/bin/env python3
"""Verify detached schedule JSON and the ordinary controller sender against actual source."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

API = Path(__file__).resolve().parent
SRC = API.parent
ROOT = SRC.parents[1]
JOBS = SRC / "jobs"
BATCH_CHECK = JOBS / "forecast_worker_held_batch_check.py"
PINS = API / "public_schedule_wire_pins.json"
PAYLOAD_LABEL = "public schedule wire oracle"
ROUTE_LABEL = "public schedule route wire oracle"
WSF_LABEL = "wsf published schedule oracle"
FIXTURES = (
    (API / "public_schedule_wire_node_fixture.cjs", PAYLOAD_LABEL),
    (API / "public_schedule_route_wire_node_fixture.cjs", ROUTE_LABEL),
    (API / "wsf_public_schedule_read_node_fixture.cjs", WSF_LABEL),
)
API_MODULES = (
    "current_schedule",
    "public_schedule_json",
    "public_schedule_service",
    "public_schedule_wire",
    "public_schedule_wire_slot",
    "public_schedule_wire_vessel",
    "public_schedule_route_wire",
    "wsf_public_schedule_read",
)
JOB_MODULES = ("public_schedule_historical_postgres",)
HTTP_MODULES = ("api_policy", "buffered_response", "freshness", "http_entity_digest")


def verify_pins() -> None:
    """Hold the exact source, generated types, scalar paths, and installed sender."""
    paths = json.loads(PINS.read_text(encoding="utf-8"))
    # fail closed on changed candidate and reference inputs
    for name, expected in paths.items():
        with (ROOT / name).open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        assert actual == expected, f"public schedule wire pin changed: {name}"


def marked_lines(output: str, label: str) -> list[str]:
    """Keep the exact ordered protocol from one execution only."""
    opener = f"{label} begin\n"
    closer = f"\n{label} end"
    assert output.count(opener) == output.count(closer) == 1, output
    # literal Unicode line/paragraph separators are valid string data in JSON
    return output.split(opener, 1)[1].split(closer, 1)[0].split("\n")


def run_configuration() -> tuple[dict, dict, tuple[str, ...]]:
    """Load the previously proved schedule dependencies without invoking their tests."""
    batch = runpy.run_path(str(BATCH_CHECK))
    pipeline = runpy.run_path(str(batch["PIPELINE_CHECK"]))
    bridge = runpy.run_path(str(batch["BRIDGE_CHECK"]))
    coordinator = runpy.run_path(str(batch["COORDINATOR_CHECK"]))
    modules = (
        *pipeline["MODULES"],
        *bridge["ADDED_MODULES"],
        *coordinator["MODULES"],
        *batch["EXTRA_MODULES"],
        *JOB_MODULES,
    )
    assert len(modules) == len(set(modules))
    return batch, pipeline, modules


def write_crate(crate: Path, modules: tuple[str, ...]) -> None:
    """Compile actual generated and held source without mounting any route."""

    def text_members(path: Path, names: tuple[str, ...]) -> str:
        """Bind exact files within their production module namespace."""
        return "\n".join(
            f'#[path = "{path / (name + ".rs")}"] pub mod {name};' for name in names
        )

    crate.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        '#![allow(clippy::duplicate_mod, reason = "held roots share frozen scalar ancestry")]\n'
        f'#[path = "{SRC / "contract/mod.rs"}"] pub mod contract;\n'
        f'#[path = "{SRC / "ssr/pacific_projection.rs"}"] pub mod pacific_projection;\n'
        f'pub mod ssr {{ #[path = "{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}\n'
        f"pub mod jobs {{ {text_members(JOBS, modules)} }}\n"
        "pub use jobs::ownership;\n"
        f"pub mod api {{ {text_members(API, API_MODULES)} }}\n"
        f"pub mod http {{ {text_members(SRC / 'http', HTTP_MODULES)} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Compare byte-exact projection and headers in both compilation profiles."""
    verify_pins()
    batch, pipeline, modules = run_configuration()
    batch["verify_ancestry"]()
    rust, node, run = pipeline["RUST"], pipeline["NODE"], pipeline["run"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(
        rust / "rustfmt",
        "--check",
        "--edition=2024",
        *(
            API / f"{name}.rs"
            for name in API_MODULES
            if name != "public_schedule_service"
        ),
        *(JOBS / f"{name}.rs" for name in (*JOB_MODULES, "wsf_public_schedule_cache")),
        JOBS / "wsf_schedule_provider_postgres.rs",
        JOBS / "wsf_schedule_provider_postgres_tests.rs",
    )
    expected = []
    # use installed source and sender rather than alternate snapshots
    for fixture, label in FIXTURES:
        run(node, "--check", fixture)
        run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", fixture)
        expected.append(marked_lines(run(node, fixture), label))
    assert tuple(map(len, expected)) == (5, 13, 3)
    with tempfile.TemporaryDirectory(
        prefix="public-schedule-wire-", dir="/dev/shm"
    ) as temp:
        crate = Path(temp) / "wire.rs"
        binary = crate.with_suffix("")
        write_crate(crate, modules)
        # check ordinary production wiring and all typed test fields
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
        # verify the optimized sender does not change the byte-level reference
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
            filters = (
                ("api::public_schedule_wire::tests::", PAYLOAD_LABEL),
                ("api::public_schedule_route_wire::tests::", ROUTE_LABEL),
                ("api::wsf_public_schedule_read::tests::", WSF_LABEL),
            )
            # compare nested payload and complete route response separately
            for index, (test_filter, label) in enumerate(filters):
                result = run(binary, test_filter, "--test-threads=1", "--nocapture")
                assert f"{(1, 2, 1)[index]} passed; 0 failed" in result, result
                actual = marked_lines(result, label)
                assert actual == expected[index], (
                    f"Rust:\n{actual}\nNode:\n{expected[index]}"
                )
            batch["check_wsf_schedule_provider_query"](node, run, binary)
            # keep the earlier current and dated typed route contracts intact
            prior = run(binary, "api::current_schedule::tests::", "--test-threads=1")
            assert "4 passed; 0 failed" in prior, prior
            # verify public history and WSF producer behavior from the same compiled ancestry
            for test_suite, count in (
                ("api::wsf_public_schedule_read::history_tests::", 1),
                ("api::wsf_public_schedule_read::active_tests::", 1),
                ("jobs::wsf_schedule_pair_refresh::tests::", 8),
                ("jobs::wsf_schedule_provider_postgres::tests::", 4),
                ("jobs::wsf_public_schedule_record::tests::", 2),
                ("jobs::wsf_schedule_tidal_merge::tests::", 4),
                ("jobs::wsf_public_schedule_cache::provider_tests::", 2),
                ("jobs::public_schedule_historical_postgres::tests::", 10),
            ):
                tests = run(binary, test_suite, "--test-threads=1")
                assert f"test result: ok. {count} passed; 0 failed" in tests, tests
    verify_pins()
    batch["verify_ancestry"]()
    print(
        f"public schedule wire: {len(expected[0])} actual TypeScript payload cases "
        f"and {len(expected[1])} actual controller/Express cases matched in debug "
        f"and optimized Rust; {len(expected[2])} actual WSF producer/cache cases; "
        "typed public history, tidal, and actual Sequelize prepared-lookup parity; "
        "Clippy/rustfmt/Ruff/Prettier passed"
    )


if __name__ == "__main__":
    verify_pins()
    _, pipeline, _ = run_configuration()
    # execute the projections under the previously pinned read-only networkless sandbox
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
