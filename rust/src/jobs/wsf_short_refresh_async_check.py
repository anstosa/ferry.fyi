#!/usr/bin/env python3
"""Verify the admitted asynchronous WSF short-refresh composition offline."""

from __future__ import annotations

import hashlib
import os
import re
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
API = ROOT / "rust/src/api"
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
SPIKES = ROOT / "rust/spikes"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
VITEST = ROOT / "node_modules/vitest/vitest.mjs"

ADMITTED_CHECK = JOBS / "wsf_admitted_exact_short_check.py"
CAPACITY_CHECK = JOBS / "wsf_capacity_refresh_async_check.py"
VESSEL_CHECK = JOBS / "wsf_vessel_status_async_check.py"
WIRE_CHECK = API / "public_schedule_wire_check.py"
SINK_CHECK = JOBS / "current_scheduler_job_sink_check.py"
TS_TEST = ROOT / "tests/server/wsf-refresh.test.ts"

MODIFIED_RUST_INPUTS = (
    JOBS / "wsf_short_refresh.rs",
    JOBS / "wsf_scheduled_forecast.rs",
    JOBS / "wsf_scheduled_forecast_tests.rs",
    JOBS / "wsf_admitted_short_body.rs",
    JOBS / "wsf_admitted_exact_short.rs",
    JOBS / "wsf_admitted_exact_short_tests.rs",
    JOBS / "wsf_admitted_startup_children.rs",
    JOBS / "wsf_admitted_startup_children_tests.rs",
    JOBS / "wsf_admitted_exact_startup_tests.rs",
    JOBS / "wsf_short_refresh_async_effects.rs",
    JOBS / "wsf_short_refresh_async_effects_tests.rs",
)
PERSISTENCE_MODULES = (
    "wsf_capacity_observation_insert",
    "wsf_capacity_crossing_sql",
)
VALIDATOR_INPUTS = (
    NODE,
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    RUFF,
    BWRAP,
    VITEST,
    ADMITTED_CHECK,
    CAPACITY_CHECK,
    VESSEL_CHECK,
    WIRE_CHECK,
    SINK_CHECK,
    ROOT / "node_modules/vitest/dist/cli.js",
    ROOT / "node_modules/vite/dist/node/index.js",
    ROOT / "node_modules/esbuild/lib/main.js",
    ROOT / "node_modules/@esbuild/linux-x64/bin/esbuild",
    ROOT / "node_modules/rollup/dist/native.js",
    ROOT / "node_modules/@rollup/rollup-linux-x64-gnu/rollup.linux-x64-gnu.node",
)
TS_INPUTS = (
    TS_TEST,
    ROOT / "server/lib/wsf/index.ts",
    ROOT / "vitest.config.ts",
    ROOT / "package.json",
    ROOT / "tsconfig.json",
)
PINNED_INPUTS = (*VALIDATOR_INPUTS, *MODIFIED_RUST_INPUTS, *TS_INPUTS)
PINNED_HASHES = (
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "39db22f579acf5639bbb17a261408debbde03f4692c0c439e77e7f13aeba74d6",
    "cce7a03b6f3ae95a34441b4d5ac320af4582da969ae5c6c0cee1f4cbf0b6d8f2",
    "2a6847ce2b94eb8a30f78b119ae9ddcea2bcade66338f1a404df29fcb6f47885",
    "068842fdf5dfc2667ed9db1ee4147230e557ee445b7808cb5a1a884953179264",
    "ee602f2f62b491b167feab61b6b62aaf4be57d14c5e5ae4f6314168d46866103",
    "b88bc16eb6b890e8ab25a7eee3485b4a3b26ff28af9d540dd31b8ec6c9dbb0c8",
    "bd388cea93d2f6554bd9898d3be5aad868bc3dccfca47388a2092e29068f7283",
    "3f6680590bb474e6f3ce3cb86c0b7ff18acccf393a36c48c82e67fdca470ed19",
    "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    "b49f0d463c34c828529f5e5e48cd3f44393a45988d05c133c30c9419f6863992",
    "0b7f8d79e811d3a3e5a59be2bab617e4e1714a30ef8c32cafba33140750396d5",
    "91ae0c0977dd1d84d35e2a0d72705b8c4fc1eb2d2a74f3e1c7864346c4f9499d",
    "007ba058afa65f3716cc4c2dd22a43be4276efc186ed377f1c6df6299c82ad9f",
    "15ba68b8ec4da5eaff919643def2972ef72ff9fb1003683e4053ba0848b402ba",
    "dc79f9afc6c68f2d473a1826f4ac59a420e40b39b9363f00ece47c572b75ac33",
    "e3f5dde5a4f938b96be1f10d5d98f7a04216f9cb049ecbc5e5237ff35863dc4c",
    "fd3f30193d3ba2b9a4e957b55c0479a6b2f342d80709700211eafd9d7b3d54bb",
    "5376b7c4f670b009fa64a7508d03dcb4cafb7d77a44a041dfa9bc9fc2e867d71",
    "0c0bc1230be45b4e1e5cb8fd13a609422e6bfb11a555cf68659b6b1c031047b2",
    "693a8a370d49647c978150e129b7acd3b494455305803fb55f91384ec3308a46",
    "4d51a96f2bf640f920a99042c60c54f3fcde25f2b08502f40d9b9cccaeaf66e8",
    "04de827efca45e33c22f72901f756ccd5d134292003cb91e90263e401db03760",
    "237f3e5aa7d86601c8d66a5f646f0ef93053ce09b3f103ad1eabfd030bff814a",
    "4e9399a4d93bdcd4f097aa29d6eadb35c9f776633dc3a76c92e19e6e8bea862f",
    "fd4c1629ea161ef110310cdb890cc31c20e22521c94a113cb1f50ccfa038ef0a",
    "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
)
PINNED = dict(zip(PINNED_INPUTS, PINNED_HASHES, strict=True))

