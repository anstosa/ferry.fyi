#!/usr/bin/env python3
"""Verify held WSF physical-capacity composition without a database or network."""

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
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
LUXON = ROOT / "node_modules/luxon/build/node/luxon.js"
VITEST = ROOT / "node_modules/vitest/vitest.mjs"
ORACLE = JOBS / "wsf_capacity_group_async_node_oracle.cjs"
CAPACITY_REFRESH = JOBS / "wsf_capacity_refresh.rs"
CAPACITY_TRANSACTION = JOBS / "wsf_capacity_transaction.rs"
CAPACITY_GROUP_ASYNC = JOBS / "wsf_capacity_group_async.rs"
CAPACITY_GROUP_ASYNC_TESTS = JOBS / "wsf_capacity_group_async_tests.rs"
OBSERVATION_INSERT = PERSISTENCE / "wsf_capacity_observation_insert.rs"
CROSSING_SQL = PERSISTENCE / "wsf_capacity_crossing_sql.rs"

RUST_INPUTS = (
    CAPACITY_REFRESH,
    CAPACITY_TRANSACTION,
    CAPACITY_GROUP_ASYNC,
    CAPACITY_GROUP_ASYNC_TESTS,
    OBSERVATION_INSERT,
    CROSSING_SQL,
)
TS_TESTS = (
    ROOT / "tests/server/capacity-observations.test.ts",
    ROOT / "tests/server/capacity-observation-migration.test.ts",
    ROOT / "tests/server/crossing-capacity-reporting-migration.test.ts",
)
TS_INPUTS = (
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/projectedTiming.ts",
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/lib/wsf/updateSchedules.ts",
    ROOT / "server/lib/wsf/updateCapacity.ts",
    ROOT / "server/lib/capacityObservations.ts",
    ROOT / "server/models/CapacityObservation.ts",
    ROOT / "server/models/Crossing.ts",
    ROOT / "server/typings/wsf.ts",
    ROOT / "server/migrations/20261003000100-create-capacity-observations.js",
    ROOT / "server/migrations/20190627021500-create-crossing.js",
    ROOT / "server/migrations/20190627031529-add-total-capacity.js",
    ROOT / "server/migrations/20190630025148-add-departure-delta.js",
    ROOT / "server/migrations/20210820092348-add-indexes.js",
    ROOT / "server/migrations/20260704000100-add-crossing-vessel.js",
    ROOT
    / "server/migrations/20260704000200-add-crossing-capacity-report-updated-at.js",
    ROOT
    / "server/migrations/20260831000100-add-crossing-capacity-reporting-started-at.js",
    *TS_TESTS,
    ROOT / "vitest.config.ts",
    ROOT / "package.json",
    ROOT / "tsconfig.json",
)
SEQUELIZE_INPUTS = (
    ROOT / "node_modules/sequelize/lib/model.js",
    ROOT / "node_modules/sequelize/lib/transaction.js",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-generator/transaction.js",
)
VALIDATOR_INPUTS = (
    NODE,
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    RUFF,
    BWRAP,
    PRETTIER,
    TYPESCRIPT,
    LUXON,
    VITEST,
    ORACLE,
    ROOT / "node_modules/vitest/dist/cli.js",
    ROOT / "node_modules/vite/dist/node/index.js",
    ROOT / "node_modules/esbuild/lib/main.js",
    ROOT / "node_modules/@esbuild/linux-x64/bin/esbuild",
    ROOT / "node_modules/rollup/dist/native.js",
    ROOT / "node_modules/@rollup/rollup-linux-x64-gnu/rollup.linux-x64-gnu.node",
)
PINNED_INPUTS = (
    *VALIDATOR_INPUTS,
    *RUST_INPUTS,
    *TS_INPUTS,
    *SEQUELIZE_INPUTS,
)
PINNED_HASHES = (
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    "39db22f579acf5639bbb17a261408debbde03f4692c0c439e77e7f13aeba74d6",
    "0f61bfd89a100c4876d0cc813fba8fb50d78e154b897ef7201ccd18569d40f7c",
    "bd388cea93d2f6554bd9898d3be5aad868bc3dccfca47388a2092e29068f7283",
    "3f6680590bb474e6f3ce3cb86c0b7ff18acccf393a36c48c82e67fdca470ed19",
    "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    "b49f0d463c34c828529f5e5e48cd3f44393a45988d05c133c30c9419f6863992",
    "0b7f8d79e811d3a3e5a59be2bab617e4e1714a30ef8c32cafba33140750396d5",
    "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    "a69cb868e9564265081419ae78a322640d56a8d57dc1a61fe529901204ff6da1",
    "88d9789513d4c075fe2137a81841519b89a7bcf72a45c42cc4ec51f7aeaf10ec",
    "7341b1bc3c9c895e793e850975724a968cf9e91cb67fb032afa7b50f041c6e20",
    "d3942d13cad55f590824c5f3910bbe72c134c7a06b82e18fd944eae63f023aaf",
    "319a49270d8587be218409ea1ddcccb1899449f3eed547a1a03b2ee42d65b20a",
    "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e",
    "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2",
    "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8",
    "f85e0b99111f4417c7bc89e628980c485befc19ae87b0ace9ecf113226dfa8ab",
    "6c16e5e867e40899385e81e2dc6686e8201ed4b2fc34a32cc998175d451f7afb",
    "990666b3cc643c3ab70c7831e68ccf75968b34b1313a97d20d3a556ae0a402d1",
    "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
    "ec6f725de7765ec30bf11d6f61863843e402b0caaf0b2459c32a421763ddcd28",
    "f4d12451e6f75ff04e5548637ef947ef625a3eaeb3605caba47453ae8c7c1a57",
    "2fe3300476320a000d671a4bb03bf4906ae4e5db3ba5e3ca466ec61f2c0e3ef5",
    "233735adfac0c9e9dc7ef944f74164dbc4a225fd21ecf0f7a32478d595c47cca",
    "48ec39c82707d91459a1987f67743e09cdeec1747db7e7d46640ad456a2e0d97",
    "7a91930905fc888c83a419dc471e8920f03237eac8f1af4fe2836649968b5d71",
    "73b7e1eab53be5c62f93f13fcbaaed63808c3e81f49bde9705c9169d9d7c1dac",
    "e4e93215ead0e1048eec1935556388b7acde291b6fe39ae7fe2f238d6fed0317",
    "c866171776dac1400f308dd4e5a59643b4c6ffc907dc8fca2ce3925b891161fe",
    "ab035ebbdb6cdc5a4d10623696b37fa6ef8d78a9bf0a882c77050e56535ca5b6",
    "af268bf88b6b2068d17960da2fe1ca0b2085590d5c749bbcaceb15fa59de137c",
    "fd4c1629ea161ef110310cdb890cc31c20e22521c94a113cb1f50ccfa038ef0a",
    "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
    "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "8dd3c6765e2dcef31ac28d2974965eb3bfec35fb0b389d022b24f9852e8505af",
    "2c9b0d4b76677ef014713bf56ca71cc30fda1db966f9159d01d09e0acfc60253",
)
PINNED = dict(zip(PINNED_INPUTS, PINNED_HASHES, strict=True))

