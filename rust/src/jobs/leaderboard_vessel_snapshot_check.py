#!/usr/bin/env python3
"""Verify held leaderboard vessel snapshots without a database or network."""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PERSISTENCE = ROOT / "rust/src/persistence"
SPIKES = ROOT / "rust/spikes"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
VITEST = ROOT / "node_modules/vitest/vitest.mjs"

ROW = JOBS / "leaderboard_vessel_snapshot_row.rs"
INGESTION = JOBS / "leaderboard_vessel_snapshot_ingestion.rs"
INGESTION_TESTS = JOBS / "leaderboard_vessel_snapshot_ingestion_tests.rs"
SQL = PERSISTENCE / "leaderboard_vessel_snapshot_sql.rs"
TS_SOURCE = ROOT / "server/services/leaderboardVesselSnapshotIngestion.ts"
TS_TEST = ROOT / "tests/server/leaderboard-vessel-snapshots.test.ts"
MIGRATION = (
    ROOT
    / "server/migrations/20260817000500-create-leaderboard-vessel-verification-snapshots.js"
)

RUST_MODULES = (
    ("wsf_schedule_pair_refresh", JOBS / "wsf_schedule_pair_refresh.rs"),
    ("wsf_capacity_refresh", JOBS / "wsf_capacity_refresh.rs"),
    ("wsf_json_shape", JOBS / "wsf_json_shape.rs"),
    ("wsf_short_refresh_json", JOBS / "wsf_short_refresh_json.rs"),
    ("leaderboard_vessel_snapshot_row", ROW),
    ("leaderboard_vessel_snapshot_ingestion", INGESTION),
)
RUST_INPUTS = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    *(path for _, path in RUST_MODULES),
    INGESTION_TESTS,
    SQL,
)
TS_INPUTS = (
    TS_SOURCE,
    TS_TEST,
    MIGRATION,
    ROOT / "shared/contracts/leaderboards.ts",
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/lib/leaderboards.ts",
    ROOT / "vitest.config.ts",
    ROOT / "package.json",
    ROOT / "tsconfig.json",
)

PINNED = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    VITEST: "39db22f579acf5639bbb17a261408debbde03f4692c0c439e77e7f13aeba74d6",
    ROOT
    / "node_modules/vitest/dist/cli.js": "bd388cea93d2f6554bd9898d3be5aad868bc3dccfca47388a2092e29068f7283",
    ROOT
    / "node_modules/vite/dist/node/index.js": "3f6680590bb474e6f3ce3cb86c0b7ff18acccf393a36c48c82e67fdca470ed19",
    ROOT
    / "node_modules/esbuild/lib/main.js": "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    ROOT
    / "node_modules/@esbuild/linux-x64/bin/esbuild": "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    ROOT
    / "node_modules/rollup/dist/native.js": "b49f0d463c34c828529f5e5e48cd3f44393a45988d05c133c30c9419f6863992",
    ROOT
    / "node_modules/@rollup/rollup-linux-x64-gnu/rollup.linux-x64-gnu.node": "0b7f8d79e811d3a3e5a59be2bab617e4e1714a30ef8c32cafba33140750396d5",
    RUST_INPUTS[0]: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    RUST_INPUTS[1]: "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    RUST_INPUTS[2]: "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    RUST_INPUTS[3]: "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    RUST_INPUTS[4]: "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    RUST_INPUTS[5]: "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    ROW: "604041c4e30f615d09c6fcbc8711835f9eb4677560dc947082a0413d642f5ffd",
    INGESTION: "108902c81e4a508117bf625e4c16a2065937977925867fc45efa1522aa7d028c",
    INGESTION_TESTS: "89c9e9675bec8803beeaa9376b74ab87e5775630a63b6376094691c448c6d1b5",
    SQL: "a03d1badc3faba2d7a3248f92d65b9eab62e309b38c03b0ce1a836f9d3154e34",
    TS_SOURCE: "ee2431b6bf66855b4f83cd1dc708775fa6c3c30175d054a1ad82eb3cafb0cb86",
    TS_TEST: "48ba1faa1df9735e6a267297085a5cb18ed350e49d1943ea8df58e858cfcb6bc",
    MIGRATION: "b0035e3784ec940f78468416bf099f460740610ae4e6ac521cf56d0f239c439a",
    TS_INPUTS[3]: "194e4f8642ebe0f0513b406fd5cabe48fcb5f23bbec6b3caee01f2a4a4dbceea",
    TS_INPUTS[4]: "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    TS_INPUTS[5]: "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    TS_INPUTS[6]: "fd4c1629ea161ef110310cdb890cc31c20e22521c94a113cb1f50ccfa038ef0a",
    TS_INPUTS[7]: "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    TS_INPUTS[8]: "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
}

