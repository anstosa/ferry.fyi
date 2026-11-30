#!/usr/bin/env python3
"""check optional PostgreSQL projections against actual TypeScript and Sequelize."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "node_modules/prettier/package.json": "8cb38508278b3e618eb0fc3df5425c48db1f66202b58cfd430f84bb9dc6a9903",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "node_modules/sequelize/lib/index.js": "5c45f693e19670bb5025f800aeadd67d803f5e51fb2e9244dafc387bfb123b38",
    ROOT
    / "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    ROOT
    / "node_modules/sequelize/lib/data-types.js": "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-interface.js": "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    ROOT
    / "node_modules/sequelize/lib/dialects/postgres/connection-manager.js": "9977ac5dbb7288da27211e401da12a13a6096139907d9abaac19b9ea5252885a",
    ROOT
    / "node_modules/sequelize/lib/dialects/postgres/data-types.js": "d0a104fb9354226c7374c6abf55ea6c10f989fa8c16d448ae0e4545e4c76aefa",
    ROOT
    / "node_modules/pg/package.json": "b1e53333a3d0c2c47c49a5cb919d221135dc03145df740925b899bc2baacc435",
    ROOT
    / "node_modules/pg/lib/index.js": "3fad6e6d3d976edbabe0cbc9e1d39f4340bcb719bbbb186a0d3a24f3dbd4a94c",
    ROOT
    / "node_modules/pg/lib/defaults.js": "d91c22d082ec974f9f878a71e8d9d56a7e5fa9a711cc63f32522b43f5e9169d4",
    ROOT
    / "node_modules/pg-types/package.json": "3ec0293cb38cc8d9475e3eb32ac5f19d195bf9fccc8b19a0714e6ecd6e7c2cf0",
    ROOT
    / "node_modules/pg-types/index.js": "ece6d549270ba55d08126b10c9997324d808ee828ef00dad236e84e54d9d556d",
    ROOT
    / "node_modules/pg-types/lib/textParsers.js": "bd811a530000508b6b90c1db462078e122f0404769d73f57ad41fe90aca159bd",
    ROOT
    / "server/lib/demandCalendar.ts": "a94c36a7901cfb3852326b4123a0671d4acc10a2dde94fac76cfff9c649316ec",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "server/lib/forecastDaypart.ts": "70e7a1e9a6ac5ade6f92baf91fa31496a694c15db0ce4581dc291924212f1aca",
    ROOT
    / "server/models/DemandEvent.ts": "c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798",
    ROOT
    / "server/models/ForecastCalibration.ts": "76c27833ccb099f6fb36e9131cdb77891d1f882d30a418bfc72ec0661fb17d07",
    ROOT
    / "server/migrations/20260704000300-create-demand-events-and-forecast-calibrations.js": "2dd3ec211a8ab06171127cacb84c6a941f4dbd911bc348dbd46d3a004950987b",
    ROOT
    / "server/migrations/20260704000500-add-forecast-calibration-daypart.js": "1da67ead1852781c91be120c206873ac48581fed68012e0a2e42b07362e25948",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    JOBS
    / "forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    JOBS
    / "forecast_source_demand_calendar.rs": "de3b855a13204d865e86c39d80e7cb67dbbfefab8a2d36a9e51277526b385f43",
    JOBS
    / "forecast_schedule_read_prepare.rs": "56ac3c6fb4f5fbceb74c9695dce28ff6366bb8821c36b44e03037a83631e5316",
    JOBS
    / "forecast_postgres_optional_rows.rs": "b0266a8fd06230387cc155198613088be403f0e5460c0a1be0318d391e04bb62",
    JOBS
    / "forecast_postgres_optional_rows_tests.rs": "8417d3f101a582e96422404038f48aebbc88ae0a31cb87dfe5b18cf1fd18f945",
    JOBS
    / "forecast_postgres_optional_rows_node_fixture.cjs": "ca67a6822c901675ae7463a40f17813cd1bd5a13f8303ddca19b70b4398ac792",
}


def verify_pins() -> None:
    """reject replaced tools or source evidence before executing either oracle."""
    # verify every reviewed file by content rather than path identity
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop at the first artifact outside the reviewed evidence set
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")


def run(
    scratch: Path, *command: object, environment: dict[str, str] | None = None
) -> str:
    """run one command with read-only mounts, no network and tmpfs outputs."""
    arguments = [str(value) for value in command]
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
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
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
    ]
    bounded_environment = {
        "HOME": "/nonexistent",
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "PATH": f"{RUST}:/usr/bin:/bin",
        "RUST_BACKTRACE": "0",
        "TMPDIR": str(scratch),
        "TZ": "America/Los_Angeles",
    }
    completed = subprocess.run(
        [
            *isolated,
            *(
                f"{key}={value}"
                for key, value in (environment or bounded_environment).items()
            ),
            *arguments,
        ],
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics from the first isolated failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_protocol(output: str) -> str:
    """extract the one unique marker-delimited Rust comparison protocol."""
    begin = "forecast postgres optional rows oracle begin"
    end = "forecast postgres optional rows oracle end"
    # duplicated or missing markers invalidate the closed oracle run
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"optional-row oracle markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """reject ambient dependencies, fallback values and changed public boundaries."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "std::env",
        "std::fs",
        "std::net",
        "std::process",
        "tokio",
        "serde",
        "unsafe",
        "42P01",
        "unwrap_or",
        ".sort(",
        ".sort_by(",
    )
    # reject ambient I/O, packages and fallback/order changes in the pure decoder
    for snippet in forbidden:
        # source rows must remain the only decoder input authority
        if snippet in text:
            raise RuntimeError(f"optional-row decoder crossed its boundary: {snippet}")
    required = (
        "pub struct ForecastPostgresDemandRow",
        "pub struct ForecastPostgresCalibrationRow",
        "pub struct ForecastPostgresCountRow",
        "pub struct ForecastPostgresRangeRow",
        "pub enum ForecastPostgresAggregateKind",
        "pub enum ForecastPostgresOptionalError",
        "pub fn decode_forecast_postgres_demand_rows",
        "pub fn decode_forecast_postgres_calibration_rows",
        "pub fn decode_forecast_postgres_history_count",
        "pub fn decode_forecast_postgres_history_minimum",
        "pub fn decode_forecast_postgres_history_maximum",
        "observed: rows.len()",
        "value: Some(row.full_bias)",
        "Ok(row.count as f64)",
        "Ok(row.value.map(f64::from))",
    )
    # require all typed projections and exact numeric/cardinality boundaries
    for snippet in required:
        # the first missing boundary invalidates transport integration
        if snippet not in text:
            raise RuntimeError(f"optional-row decoder invariant drifted: {snippet}")


