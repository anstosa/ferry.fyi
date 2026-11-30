#!/usr/bin/env python3
"""Compile the isolated cleanup actor against the real sealed scheduler fixtures."""

from __future__ import annotations

import hashlib
import sys
import tempfile
from pathlib import Path
from types import ModuleType

sys.dont_write_bytecode = True

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
SOURCE = JOBS / "automatic_leaderboard_cleanup_async.rs"
TESTS = JOBS / "automatic_leaderboard_cleanup_async_tests.rs"
SINK = JOBS / "current_scheduler_job_sink.rs"
SINK_TESTS = JOBS / "current_scheduler_job_sink_tests.rs"
SCALAR = ROOT / "rust/spikes/js_number_text.rs"
SERVER = ROOT / "server/server.ts"
PERSISTENCE = ROOT / "rust/src/persistence"
SUPPORT = {
    "current_scheduler_job_sink_check": "b88bc16eb6b890e8ab25a7eee3485b4a3b26ff28af9d540dd31b8ec6c9dbb0c8",
    "current_scheduler_worker_check": "c82719175c9103e93172ba9885f435ba3164726c07986e498da7f36c85c9bf99",
}
PINS = {
    SINK: "164b70d7c2f837061faf7a80f5c1f66b2621700b8fd61ac41a48a9e560e6ba9a",
    SINK_TESTS: "30c7b2e7e280b57e88b55da7a275e6a70d8b235ec780d6cd3f875056fb87ed33",
    SCALAR: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    SERVER: "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7",
    JOBS
    / "automatic_leaderboard_cleanup.rs": "4914c22eaeaa132c463561135544a3622fc3990edd8f80b42dda30177c3de8f7",
    JOBS
    / "current_scheduler_registrations.rs": "cb94052717ad549f7618a0c5c547ec3e1d6f8a571f2f09b5dd2595131e9facd9",
    PERSISTENCE
    / "automatic_enrollment_cleanup.rs": "b94024ac589169fe5fe93e73c353045e5e8fa706488464e5cead06d23a46d8b0",
    PERSISTENCE
    / "automatic_leaderboard_cleanup_sql.rs": "54faccc6637f983e4301edd46d5ca4377bc85bad867def94bd84ba15dab75dab",
}
FILTER = "current_scheduler_job_sink::tests::async_automatic_leaderboard_cleanup_"
LEGACY = "current_scheduler_job_sink::tests::direct_sources_execute_existing_helpers_with_exact_lifetime_policies"


# reject drift in the known frozen source and harness inputs
def _verify_inputs(pins) -> None:
    for path, expected in pins.items():
        # compare exact bytes without altering any real module
        with path.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"isolated cleanup input drift: {path.name}")


# load only the exact verified harness helpers from their checked buffer
def _support(name: str) -> ModuleType:
    path = JOBS / f"{name}.py"
    raw = path.read_bytes()
    # reject replacement before executing any support code
    if hashlib.sha256(raw).hexdigest() != SUPPORT[name] or name in sys.modules:
        raise RuntimeError(f"isolated cleanup harness drift: {path.name}")
    module = ModuleType(name)
    module.__file__ = str(path)
    sys.modules[name] = module
    exec(compile(raw, str(path), "exec"), module.__dict__)  # noqa: S102
    return module


# reject moved or ambiguous harness replacement points
def _replace(text: str, original: str, replacement: str) -> str:
    if text.count(original) != 1:
        raise RuntimeError("sealed scheduler test harness boundary drift")
    return text.replace(original, replacement)