SQL_CONSTANTS = {
    "deployment": "LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL",
    "prune": "LEADERBOARD_VESSEL_SNAPSHOT_PRUNE_SQL",
    "upsert": "LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL",
    "global": "LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL",
    "sailing": "LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL",
}
UPSERT_BINDS = (
    "vesselId",
    "sailingId",
    "minuteBucketStartMs",
    "sourceObservedAtMs",
    "receivedAtMs",
    "retainUntilMs",
    "latitude",
    "longitude",
    "isAtDock",
    "inService",
    "inMaintenance",
    "departingTerminalId",
    "arrivingTerminalId",
    "departedAtSeconds",
    "speedKnots",
    "headingDegrees",
)
CACHE_MOUNTS = (
    ROOT / "node_modules/.vite",
    ROOT / "node_modules/.vite-temp",
    ROOT / ".vitest",
    ROOT / ".vitest-cache",
)


def digest(path: Path) -> str:
    """Hash one exact compiler, source, test, or runtime input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject changed inputs before any compiler or test execution."""
    # an incomplete freeze cannot authorize execution
    if not PINNED:
        raise RuntimeError("snapshot checker pins are not frozen")
    # every executed or compiled input must retain its reviewed bytes
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed rather than silently refreshing evidence
        if actual != expected:
            raise RuntimeError(f"changed snapshot checker input: {path}; got {actual}")


def run(*command: object) -> str:
    """Run one bounded command with no ambient credentials or network state."""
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


def normalize_sql(value: str) -> str:
    """Collapse formatting while preserving every SQL token and identifier."""
    return re.sub(r"\s+", " ", value).strip()


def rust_sql_constant(source: str, name: str) -> str:
    """Extract one reviewed raw-string SQL constant by exact public name."""
    pattern = rf'pub const {re.escape(name)}: &str\s*=\s*r#"(.*?)"#;'
    match = re.search(pattern, source, re.DOTALL)
    # a missing or duplicated owner invalidates positional comparison
    if match is None or len(re.findall(pattern, source, re.DOTALL)) != 1:
        raise RuntimeError(f"missing or duplicate Rust SQL constant: {name}")
    return match.group(1)


def verify_sql_equivalence() -> None:
    """Compare all five actual TypeScript statements to positional Rust SQL."""
    typescript = TS_SOURCE.read_text(encoding="utf-8")
    rust = SQL.read_text(encoding="utf-8")
    queries = re.findall(r"db\.query\(\s*`([^`]*)`", typescript, re.DOTALL)
    # the source owns exactly deployment, prune, two coverage reads, and upsert
    if len(queries) != 5:
        raise RuntimeError(f"unexpected TypeScript snapshot SQL count: {len(queries)}")
    by_kind: dict[str, str] = {}
    for query in queries:
        normalized = normalize_sql(query)
        # classify only unambiguous statement owners
        # match the fixed query kinds without interpreting SQL
        if normalized.startswith("SELECT to_regclass"):
            kind = "deployment"
        elif normalized.startswith("DELETE FROM"):
            kind = "prune"
            normalized = normalized.replace(":nowMs", "$1")
        elif normalized.startswith("INSERT INTO"):
            kind = "upsert"
            # named source replacements become exact one-based positional binds
            for index, field in enumerate(UPSERT_BINDS, 1):
                token = f":{field}"
                if normalized.count(token) != 1:
                    raise RuntimeError(
                        f"unexpected TypeScript bind cardinality: {field}"
                    )
                normalized = normalized.replace(token, f"${index}")
        elif "global_gaps" in normalized:
            kind = "global"
        elif 'PARTITION BY "sailingId"' in normalized:
            kind = "sailing"
        else:
            raise RuntimeError(f"unclassified TypeScript snapshot SQL: {normalized}")
        # each source query kind must have one owner
        if kind in by_kind:
            raise RuntimeError(f"duplicate TypeScript snapshot SQL: {kind}")
        by_kind[kind] = normalized
    # exact normalized equality proves clauses, columns, and positional binds
    for kind, constant in SQL_CONSTANTS.items():
        expected = by_kind.get(kind)
        actual = normalize_sql(rust_sql_constant(rust, constant))
        if expected != actual:
            raise RuntimeError(
                f"snapshot SQL mismatch for {kind}:\nTypeScript: {expected}\nRust: {actual}"
            )


