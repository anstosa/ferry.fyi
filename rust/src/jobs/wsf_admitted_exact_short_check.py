#!/usr/bin/env python3
"""Compile the admitted WSF lease and detached exact worker as one held graph."""

from __future__ import annotations

import hashlib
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
WIRE_CHECK = API / "public_schedule_wire_check.py"
SINK_CHECK = JOBS / "current_scheduler_job_sink_check.py"

TIDE_RLIBS = (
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
    "html_fixed_selectors",
    "js_string_number",
    "wsf_tide_scalar",
    "wsf_tide_projection",
    "wsf_tide_cache",
    "wsf_tide_schedule",
    "wsf_tide_slot",
    "wsf_tide_flow",
)

TIDE_SOURCE_HASHES = {
    "js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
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
    "html_fixed_selectors.rs": "ae25835b7cd226d7177ff53b6f0989ec277ae6046fbf8c56b8238b337136bee2",
    "html_fixed_selectors_impl.rs": "66d21e63e2f42fad726d9159e8979a4ec2f6340d04891399cf26701a6ac6fabf",
    "html_tree_storage.rs": "669dc8cdec9ecfb3b165f8f4edc991d80b76f9398d4a73b3b1d68b79fa140b6e",
    "html_tree_element_data.rs": "80c5ad8126b25dd2ca68c55772e4c9d1b101d0bba0dc479159ea40c3174e6f97",
    "js_string_number.rs": "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "wsf_tide_scalar.rs": "8cef5d5786d6a197180a3ce80e411af780ddde1b41e4e26ec1cbacd418855858",
    "wsf_tide_projection.rs": "46f849289741924754094494925679e4979c2ec80b01cf2f1350feb4e64edb82",
    "wsf_tide_cache.rs": "66817611b7f95b30235a56e2abc07ac89c71359efe5f2d206017c1a40570e28b",
    "wsf_tide_schedule.rs": "c9886b54acdc87b6758f524bb69857f8bbddda1ee6173876e72f97eaac70b348",
    "wsf_tide_slot.rs": "4445e4f4d62b073d22af878ca5897451fff57438a4ee46aa268792592ea11a33",
    "wsf_tide_flow.rs": "52c7f4f17fd8d86ee2e1850ed841a6fc9ce723ea2799864ee1f841f60a503383",
}

ADMITTED_MODULES = (
    "admin_operation",
    "admin_operation_acquisition",
    "admin_operation_run",
    "ad_exposure_cleanup",
    "automatic_leaderboard_cleanup",
    "supporter_entitlement_reconcile",
    "supporter_provider_action_window_cleanup",
    "wsf_seed",
    "push_queue_submit",
    "wsf_notifying_refresh",
    "wsf_long_refresh",
    "wsf_schedule_refresh",
    "wsf_prepared_schedule_pool",
    "wsf_tidal_feed",
    "wsf_normal_route_vessels",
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
    "wsf_admitted_standalone_bodies",
    "wsf_admitted_registry_dispatch",
    "wsf_admitted_exact_short",
)

SURVIVOR_CASES = (
    "acknowledged_failed_finish_keeps_source_survivors_running_under_original_owner",
    "finish_fence_loss_retires_failed_schedule_survivors_without_new_provider_calls",
    "unknown_finish_acknowledgement_retires_failed_schedule_survivors",
)


def verify_tide_source_pins() -> None:
    """Reject drift in every external tide root and embedded production module."""
    # pin the complete audited source closure rather than only its public roots
    for name, expected in TIDE_SOURCE_HASHES.items():
        source = SPIKES / name
        with source.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # make the exact drift actionable without accepting a nearby source
        if actual != expected:
            raise RuntimeError(
                f"tide source pin changed: {name}; expected {expected}, got {actual}"
            )