CACHE_MOUNTS = (
    ROOT / "node_modules/.vite",
    ROOT / "node_modules/.vite-temp",
    ROOT / ".vitest",
    ROOT / ".vitest-cache",
)
EXPECTED_ORACLE = (
    (
        "success\torder=request>tx:begin>bulk:wsf-direct:2>find:2>"
        "bulk:repair-derived:1>repair-sql>find:3>crossing-update:3>tx:commit>"
        "cache-repair:drive>cache-repair:reserve>publish-crossing:2>"
        "publish-vessel:2>publish-crossing:3>publish-vessel:3"
    ),
    "observations\tdirect=2:2,3\trepair=1:2\tgroup=group-id\tpoll=poll-id",
    "models\tcreated=1\tupdated=1\trepaired=1\tcached=0,0",
    ("direct-error\torder=request>tx:begin>bulk:wsf-direct:2>tx:rollback\tpublished=0"),
    (
        "crossing-error\torder=request>tx:begin>bulk:wsf-direct:2>find:2>"
        "tx:rollback\tpublished=0"
    ),
)


def digest(path: Path) -> str:
    """Hash one exact compiler, source, test, or runtime input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject changed inputs before any compiler or test execution."""
    # an incomplete freeze cannot authorize execution
    if len(PINNED) != len(PINNED_INPUTS):
        raise RuntimeError("capacity group checker pins are not frozen")
    # every executed or compiled input must retain its reviewed bytes
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed rather than silently refreshing evidence
        if actual != expected:
            raise RuntimeError(f"changed capacity group input: {path}; got {actual}")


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


def init_fields(source: str, owner: str) -> tuple[str, ...]:
    """Read exact top-level Sequelize init fields from formatted TypeScript."""
    start = source.find(f"{owner}.init(\n  {{")
    end = source.find("\n  },\n  {", start)
    # source reshaping invalidates the narrow owner extraction
    if start < 0 or end < 0:
        raise RuntimeError(f"missing Sequelize init owner: {owner}")
    return tuple(
        re.findall(r"^    ([A-Za-z][A-Za-z0-9]*):", source[start:end], re.MULTILINE)
    )