def compile_json_dependencies(scratch: Path) -> tuple[str | Path, ...]:
    """Compile the two pinned decoded-JSON support crates."""
    number = scratch / "libjs_number_text.rlib"
    json_text = scratch / "libjs_json_text.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_number_text",
        "--crate-type=rlib",
        "-Dwarnings",
        RUST_INPUTS[0],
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
        RUST_INPUTS[1],
        "-o",
        json_text,
    )
    return (
        "-L",
        f"dependency={scratch}",
        "--extern",
        f"js_number_text={number}",
        "--extern",
        f"js_json_text={json_text}",
    )


def harness_text() -> str:
    """Compose the actual WSF dependencies and all three snapshot modules."""
    modules = []
    # only the omitted accepted prepared schedule pool consumes tidal_scope
    for name, path in RUST_MODULES:
        if name == "wsf_schedule_pair_refresh":
            modules.append(
                '#[expect(dead_code, reason = "used by the omitted accepted prepared schedule pool")]'
            )
        modules.append(f'#[path = r"{path}"] pub mod {name};')
    job_modules = "\n".join(modules)
    return (
        "#![forbid(unsafe_code)]\n"
        "pub mod jobs {\n"
        f"{job_modules}\n"
        "}\n"
        "pub mod persistence {\n"
        f'#[path = r"{SQL}"] pub mod leaderboard_vessel_snapshot_sql;\n'
        "}\n"
    )


def run_typescript_tests() -> None:
    """Run the actual mocked-database TypeScript suite in volatile caches."""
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
    # a passing but empty or reshaped suite is not comparator evidence
    if "Tests  25 passed (25)" not in plain:
        raise RuntimeError(f"unexpected snapshot Vitest result:\n{plain}")


def check() -> None:
    """Run source, SQL, TypeScript, and two-profile Rust verification."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_INPUTS[2:])
    verify_sql_equivalence()
    run_typescript_tests()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-leaderboard-vessel-snapshot-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        dependencies = compile_json_dependencies(scratch)
        common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            *dependencies,
            harness,
        )
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "snapshot.rmeta",
        )
        # identical assertions must pass in debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"snapshot-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(binary, "--test-threads=1")
            # dependencies plus the three target modules own exactly 30 tests
            if "test result: ok. 30 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "Leaderboard vessel snapshots: 25 actual TypeScript tests, exact SQL "
        "equivalence, and 30 Rust tests passed in debug and optimized profiles"
    )


def isolated_command() -> list[str]:
    """Build the read-only no-network command with volatile repository caches."""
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
    # hide every Vitest/Vite repository cache behind an empty volatile mount
    for cache in CACHE_MOUNTS:
        command.extend(("--tmpfs", str(cache)))
    command.extend(
        (
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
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
    # bwrap requires mount points to exist before the read-only root is installed
    for cache in CACHE_MOUNTS:
        # preserve every mount point that predates this invocation
        if not cache.exists():
            cache.mkdir()
            created.append(cache)
    try:
        subprocess.run(isolated_command(), check=True, env=os.environ.copy())
    finally:
        # only empty mount points created by this invocation are removed
        for cache in reversed(created):
            cache.rmdir()
    verify_pins()