def compile_tide_rlibs(
    run: Callable[..., str], rust: Path, scratch: Path
) -> tuple[str | Path, ...]:
    """Compile the admitted external tide graph once for every held graph check."""
    dependencies: list[str | Path] = ["-L", f"dependency={scratch}"]
    # compile in dependency order and expose the identical extern set downstream
    for name in TIDE_RLIBS:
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
    """Build and execute the composed lease/worker cases in two optimization modes."""
    wire = runpy.run_path(str(WIRE_CHECK))
    sink = runpy.run_path(str(SINK_CHECK))
    batch, pipeline, held_modules = wire["run_configuration"]()
    wire["verify_pins"]()
    batch["verify_ancestry"]()
    verify_tide_source_pins()
    # replaced compiler tools invalidate every local result
    for path, expected in sink["TOOL_HASHES"].items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    rust = pipeline["RUST"]
    run = pipeline["run"]
    admin_source = API / "admin_operations_route.rs"
    sql_source = SRC / "persistence/admin_operation_sql.rs"
    sink_source = JOBS / "current_scheduler_job_sink.rs"
    sink_tests = JOBS / "current_scheduler_job_sink_tests.rs"
    exact_tests = JOBS / "wsf_admitted_exact_short_tests.rs"
    startup_tests = JOBS / "wsf_admitted_startup_children_tests.rs"
    exact_startup_tests = JOBS / "wsf_admitted_exact_startup_tests.rs"
    prepared_pool_source = JOBS / "wsf_prepared_schedule_pool.rs"
    prepared_pool_tests = JOBS / "wsf_prepared_schedule_pool_tests.rs"
    tidal_feed_source = JOBS / "wsf_tidal_feed.rs"
    tidal_feed_tests = JOBS / "wsf_tidal_feed_tests.rs"
    exact_source = JOBS / "wsf_admitted_exact_short.rs"
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        exact_source,
        exact_tests,
        exact_startup_tests,
        prepared_pool_source,
        prepared_pool_tests,
        tidal_feed_source,
        tidal_feed_tests,
    )

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-admitted-exact-short-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_startup_tests = scratch / "wsf_admitted_startup_children_tests.rs"
        combined_prepared_tests = scratch / "wsf_prepared_schedule_pool_tests.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "wsf_admitted_exact_short_harness.rs"
        binary = scratch / "wsf-admitted-exact-short-tests"
        admin_contract.write_text(
            sink["extract_admin_operation_contract"](
                admin_source.read_text(encoding="utf-8")
            ),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        combined_prepared_tests.write_text(
            prepared_pool_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{tidal_feed_tests}"]\nmod tidal_feed_tests;\n',
            encoding="utf-8",
        )
        combined_startup_tests.write_text(
            startup_tests.read_text(encoding="utf-8")
            + "\n"
            + exact_startup_tests.read_text(encoding="utf-8")
            + "\n"
            + f'#[path = r"{combined_prepared_tests}"]\n'
            + "mod prepared_schedule_pool_tests;\n",
            encoding="utf-8",
        )
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{combined_startup_tests}"]',
        )
        combined_tests.write_text(
            sink_test_text + "\n" + exact_tests.read_text(encoding="utf-8"),
            encoding="utf-8",
        )
        sink_text = sink_source.read_text(encoding="utf-8")
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        if sink_text.count(sink_include) != 1:
            raise RuntimeError("scheduler sink test include boundary drifted")
        copied_sink.write_text(
            sink_text.replace(sink_include, f'#[path = r"{combined_tests}"]'),
            encoding="utf-8",
        )

        modules = tuple(dict.fromkeys((*held_modules, *ADMITTED_MODULES)))
        module_text = "".join(
            f'#[path = r"{copied_sink if name == "current_scheduler_job_sink" else JOBS / f"{name}.rs"}"]\n'
            f"pub mod {name};\n"
            for name in modules
        )
        reexports = ", ".join(modules)
        api_text = "".join(
            f'    #[path = r"{API / f"{name}.rs"}"] pub mod {name};\n'
            for name in wire["API_MODULES"]
        )
        http_text = "".join(
            f'    #[path = r"{SRC / "http" / f"{name}.rs"}"] pub mod {name};\n'
            for name in wire["HTTP_MODULES"]
        )
        harness.write_text(
            "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
            '#![allow(clippy::duplicate_mod, reason = "held roots share frozen ancestry")]\n'
            f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod contract;\n'
            f'#[path = r"{SRC / "ssr/pacific_projection.rs"}"] pub mod pacific_projection;\n'
            f"{module_text}"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n"
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"] pub mod admin_operations_route;\n'
            f"{api_text}"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"] pub mod admin_operation_sql;\n'
            "}\n"
            "pub mod http {\n"
            f"{http_text}"
            "}\n"
            "pub mod openai_camera_refresh {\n"
            "    pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "    pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            "fn main() {}\n",
            encoding="utf-8",
        )
        tide_dependencies = compile_tide_rlibs(run, rust, scratch)
        # the actual normal-route vessel owner imports the reviewed scalar crate
        number_library = scratch / "libjs_number_text.rlib"
        run(
            rust / "rustc",
            "--edition=2024",
            "--crate-type=rlib",
            "-Dwarnings",
            SPIKES / "js_number_text.rs",
            "-o",
            number_library,
        )
        tide_dependencies = (
            *tide_dependencies,
            "--extern",
            f"js_number_text={number_library}",
        )
        # both production and test graphs reject warnings before execution
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                *tide_dependencies,
                harness,
                "-o",
                binary,
            )
        # prove the exact same external graph in debug and optimized profiles
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                *tide_dependencies,
                harness,
                "-o",
                binary,
            )
            short_output = run(
                binary,
                "current_scheduler_job_sink::tests::admitted_exact_",
                "--test-threads=1",
            )
            if "test result: ok. 7 passed; 0 failed" not in short_output:
                raise RuntimeError(short_output)
            startup_output = run(
                binary,
                "current_scheduler_job_sink::tests::startup_children_tests::admitted_exact_",
                "--test-threads=1",
            )
            if "test result: ok. 8 passed; 0 failed" not in startup_output:
                raise RuntimeError(startup_output)
            # retain known-finish drain and both irreversible survivor fences
            for survivor_case in SURVIVOR_CASES:
                survivor_output = run(
                    binary,
                    f"current_scheduler_job_sink::tests::startup_children_tests::{survivor_case}",
                    "--test-threads=1",
                )
                if "test result: ok. 1 passed; 0 failed" not in survivor_output:
                    raise RuntimeError(survivor_output)
            prepared_output = run(
                binary,
                "current_scheduler_job_sink::tests::startup_children_tests::prepared_schedule_pool_tests::prepared_schedule_pool_",
                "--test-threads=1",
            )
            if "test result: ok. 6 passed; 0 failed" not in prepared_output:
                raise RuntimeError(prepared_output)
            tidal_feed_output = run(
                binary,
                "current_scheduler_job_sink::tests::startup_children_tests::prepared_schedule_pool_tests::tidal_feed_tests::tidal_feed_",
                "--test-threads=1",
            )
            # reject an empty or partial adapter test filter
            if "test result: ok. 4 passed; 0 failed" not in tidal_feed_output:
                raise RuntimeError(tidal_feed_output)
    wire["verify_pins"]()
    batch["verify_ancestry"]()
    verify_tide_source_pins()
    print(
        "admitted exact WSF short/startup/survivor/prepared pool/tidal feed: "
        "21 debug and 21 optimized "
        "composed tests passed; "
        "production/test Clippy and rustfmt passed (no live database, provider, timer, "
        "credential or network I/O)"
    )


if __name__ == "__main__":
    # run every compiler and test with the existing read-only networkless boundary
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