def verify_sql_source_mapping() -> None:
    """Match actual model columns to held positional SQL without a database."""
    observation_rust = OBSERVATION_INSERT.read_text(encoding="utf-8")
    observation_model = TS_INPUTS[7].read_text(encoding="utf-8")
    prefix = re.search(
        r'const INSERT_PREFIX: &str = r#"(.*?)\) VALUES "#;',
        observation_rust,
        re.DOTALL,
    )
    # the insert prefix is the sole physical observation column owner
    if prefix is None:
        raise RuntimeError("missing capacity observation INSERT prefix")
    rust_columns = tuple(re.findall(r'"([A-Za-z][A-Za-z0-9]*)"', prefix.group(1)))[1:]
    model_columns = tuple(
        field
        for field in init_fields(observation_model, "CapacityObservation")
        if field != "id"
    )
    # exact equality covers SQL column order used by every 27-value bind group
    if rust_columns != model_columns:
        raise RuntimeError(
            f"capacity observation column mismatch:\nRust: {rust_columns}\nTS: {model_columns}"
        )

    crossing_rust = CROSSING_SQL.read_text(encoding="utf-8")
    crossing_model = TS_INPUTS[8].read_text(encoding="utf-8")
    returning = re.search(
        r'const RETURNING_COLUMNS: &str = r#"(.*?)"#;', crossing_rust, re.DOTALL
    )
    # all legacy model fields must remain visible to create/update hydration
    if returning is None:
        raise RuntimeError("missing Crossing RETURNING columns")
    rust_returning = tuple(re.findall(r'"([A-Za-z][A-Za-z0-9]*)"', returning.group(1)))
    expected_returning = (
        "id",
        *init_fields(crossing_model, "Crossing"),
        "createdAt",
        "updatedAt",
    )
    # positional statements may not silently omit one actual Sequelize field
    if rust_returning != expected_returning:
        raise RuntimeError(
            f"Crossing RETURNING mismatch:\nRust: {rust_returning}\nTS: {expected_returning}"
        )


def harness_text() -> str:
    """Compose the actual capacity actor and its two physical SQL adapters."""
    return (
        "#![forbid(unsafe_code)]\n"
        "pub mod jobs {\n"
        f'#[path = r"{CAPACITY_REFRESH}"] pub mod wsf_capacity_refresh;\n'
        f'#[path = r"{CAPACITY_TRANSACTION}"] pub mod wsf_capacity_transaction;\n'
        f'#[path = r"{CAPACITY_GROUP_ASYNC}"] pub mod wsf_capacity_group_async;\n'
        "}\n"
        "pub mod persistence {\n"
        f'#[path = r"{OBSERVATION_INSERT}"] pub mod wsf_capacity_observation_insert;\n'
        f'#[path = r"{CROSSING_SQL}"] pub mod wsf_capacity_crossing_sql;\n'
        "}\n"
    )


def run_source_oracle() -> None:
    """Execute selected actual TypeScript with inert transactional effects."""
    run(NODE, "--check", ORACLE)
    output = run(NODE, ORACLE, "--emit")
    lines = tuple(output.rstrip("\n").split("\n"))
    # source ordering and error observations must remain exact and deterministic
    if lines != EXPECTED_ORACLE:
        raise RuntimeError(f"unexpected capacity group source oracle:\n{output}")


def run_typescript_tests() -> None:
    """Run only actual source and migration suites that do not initialize a DB."""
    output = run(
        NODE,
        VITEST,
        "run",
        *TS_TESTS,
        "--no-file-parallelism",
        "--maxWorkers",
        "1",
    )
    plain = re.sub(r"\x1b\[[0-9;]*m", "", output)
    # a passing but empty or reshaped suite is not source evidence
    if "Test Files  3 passed (3)" not in plain or "Tests  10 passed (10)" not in plain:
        raise RuntimeError(f"unexpected capacity Vitest result:\n{plain}")


def run_rust_tests() -> None:
    """Compile all actual Rust modules and run assertions in two profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-capacity-group-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "capacity-group.rmeta",
        )
        # identical assertions must pass in debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"capacity-group-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(binary, "--test-threads=1")
            # five scalar tests plus twenty-five actor, lifecycle, and SQL tests
            if "test result: ok. 30 passed; 0 failed" not in output:
                raise RuntimeError(output)


def check() -> None:
    """Run source, schema, TypeScript, and two-profile Rust verification."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_INPUTS)
    verify_sql_source_mapping()
    run_source_oracle()
    run_typescript_tests()
    run_rust_tests()
    print(
        "WSF capacity physical groups: 10 actual TypeScript tests, 5 source "
        "oracle groups, exact model-to-SQL mapping, and 30 Rust tests passed "
        "in debug and optimized profiles"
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