FOCUSED_TESTS = (
    ("wsf_short_refresh::tests::", 16),
    ("wsf_scheduled_forecast::tests::", 9),
    ("wsf_short_refresh_async_effects::tests::", 2),
    ("current_scheduler_job_sink::tests::admitted_exact_", 7),
    (
        "current_scheduler_job_sink::tests::startup_children_tests::admitted_exact_",
        8,
    ),
)
CACHE_MOUNTS = (
    ROOT / "node_modules/.vite",
    ROOT / "node_modules/.vite-temp",
    ROOT / ".vitest",
    ROOT / ".vitest-cache",
)


def digest(path: Path) -> str:
    """Hash one exact helper, compiler, source, or test input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def admitted_configuration() -> tuple[dict[str, object], ...]:
    """Load the accepted admitted-short and public-wire helper graphs."""
    admitted = runpy.run_path(str(ADMITTED_CHECK), run_name="short_admitted_graph")
    wire = runpy.run_path(str(WIRE_CHECK), run_name="short_wire_graph")
    sink = runpy.run_path(str(SINK_CHECK), run_name="short_sink_graph")
    batch, pipeline, held_modules = wire["run_configuration"]()
    return admitted, wire, sink, batch, pipeline, held_modules


def verify_pins() -> None:
    """Reject direct drift and revalidate all three accepted ancestries."""
    # an incomplete freeze cannot authorize compiler or test execution
    if len(PINNED) != len(PINNED_INPUTS):
        raise RuntimeError("async short checker pins are not frozen")
    # direct tools and modified composition owners must remain exact
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed rather than updating evidence implicitly
        if actual != expected:
            raise RuntimeError(f"changed async short input: {path}; got {actual}")
    admitted, wire, sink, batch, _, _ = admitted_configuration()
    wire["verify_pins"]()
    batch["verify_ancestry"]()
    admitted["verify_tide_source_pins"]()
    # the admitted graph owns additional compiler and adapter tool pins
    for path, expected in sink["TOOL_HASHES"].items():
        actual = digest(path)
        # a replaced admitted tool invalidates the combined graph
        if actual != expected:
            raise RuntimeError(f"changed admitted tool: {path}; got {actual}")
    capacity = runpy.run_path(str(CAPACITY_CHECK), run_name="short_capacity_pins")
    vessel = runpy.run_path(str(VESSEL_CHECK), run_name="short_vessel_pins")
    capacity["verify_pins"]()
    vessel["verify_pins"]()


def run(*command: object) -> str:
    """Run one bounded compiler, linter, or source test command."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                "CI": "1",
                "FORCE_COLOR": "0",
                "HOME": "/nonexistent",
                "LC_ALL": "C",
                "NODE_DISABLE_COMPILE_CACHE": "1",
                "NODE_ENV": "test",
                "NO_COLOR": "1",
                "PATH": f"{NODE.parent}:/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE": "1",
                "TMPDIR": "/dev/shm",
                "TZ": "UTC",
                "VITE_CONFIG_NATIVE_IGNORE_WARNING": "true",
            },
            stderr=subprocess.STDOUT,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.output) from error