# compose the real job sink and new cases without editing module declarations
def _harness(scratch: Path, sink_support, worker_support) -> Path:
    admin = scratch / "admin_operation_name.rs"
    root = scratch / "automatic_cleanup_harness.rs"
    sink = scratch / SINK.name
    tests = scratch / SINK_TESTS.name
    admin.write_text(
        sink_support.extract_admin_operation_contract(
            (ROOT / "rust/src/api/admin_operations_route.rs").read_text(
                encoding="utf-8"
            )
        ),
        encoding="utf-8",
    )
    worker_support.write_harness(root, admin)
    # retain the adjacent nested source fixture when the test sink is overlaid
    startup = JOBS / "wsf_admitted_startup_children_tests.rs"
    tests.write_text(
        _replace(
            SINK_TESTS.read_text(encoding="utf-8"),
            '#[path = "wsf_admitted_startup_children_tests.rs"]',
            f'#[path = r"{startup}"]',
        )
        + "\n"
        + TESTS.read_text(encoding="utf-8"),
        encoding="utf-8",
    )
    sink.write_text(SINK.read_text(encoding="utf-8"), encoding="utf-8")
    source = _replace(root.read_text(encoding="utf-8"), str(SINK), str(sink))
    # compile the existing fake-database boundary tests alongside the new actor
    source = _replace(
        source,
        "pub mod persistence {",
        "pub mod persistence {\n"
        f'#[path = r"{PERSISTENCE / "automatic_enrollment_cleanup.rs"}"] '
        "pub mod automatic_enrollment_cleanup;\n"
        f'#[path = r"{PERSISTENCE / "automatic_leaderboard_cleanup_sql.rs"}"] '
        "pub mod automatic_leaderboard_cleanup_sql;\n",
    )
    root.write_text(
        source
        + f'#[path = r"{SOURCE}"] pub mod automatic_leaderboard_cleanup_async;\n',
        encoding="utf-8",
    )
    return root


# compile and execute only dependency-free tests in the existing private namespace
def check() -> None:
    sink_support = _support("current_scheduler_job_sink_check")
    worker_support = _support("current_scheduler_worker_check")
    _verify_inputs({**PINS, **sink_support.TOOL_HASHES})
    rust = sink_support.RUST
    run = sink_support.run
    passed_tests = sink_support.passed_tests
    run(rust / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    # prevent accidental ownership of runtime startup or transport
    source = SOURCE.read_text(encoding="utf-8")
    for primitive in (
        "std::net",
        "std::process",
        "tokio::",
        "acquire_admin_operation_lease",
    ):
        if primitive in source:
            raise RuntimeError(f"cleanup actor owns forbidden effect: {primitive}")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-automatic-cleanup-async-"
    ) as directory:
        scratch = Path(directory)
        harness = _harness(scratch, sink_support, worker_support)
        scalar = scratch / "libjs_number_text.rlib"
        metadata = scratch / "cleanup.rmeta"
        binary = scratch / "cleanup-tests"
        run(
            rust / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            SCALAR,
            "-o",
            scalar,
        )
        common = ("--edition=2024", "--extern", f"js_number_text={scalar}", harness)
        # the selected source graph has no unrelated physical consumers
        run(
            rust / "clippy-driver",
            *common,
            "--crate-type=rlib",
            "-Dwarnings",
            "-Adead_code",
            "--emit=metadata",
            "-o",
            metadata,
        )
        metadata.unlink()
        counts = []
        for optimization in ("0", "2"):
            # keep only one standalone binary in tmpfs at a time
            run(
                rust / "rustc",
                *common,
                "--test",
                "--cap-lints=allow",
                "-C",
                f"opt-level={optimization}",
                "-o",
                binary,
            )
            counts.append(
                (
                    passed_tests(
                        run(binary, FILTER, "--test-threads=1"),
                        f"automatic leaderboard cleanup async O{optimization}",
                    ),
                    passed_tests(
                        run(binary, LEGACY, "--exact", "--test-threads=1"),
                        f"existing scheduler source/lifetime O{optimization}",
                    )
                    + passed_tests(
                        run(
                            binary, "persistence::automatic_enrollment_cleanup::tests::"
                        ),
                        f"enrollment cleanup persistence fixture O{optimization}",
                    )
                    + passed_tests(
                        run(
                            binary,
                            "persistence::automatic_leaderboard_cleanup_sql::tests::",
                        ),
                        f"receipt and config cleanup persistence fixture O{optimization}",
                    ),
                )
            )
            binary.unlink()
        # optimized fixture runs must execute the same cases
        if counts[0] != counts[1]:
            raise RuntimeError("isolated cleanup test totals changed across builds")
    actor, existing = counts[0]
    print(
        f"automatic leaderboard cleanup: {actor} actor + {existing} existing tests each at O0 and O2"
    )


if __name__ == "__main__":
    check()