def harness_source() -> str:
    """return the narrow actual-ancestry crate used for both build profiles."""
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    candidates = JOBS / "forecast_historical_candidates.rs"
    demand = JOBS / "forecast_source_demand_calendar.rs"
    schedule_read = JOBS / "forecast_schedule_read_prepare.rs"
    source = JOBS / "forecast_postgres_optional_rows.rs"
    return (
        "#![forbid(unsafe_code)]\n"
        "pub mod contract {\n"
        f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
        "    pub use generated_schedule::*;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{candidates}"] pub mod forecast_historical_candidates;\n'
        f'    #[path = r"{demand}"] pub mod forecast_source_demand_calendar;\n'
        f'    #[path = r"{schedule_read}"] pub mod forecast_schedule_read_prepare;\n'
        f'    #[path = r"{source}"] pub mod forecast_postgres_optional_rows;\n'
        "}\n"
    )


def main() -> None:
    """lint, compile and compare all closed vectors in debug and optimized builds."""
    verify_pins()
    source = JOBS / "forecast_postgres_optional_rows.rs"
    tests = JOBS / "forecast_postgres_optional_rows_tests.rs"
    fixture = JOBS / "forecast_postgres_optional_rows_node_fixture.cjs"
    verify_source_shape(source)

    # keep every compiler and oracle output on the approved memory-backed mount
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-postgres-optional-"
    ) as directory:
        scratch = Path(directory)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(scratch, RUFF, "format", "--check", "--no-cache", __file__)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", source, tests)
        run(scratch, NODE, "--check", fixture)
        run(scratch, NODE, PRETTIER, "--check", fixture)

        harness = scratch / "forecast_postgres_optional_rows_harness.rs"
        harness.write_text(harness_source(), encoding="utf-8")
        common_flags = ["--edition=2024", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            "--crate-type=lib",
            *common_flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_postgres_optional_rows.rmeta",
        )
        test_flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            *test_flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_postgres_optional_rows_test.rmeta",
        )

        debug_binary = scratch / "forecast-postgres-optional-debug"
        optimized_binary = scratch / "forecast-postgres-optional-optimized"
        run(scratch, RUST / "rustc", *test_flags, "-o", debug_binary)
        run(scratch, RUST / "rustc", *test_flags, "-O", "-o", optimized_binary)
        oracle_arguments = [
            "jobs::forecast_postgres_optional_rows::tests::",
            "--nocapture",
            "--test-threads=1",
        ]
        debug_output = run(scratch, debug_binary, *oracle_arguments)
        optimized_output = run(scratch, optimized_binary, *oracle_arguments)
        # pin the complete focused test count rather than accepting an empty filter
        for label, output in (("debug", debug_output), ("optimized", optimized_output)):
            # both cardinality and differential tests must execute
            if "2 passed; 0 failed" not in output:
                raise RuntimeError(f"{label} optional-row tests incomplete:\n{output}")
        debug_protocol = extract_protocol(debug_output)
        optimized_protocol = extract_protocol(optimized_output)
        # optimization must not alter ordering or any binary64 result
        if debug_protocol != optimized_protocol:
            raise RuntimeError("optimized optional-row protocol drifted from debug")
        node_protocol = run(scratch, NODE, fixture).strip()

    # require exact row order, enum identity and binary64 payloads
    if not node_protocol or node_protocol != debug_protocol:
        raise RuntimeError(
            "forecast PostgreSQL optional-row differential mismatch\n"
            f"--- actual TypeScript/Sequelize ---\n{node_protocol}\n"
            f"--- Rust ---\n{debug_protocol}\n"
        )
    observations = len(node_protocol.splitlines())
    # demand, calibration and independent aggregate observations are all mandatory
    if observations != 3:
        raise RuntimeError(f"unexpected optional-row observation count: {observations}")
    verify_pins()
    print(
        "forecast PostgreSQL optional rows: 3 actual TypeScript/Sequelize "
        "observations matched debug and optimized Rust"
    )
    print("forecast PostgreSQL optional rows: 2 focused Rust tests passed per profile")
    print("forecast PostgreSQL optional rows: clippy and format checks passed")
    print(
        "forecast PostgreSQL optional rows: read-only mounts, no network, tmpfs outputs"
    )


# execute only as the bounded command-line checker
if __name__ == "__main__":
    main()