def compile_dependencies(scratch: Path) -> tuple[str | Path, ...]:
    """Compile accepted tide dependencies plus decoded-JSON support crates."""
    admitted, _, _, _, _, _ = admitted_configuration()
    dependencies = admitted["compile_tide_rlibs"](run, RUST, scratch)
    number = scratch / "libjs_number_text.rlib"
    json_text = scratch / "libjs_json_text.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_number_text",
        "--crate-type=rlib",
        "-Dwarnings",
        SPIKES / "js_number_text.rs",
        "-o",
        number,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_json_text",
        "--crate-type=rlib",
        "-Dwarnings",
        "--extern",
        f"js_number_text={number}",
        SPIKES / "js_json_text.rs",
        "-o",
        json_text,
    )
    return (
        *dependencies,
        "--extern",
        f"js_number_text={number}",
        "--extern",
        f"js_json_text={json_text}",
    )


def compose_test_sources(scratch: Path, sink: dict[str, object]) -> Path:
    """Attach accepted startup and exact-short tests to the actual sink owner."""
    combined_startup = scratch / "wsf_admitted_startup_children_tests.rs"
    combined_sink_tests = scratch / "current_scheduler_job_sink_tests.rs"
    copied_sink = scratch / "current_scheduler_job_sink.rs"
    combined_startup.write_text(
        (JOBS / "wsf_admitted_startup_children_tests.rs").read_text(encoding="utf-8")
        + "\n"
        + (JOBS / "wsf_admitted_exact_startup_tests.rs").read_text(encoding="utf-8"),
        encoding="utf-8",
    )
    sink_tests = (JOBS / "current_scheduler_job_sink_tests.rs").read_text(
        encoding="utf-8"
    )
    startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
    # the generated test composition must replace one exact include boundary
    if sink_tests.count(startup_include) != 1:
        raise RuntimeError("scheduler startup test include boundary drifted")
    sink_tests = sink_tests.replace(startup_include, f'#[path = r"{combined_startup}"]')
    combined_sink_tests.write_text(
        sink_tests
        + "\n"
        + (JOBS / "wsf_admitted_exact_short_tests.rs").read_text(encoding="utf-8"),
        encoding="utf-8",
    )
    sink_source = (JOBS / "current_scheduler_job_sink.rs").read_text(encoding="utf-8")
    sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
    # retain the actual sink implementation while redirecting only its test module
    if sink_source.count(sink_include) != 1:
        raise RuntimeError("scheduler sink test include boundary drifted")
    copied_sink.write_text(
        sink_source.replace(sink_include, f'#[path = r"{combined_sink_tests}"]'),
        encoding="utf-8",
    )
    return copied_sink


