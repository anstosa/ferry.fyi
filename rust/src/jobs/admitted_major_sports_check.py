#!/usr/bin/env python3
"""Compile the admitted demand-event actor with the held major-sports branch."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from collections.abc import Callable
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
API = ROOT / "rust/src/api"
SRC = ROOT / "rust/src"
SPIKES = ROOT / "rust/spikes"
BASE_CHECK = JOBS / "admitted_demand_event_refresh_check.py"
WIRE_CHECK = API / "public_schedule_wire_check.py"

SPORTS_RLIBS = (
    "html_text_stack",
    "html_formatter_home_tree",
    "html_nowrap_layout",
    "html_native_lexer",
    "html_ingress_utf8",
    "html_formatter_postlexical",
    "html_nowrap_document",
    "html_native_formatter",
    "ospi_school_breaks",
    "ospi_school_job",
    "ospi_school_window",
    "demand_event_persist",
    "sports_schedule",
    "js_number_text",
    "js_json_text",
    "sports_provider_iso",
    "sports_provider_shape",
    "sports_provider_wire",
    "sports_schedule_window",
)

SPORTS_SOURCE_HASHES = {
    "html_text_stack.rs": "268be3252bcb105caed1f45b88c02741c14e574b32b300ecba5a9bfd615a8108",
    "html_formatter_home_tree.rs": "8b3d2df1b0d7bdc62846f5b75e15b7533bd15ffed6d7748249c2d865d9190a68",
    "html_nowrap_layout.rs": "9c97fb7245f3d03955eac8b9c5a886117116c16355f51140ec158379920d13ab",
    "html_native_lexer.rs": "9e0c3374a628ad127fbf3b2fe58ee0a8e72b8b8cb4de0229541bd1f0cc4642c8",
    "html_lexer_entities.rs": "6f407f23e69fdf1b8e7ae55dd61cd69c4efae1b37fafd7dbd3f1885d1a6d708e",
    "html_lexer_entities_data.rs": "bc1bb92815e9e5f83840f1fbda213ba195ade475e6bb14863104c9b53b1988fa",
    "html_lexer_entities_data.bin": "c3200b73383ea3d1dea17594f714d6d6862ddd9a32c325c3d738ab52bee5cd2a",
    "html_lexer_unicode.rs": "fb4103f01b9b7bf2e52bd1b34ccab506d353a204db57d91f1d9210a6e4bc0b0e",
    "html_ingress_utf8.rs": "e7dd2e1215dee021509d8fa573ae363e158d13812e65541736f85121f9c5ddc0",
    "html_formatter_postlexical.rs": "b33bcb47676e07731c983338cfc97f584430202551160dbf450f5367d7f5bcaf",
    "html_nowrap_document.rs": "7a668e3f861060f1f0a77a860fdd598f4a09e09dad216f31d7bd4ee4730098db",
    "html_nowrap_list_marker.rs": "194db6d840ad03be944fb27272d7816dea7ad1a0801ef3f37dad30021bc3af7e",
    "html_native_formatter.rs": "756c123452216af38818fcf8fe668d3ee31486ae371732b93ee57d14ace704d9",
    "ospi_school_breaks.rs": "49d8a0ebbcb2f3f479afa4a6ac593d91c24f4af223df4b1cd270171cac112c9b",
    "ospi_school_job.rs": "f22534f3a81a2332a62f512e12fa7eb20dfcd27e48b66b9062f98988a560ce0f",
    "ospi_school_window.rs": "57d4dc55ed8df3d2fc7339a92ac8113a649628f54712a29c030926b07c7a33d2",
    "demand_event_persist.rs": "ba7c26df76604a8f1709a5e0a79984badd242d0e884b2c71db1c1fc37076c518",
    "sports_schedule.rs": "b9965cdc721c399279d308ccccb5d6f39c6827e23754e47d0b89960e7f3434e8",
    "js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "js_json_text.rs": "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    "sports_provider_iso.rs": "7717f3ec8cfebbb47f30a438776c11506c52cae9e67bf15398901964fd276ed8",
    "sports_provider_shape.rs": "75c80c8afc482bc87b2903c172c3a7efe404cd89fad8ba3a9058526a21b6bf53",
    "sports_provider_wire.rs": "cabd265de5d05559ac55cac204518fa48f7a8a4eae86a4cb0ee7d758aacbac6a",
    "sports_schedule_window.rs": "7867b7c024db51b1140e9da067aaf8f6dd1c66455cfa858a38c92313d918f9cf",
}

MODULES = (
    "schedule",
    "ownership",
    "admin_operation",
    "admin_operation_acquisition",
    "admin_operation_run",
    "ad_exposure_cleanup",
    "automatic_leaderboard_cleanup",
    "supporter_entitlement_reconcile",
    "supporter_provider_action_window_cleanup",
    "wsf_seed",
    "push_queue_submit",
    "wsf_short_refresh",
    "wsf_notifying_refresh",
    "wsf_long_refresh",
    "wsf_schedule_refresh",
    "current_scheduler_registrations",
    "current_scheduler_clock",
    "current_scheduler_queue",
    "current_scheduler_startup",
    "current_scheduler_owner_dispatch",
    "current_scheduler_direct_jobs",
    "current_scheduler_job_sink",
    "wsf_admitted_notifying_body",
    "wsf_admitted_short_body",
    "wsf_admitted_long_child",
    "wsf_admitted_schedule_child",
    "wsf_admitted_startup_children",
    "demand_event_refresh",
    "major_sports_refresh",
    "school_break_refresh",
    "demand_event_serial_writer",
    "demand_event_pg_prepared_port",
    "demand_event_pg_provider_ports",
    "admitted_demand_event_refresh",
)

OLD_ADMITTED_CASES = (
    "deferred_scheduler_success_awaits_both_branches_and_finishes_once",
    "recurring_rejection_finishes_outer_run_without_cancelling_sibling_observation",
    "manual_refresh_has_no_scheduler_metadata_and_reuses_one_run",
    "owner_loss_stops_pending_body_without_discarding_callback_custody",
    "renewal_loss_closes_pending_body_without_provider_replay",
    "selector_mismatch_returns_intact_runs_without_provider_side_effects",
)


def verify_sports_pins() -> None:
    """Reject drift in every compiled sports root and embedded lexer input."""
    # pin nested include inputs because rustc reads them while compiling the roots
    for name, expected in SPORTS_SOURCE_HASHES.items():
        with (SPIKES / name).open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # report the exact changed input instead of accepting adjacent code
        if actual != expected:
            raise RuntimeError(
                f"sports source pin changed: {name}; expected {expected}, got {actual}"
            )


def compile_sports_rlibs(
    run: Callable[..., str], rust: Path, scratch: Path
) -> tuple[str | Path, ...]:
    """Compile the exact accepted sports graph once for every composed check."""
    dependencies: list[str | Path] = ["-L", f"dependency={scratch}"]
    # expose only already-compiled predecessors in the audited dependency order
    for name in SPORTS_RLIBS:
        output = scratch / f"lib{name}.rlib"
        run(
            rust / "rustc",
            "--edition=2024",
            "--crate-type=rlib",
            "-Dwarnings",
            "-C",
            "opt-level=3",
            *dependencies,
            SPIKES / f"{name}.rs",
            "-o",
            output,
        )
        dependencies.extend(("--extern", f"{name}={output}"))
    return tuple(dependencies)


def check() -> None:
    """Build and run the admitted actor and sports branch in two profiles."""
    base = runpy.run_path(str(BASE_CHECK))
    wire = runpy.run_path(str(WIRE_CHECK))
    _, pipeline, _ = wire["run_configuration"]()
    rust = pipeline["RUST"]
    node = pipeline["NODE"]
    run = pipeline["run"]
    # preserve both the compiler identity and the original admitted harness boundaries
    for path, expected in base["TOOL_HASHES"].items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_sports_pins()
    run("/home/linuxbrew/.linuxbrew/bin/ruff", "check", "--no-cache", __file__)
    run(
        "/home/linuxbrew/.linuxbrew/bin/ruff",
        "format",
        "--no-cache",
        "--check",
        __file__,
    )

    admin_source = API / "admin_operations_route.rs"
    sql_source = SRC / "persistence/admin_operation_sql.rs"
    sink_fixture_source = JOBS / "current_scheduler_job_sink_tests.rs"
    adapter_tests = JOBS / "admitted_demand_event_refresh_tests.rs"
    sports_tests = JOBS / "major_sports_refresh_tests.rs"
    school_tests = JOBS / "school_break_refresh_tests.rs"
    school_serial_writer_tests = JOBS / "school_break_serial_writer_tests.rs"
    pg_params_tests = JOBS / "demand_event_pg_params_tests.rs"
    pg_results_tests = JOBS / "demand_event_pg_results_tests.rs"
    pg_prepared_tests = JOBS / "demand_event_pg_prepared_port_tests.rs"
    serial_writer_source = JOBS / "demand_event_serial_writer.rs"
    serial_writer_tests = JOBS / "demand_event_serial_writer_tests.rs"
    school_cleanup_sql_source = SRC / "persistence/demand_event_school_cleanup_sql.rs"
    pg_params_source = SRC / "persistence/demand_event_pg_params.rs"
    pg_results_source = SRC / "persistence/demand_event_pg_results.rs"
    write_sql_source = SRC / "persistence/demand_event_write_sql.rs"
    sources = tuple(JOBS / f"{name}.rs" for name in MODULES[-5:])
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        *sources,
        adapter_tests,
        sports_tests,
        school_tests,
        school_serial_writer_tests,
        pg_params_tests,
        pg_results_tests,
        pg_prepared_tests,
        serial_writer_source,
        serial_writer_tests,
        school_cleanup_sql_source,
        pg_params_source,
        pg_results_source,
        write_sql_source,
    )

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-major-sports-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_adapter_tests = scratch / "admitted_demand_event_refresh_tests.rs"
        combined_sports_tests = scratch / "major_sports_refresh_tests.rs"
        combined_school_tests = scratch / "school_break_refresh_tests.rs"
        combined_school_serial_tests = scratch / "school_break_serial_writer_tests.rs"
        pg_reference = scratch / "demand_event_pg_reference.cjs"
        fixture = scratch / "demand_fixture.rs"
        harness = scratch / "admitted_major_sports_harness.rs"
        binary = scratch / "admitted-major-sports-tests"
        pg_reference.write_text(
            'const { prepareValue } = require("'
            + str(ROOT / "node_modules/pg/lib/utils")
            + '");\n'
            + 'const { DataTypes } = require("'
            + str(ROOT / "node_modules/sequelize")
            + '");\n'
            + 'const pgVersion = require("'
            + str(ROOT / "node_modules/pg/package.json")
            + '").version;\n'
            + 'const sequelizeVersion = require("'
            + str(ROOT / "node_modules/sequelize/package.json")
            + '").version;\n'
            + "const numbers = [-0, 1.25, 1e-7, 1e21, 2147483648, NaN, Infinity, -Infinity];\n"
            + "const date = DataTypes.DATE();\n"
            + "const milliseconds = [-1, -62167219200000, -62198755200000, 253402300800000, 8640000000000000, -8640000000000000];\n"
            + "process.stdout.write(JSON.stringify({ pgVersion, sequelizeVersion, numbers: numbers.map(prepareValue), utf8: prepareValue('Puget “Ferry” ⛴️'), dates: milliseconds.map((value) => date._stringify(new Date(value), { timezone: '+00:00' })) }));\n",
            encoding="utf-8",
        )
        # ground carrier spellings in the installed offline Node libraries
        reference = json.loads(run(node, pg_reference))
        assert reference == {
            "pgVersion": "8.23.1",
            "sequelizeVersion": "6.37.8",
            "numbers": [
                "0",
                "1.25",
                "1e-7",
                "1e+21",
                "2147483648",
                "NaN",
                "Infinity",
                "-Infinity",
            ],
            "utf8": "Puget “Ferry” ⛴️",
            "dates": [
                "1969-12-31 23:59:59.999 +00:00",
                "0000-01-01 00:00:00.000 +00:00",
                "-0001-01-01 00:00:00.000 +00:00",
                "10000-01-01 00:00:00.000 +00:00",
                "275760-09-13 00:00:00.000 +00:00",
                "-271821-04-20 00:00:00.000 +00:00",
            ],
        }
        admin_contract.write_text(
            base["extract_admin_operation_contract"](
                admin_source.read_text(encoding="utf-8")
            ),
            encoding="utf-8",
        )
        combined_school_serial_tests.write_text(
            school_serial_writer_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{pg_params_tests}"]\n'
            + "mod demand_event_pg_params_tests;\n"
            + f'#[path = r"{pg_results_tests}"]\n'
            + "mod demand_event_pg_results_tests;\n"
            + f'#[path = r"{pg_prepared_tests}"]\n'
            + "mod demand_event_pg_prepared_port_tests;\n",
            encoding="utf-8",
        )
        combined_school_tests.write_text(
            school_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{combined_school_serial_tests}"]\n'
            + "mod serial_school_tests;\n",
            encoding="utf-8",
        )
        combined_sports_tests.write_text(
            sports_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{serial_writer_tests}"]\n'
            + "mod serial_writer_tests;\n"
            + f'#[path = r"{combined_school_tests}"]\n'
            + "mod school_break_tests;\n",
            encoding="utf-8",
        )
        combined_adapter_tests.write_text(
            adapter_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{combined_sports_tests}"]\nmod major_sports_tests;\n',
            encoding="utf-8",
        )
        fixture_source = base["fixture_without_nested_wsf_tests"](
            sink_fixture_source.read_text(encoding="utf-8")
        )
        fixture_source = fixture_source.replace(
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n",
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n"
            "\n"
            "use crate::api::admin_operations_route::AdminOperationName;\n"
            "use crate::current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts;\n",
            1,
        )
        fixture.write_text(
            fixture_source
            + "\n"
            + f'#[path = r"{combined_adapter_tests}"]\n'
            + "mod admitted_tests;\n",
            encoding="utf-8",
        )
        module_text = "".join(
            f'#[path = r"{JOBS / f"{name}.rs"}"]\npub mod {name};\n' for name in MODULES
        )
        reexports = ", ".join(MODULES)
        harness.write_text(
            "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            f'    #[path = r"{write_sql_source}"]\n'
            "    pub mod demand_event_write_sql;\n"
            f'    #[path = r"{school_cleanup_sql_source}"]\n'
            "    pub mod demand_event_school_cleanup_sql;\n"
            f'    #[path = r"{pg_params_source}"]\n'
            "    pub mod demand_event_pg_params;\n"
            f'    #[path = r"{pg_results_source}"]\n'
            "    pub mod demand_event_pg_results;\n"
            "}\n"
            "pub mod openai_camera_refresh {\n"
            "    pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "    pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            f"{module_text}"
            "pub use current_scheduler_job_sink::*;\n"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n"
            "#[cfg(test)]\n"
            f'#[path = r"{fixture}"]\n'
            "mod demand_fixture;\n"
            "fn main() {}\n",
            encoding="utf-8",
        )
        dependencies = compile_sports_rlibs(run, rust, scratch)
        # reject warnings in the actual production graph and the full test graph
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                *dependencies,
                harness,
                "-o",
                binary,
            )
        # execute old and new evidence against identical source in both profiles
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                *dependencies,
                harness,
                "-o",
                binary,
            )
            # exact names prevent the nested sports child from inflating old coverage
            for old_case in OLD_ADMITTED_CASES:
                old_output = run(
                    binary,
                    f"demand_fixture::admitted_tests::{old_case}",
                    "--exact",
                )
                if "test result: ok. 1 passed; 0 failed" not in old_output:
                    raise RuntimeError(old_output)
            core_output = run(binary, "demand_event_refresh::tests::")
            if "test result: ok. 7 passed; 0 failed" not in core_output:
                raise RuntimeError(core_output)
            sports_output = run(
                binary,
                "demand_fixture::admitted_tests::major_sports_tests::major_sports_",
                "--test-threads=1",
            )
            if "test result: ok. 4 passed; 0 failed" not in sports_output:
                raise RuntimeError(sports_output)
            serial_writer_output = run(
                binary,
                "demand_fixture::admitted_tests::major_sports_tests::serial_writer_tests::demand_event_serial_writer_",
                "--test-threads=1",
            )
            if "test result: ok. 4 passed; 0 failed" not in serial_writer_output:
                raise RuntimeError(serial_writer_output)
            school_output = run(
                binary,
                "demand_fixture::admitted_tests::major_sports_tests::school_break_tests::school_break_",
                "--test-threads=1",
            )
            # preserve an exact additive count instead of inflating accepted coverage
            if "test result: ok. 5 passed; 0 failed" not in school_output:
                raise RuntimeError(school_output)
            # retain test stdout when one new composed case fails
            try:
                school_serial_output = run(
                    binary,
                    "demand_fixture::admitted_tests::major_sports_tests::school_break_tests::serial_school_tests::school_break_serial_writer_",
                    "--test-threads=1",
                )
            except subprocess.CalledProcessError as error:
                raise RuntimeError(error.stdout) from error
            # keep the generic writer extension additive to the accepted school evidence
            if "test result: ok. 4 passed; 0 failed" not in school_serial_output:
                raise RuntimeError(school_serial_output)
            pg_params_output = run(
                binary,
                "demand_fixture::admitted_tests::major_sports_tests::school_break_tests::serial_school_tests::demand_event_pg_params_tests::demand_event_pg_params_",
                "--test-threads=1",
            )
            # keep carrier evidence separate from the frozen serial-writer count
            if "test result: ok. 4 passed; 0 failed" not in pg_params_output:
                raise RuntimeError(pg_params_output)
            pg_results_output = run(
                binary,
                "demand_fixture::admitted_tests::major_sports_tests::school_break_tests::serial_school_tests::demand_event_pg_results_tests::demand_event_pg_results_",
                "--test-threads=1",
            )
            # keep result decoding evidence separate from carrier and writer counts
            if "test result: ok. 4 passed; 0 failed" not in pg_results_output:
                raise RuntimeError(pg_results_output)
            try:
                pg_prepared_output = run(
                    binary,
                    "demand_fixture::admitted_tests::major_sports_tests::school_break_tests::serial_school_tests::demand_event_pg_prepared_port_tests::demand_event_pg_prepared_port_",
                    "--test-threads=1",
                )
            except subprocess.CalledProcessError as error:
                raise RuntimeError(error.stdout) from error
            # prove the shared prepared boundary without inflating accepted codec counts
            if "test result: ok. 4 passed; 0 failed" not in pg_prepared_output:
                raise RuntimeError(pg_prepared_output)
    verify_sports_pins()
    print(
        "admitted major-sports/serial-writer/school-break branch: 30 existing + 4 "
        "PostgreSQL carrier + 4 PostgreSQL result + 4 prepared-port = 42 debug and "
        "42 optimized "
        "composed tests passed; "
        "installed Node pg/Sequelize reference matched; production/test Clippy and "
        "rustfmt passed (no live database, provider, timer, credential or network I/O)"
    )


if __name__ == "__main__":
    # enter the existing read-only whole-root, networkless PID namespace once
    wire = runpy.run_path(str(WIRE_CHECK))
    _, pipeline, _ = wire["run_configuration"]()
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
