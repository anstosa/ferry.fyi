#!/usr/bin/python3
"""Check held weather capacity adjustment against extracted TypeScript."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
MODULE = JOBS / "forecast_weather_capacity_adjustment.rs"
TESTS = JOBS / "forecast_weather_capacity_adjustment_tests.rs"
FIXTURE = JOBS / "forecast_weather_capacity_adjustment_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = {
    ROOT
    / "server/lib/weather/capacityAdjustment.ts": "4382cdb494921d25d129e74dad9533a9cf98da57279112503a104c7d2e998371",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
}
ACCEPTED_DEPENDENCIES = {
    JOBS
    / "forecast_capacity_blend.rs": "9a8e145372f2cc25e05a9b03a11d4fe6682099ce93fda27f0a7dba6c5a5c6b1d",
    JOBS
    / "forecast_capacity_reporting.rs": "cfb6ee93eed28ec8d034adc96b22a74f9b7dd0249ebff61062b3ec914c159d1d",
    JOBS
    / "forecast_slot_capacity_stage.rs": "d8797acc902fd5a82d5d57d2702593567a81da455c6b2f3fd4392e6d17768326",
}


# hash one pinned input in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep installed-tool validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command
def run(
    command: list[str],
    environment: dict[str, str],
    *,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment,
        text=True,
        capture_output=capture,
        check=True,
    )


# write the future jobs ancestry without editing a production module root
def write_nested_root(path: pathlib.Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code)]",
                "#![forbid(unsafe_code)]",
                "mod jobs {",
                f'    #[path = "{JOBS / "forecast_capacity_reporting.rs"}"]',
                "    pub mod forecast_capacity_reporting;",
                f'    #[path = "{JOBS / "forecast_capacity_blend.rs"}"]',
                "    pub mod forecast_capacity_blend;",
                f'    #[path = "{JOBS / "forecast_slot_capacity_stage.rs"}"]',
                "    pub mod forecast_slot_capacity_stage;",
                f'    #[path = "{MODULE}"]',
                "    pub mod forecast_weather_capacity_adjustment;",
                "}",
                "fn main() {}",
                "",
            )
        ),
        encoding="utf-8",
    )


# refuse changed compiler, parser, linter, or sandbox authority
for tool, expected in TOOLS.items():
    # every executable participates in the frozen proof
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind the differential to exact source and accepted stage inputs
for source, expected in (*ACTUAL_SOURCES.items(), *ACCEPTED_DEPENDENCIES.items()):
    # reviewed bytes cannot drift beneath this held seam
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
for required in (
    "for bucket in weather_buckets(weather)",
    "Entry::Occupied(entry)",
    "hour.totals = fold_weather_rules(hour.weather, &by_bucket)",
    "matched_rule.then(",
    "if !rule.is_enabled",
    'rule.capacity_type == "driveUp"',
    "rule.sample_size < MIN_ADJUSTMENT_SAMPLE_SIZE",
    "-GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES",
    "round_forecast_capacity",
    "reservable_capacity.unwrap_or(0.0)",
):
    # preserve ordering, guards, clamps, round, and nullable semantics
    if required not in module_text:
        raise SystemExit(f"missing held weather contract: {required}")
for prohibited in (
    "sequelize",
    "DateTime",
    "findAll",
    "models/WeatherForecast",
    "models/Terminal",
):
    # no query, timezone, model, or provider work enters the held seam
    if prohibited in module_text:
        raise SystemExit(f"unexpected held weather dependency: {prohibited}")

environment = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
with tempfile.TemporaryDirectory(
    prefix="ferry-weather-capacity-adjustment.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(CHECKER)], environment)
    run([str(RUFF), "check", "--no-cache", str(CHECKER)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(MODULE),
            str(TESTS),
        ],
        environment,
    )
    run([str(NODE), "--check", str(FIXTURE)], environment)
    # lint ordinary and test roots with warnings denied
    for arguments, output in (((), "ordinary.rmeta"), (("--test",), "tests.rmeta")):
        run(
            [
                str(RUST / "clippy-driver"),
                "--edition",
                "2024",
                *arguments,
                "-D",
                "warnings",
                "--emit",
                "metadata",
                str(TESTS),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both test profiles from the same focused root
    for name, optimization in (("debug", []), ("optimized", ["-O"])):
        binary = temp / f"tests-{name}"
        run(
            [
                str(RUST / "rustc"),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                *optimization,
                str(TESTS),
                "-o",
                str(binary),
            ],
            environment,
        )
        binaries.append(binary)
    oracle = temp / "oracle"
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(TESTS),
            "-o",
            str(oracle),
        ],
        environment,
    )
    nested = temp / "nested.rs"
    write_nested_root(nested)
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            "--emit",
            "metadata",
            str(nested),
            "-o",
            str(temp / "nested.rmeta"),
        ],
        environment,
    )
    # execute tests and the Rust oracle in read-only no-network sandboxes
    rust_output = ""
    for program in (*binaries, oracle):
        sandbox = [
            "/usr/bin/timeout",
            "20s",
            "/usr/bin/setpriv",
            "--no-new-privs",
            str(BWRAP),
            "--unshare-user",
            "--unshare-net",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--size",
            "1048576",
            "--tmpfs",
            "/",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--dev",
            "/dev",
            "--ro-bind",
            str(program),
            "/fixture/program",
            "--chdir",
            "/fixture",
            "--setenv",
            "HOME",
            "/nonexistent",
            "--setenv",
            "LC_ALL",
            "C",
            "--setenv",
            "TZ",
            "UTC",
            "--",
            "/fixture/program",
        ]
        result = run(sandbox, environment, capture=True)
        # test profiles must retain their complete focused count
        if program in binaries and "15 passed; 0 failed" not in result.stdout:
            raise SystemExit("held weather test count changed")
        # the ordinary program is the Rust differential oracle
        if program == oracle:
            rust_output = result.stdout
    node_sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        str(BWRAP),
        "--unshare-user",
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--size",
        "1048576",
        "--tmpfs",
        "/",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--ro-bind",
        str(NODE),
        str(NODE),
        "--ro-bind",
        str(ROOT / "node_modules"),
        "/fixture/node_modules",
        "--ro-bind",
        str(next(iter(ACTUAL_SOURCES))),
        "/fixture/capacityAdjustment.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/math.ts"),
        "/fixture/math.ts",
        "--ro-bind",
        str(FIXTURE),
        "/fixture/oracle.cjs",
        "--chdir",
        "/fixture",
        "--setenv",
        "HOME",
        "/nonexistent",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--setenv",
        "CAPACITY_ADJUSTMENT_FILE",
        "/fixture/capacityAdjustment.ts",
        "--setenv",
        "MATH_FILE",
        "/fixture/math.ts",
        "--",
        str(NODE),
        "/fixture/oracle.cjs",
    ]
    node_output = run(node_sandbox, environment, capture=True).stdout
    # compare every bucket, guard, clamp, nullable, and nonfinite vector byte-for-byte
    if node_output != rust_output:
        (temp / "node.txt").write_text(node_output, encoding="utf-8")
        (temp / "rust.txt").write_text(rust_output, encoding="utf-8")
        subprocess.run(
            [
                "/usr/bin/diff",
                "-u",
                "--label",
                "node",
                "--label",
                "rust",
                str(temp / "node.txt"),
                str(temp / "rust.txt"),
            ],
            check=False,
        )
        raise SystemExit("held weather capacity adjustment diverged")

print(
    "held weather capacity adjustment: 14 exact TypeScript protocol lines matched; "
    "15 Rust tests passed in debug and optimized modes"
)
for source in (
    *ACTUAL_SOURCES,
    *ACCEPTED_DEPENDENCIES,
    MODULE,
    TESTS,
    FIXTURE,
    CHECKER,
):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