def harness_text(scratch: Path) -> str:
    """Compose admitted, provider, cache, SQL, and forecast owners as one crate."""
    admitted, _, sink, _, _, held_modules = admitted_configuration()
    capacity = runpy.run_path(str(CAPACITY_CHECK), run_name="short_capacity_graph")
    vessel = runpy.run_path(str(VESSEL_CHECK), run_name="short_vessel_graph")
    modules = tuple(
        dict.fromkeys(
            (
                *held_modules,
                *admitted["ADMITTED_MODULES"],
                *capacity["broad_modules"](),
                *capacity["ADDED_JOB_MODULES"],
                *vessel["RUST_MODULES"],
                "wsf_short_refresh_async_effects",
                "openai_camera_refresh",
            )
        )
    )
    copied_sink = compose_test_sources(scratch, sink)
    admin_contract = scratch / "admin_operation_name.rs"
    admin_contract.write_text(
        sink["extract_admin_operation_contract"](
            (API / "admin_operations_route.rs").read_text(encoding="utf-8")
        ),
        encoding="utf-8",
    )
    lines = [
        "#![forbid(unsafe_code)]",
        (
            '#![expect(clippy::duplicate_mod, reason = "pinned owners independently '
            'include accepted scalar helpers")]'
        ),
        f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod contract;',
        f'#[path = r"{SRC / "ssr/pacific_projection.rs"}"] pub mod pacific_projection;',
    ]
    # expose every actual job owner at the root used by admitted tests
    for module in modules:
        source = (
            copied_sink
            if module == "current_scheduler_job_sink"
            else JOBS / f"{module}.rs"
        )
        lines.append(f'#[path = r"{source}"] pub mod {module};')
    reexports = ", ".join(modules)
    lines.extend(("pub mod jobs {", f"pub use crate::{{{reexports}}};", "}"))
    lines.extend(
        (
            "pub mod api {",
            f'#[path = r"{admin_contract}"] pub mod admin_operations_route;',
        )
    )
    lines.extend(("}", "pub mod persistence {"))
    lines.append(
        f'#[path = r"{PERSISTENCE / "admin_operation_sql.rs"}"] pub mod admin_operation_sql;'
    )
    # keep the two capacity SQL adapters in their production namespace
    for module in PERSISTENCE_MODULES:
        lines.append(f'#[path = r"{PERSISTENCE / f"{module}.rs"}"] pub mod {module};')
    lines.extend(("}", ""))
    return "\n".join(lines)


def run_typescript_test() -> None:
    """Run the actual mocked WSF refresh source suite without live effects."""
    output = run(
        NODE,
        VITEST,
        "run",
        TS_TEST,
        "--no-file-parallelism",
        "--maxWorkers",
        "1",
    )
    plain = re.sub(r"\x1b\[[0-9;]*m", "", output)
    # an empty or reshaped suite is not source regression evidence
    if "Test Files  1 passed (1)" not in plain or "Tests  8 passed (8)" not in plain:
        raise RuntimeError(f"unexpected WSF refresh Vitest result:\n{plain}")


def run_rust_checks() -> None:
    """Compile the combined graph and run focused tests in two profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-short-refresh-async-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(scratch), encoding="utf-8")
        dependencies = compile_dependencies(scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "short-refresh-async.rmeta",
        )
        # identical focused behavior must pass in debug and optimized builds
        for profile in ("0", "3"):
            binary = scratch / f"short-refresh-async-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # execute only admission, foreground, background, and custody slices
            for test_filter, expected in FOCUSED_TESTS:
                output = run(binary, test_filter, "--test-threads=1")
                marker = f"test result: ok. {expected} passed; 0 failed"
                # a missing or partial filter is not completion evidence
                if marker not in output:
                    raise RuntimeError(output)


def check() -> None:
    """Run ancestry, source, formatting, lint, and two-profile verification."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *MODIFIED_RUST_INPUTS)
    run_typescript_test()
    run_rust_checks()
    total = sum(count for _, count in FOCUSED_TESTS)
    print(
        "WSF admitted async short refresh: 8 actual TypeScript tests and "
        f"{total} focused Rust tests passed in debug and optimized profiles"
    )


def isolated_command() -> list[str]:
    """Build the read-only no-network command with volatile test caches."""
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
        "/tmp",
        "--tmpfs",
        "/dev/shm",
    ]
    # keep every Vite/Vitest cache volatile inside the read-only workspace
    for cache in CACHE_MOUNTS:
        command.extend(("--tmpfs", str(cache)))
    command.extend(
        (
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "CI=1",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "NODE_ENV=test",
            "PATH=/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            "TZ=UTC",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            str(Path(__file__).resolve()),
        )
    )
    return command


if __name__ == "__main__":
    verify_pins()
    created: list[Path] = []
    # bwrap requires mount points before installing the read-only root
    for cache in CACHE_MOUNTS:
        # preserve every cache directory that predates this invocation
        if not cache.exists():
            cache.mkdir()
            created.append(cache)
    try:
        subprocess.run(isolated_command(), check=True, env=os.environ.copy())
    finally:
        # remove only empty mount points created by this invocation
        for cache in reversed(created):
            cache.rmdir()
    verify_pins()
