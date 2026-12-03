#!/usr/bin/env python3
"""Verify the held public leaderboard read against exact current TypeScript."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
PERSISTENCE = ROOT / "rust/src/persistence"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
ORACLE = API / "public_leaderboard_read_actual_oracle.cjs"
TESTS = API / "public_leaderboard_read_tests.rs"
INPUTS = (
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    NODE,
    BWRAP,
    RUFF,
    API / "public_leaderboard_read.rs",
    PERSISTENCE / "public_leaderboard_sql.rs",
    TESTS,
    ORACLE,
    API / "leaderboards.rs",
    ROOT / "rust/spikes/js_whitespace.rs",
    ROOT / "rust/src/contract/mod.rs",
    ROOT / "rust/src/contract/generated.rs",
    ROOT / "rust/src/contract/generated_schedule.rs",
    ROOT / "rust/src/ssr/pacific_projection.rs",
    ROOT / "rust/src/ssr/refresh_window_transitions.rs",
    ROOT / "server/services/public/leaderboards.ts",
    ROOT / "server/lib/leaderboards.ts",
    ROOT / "server/lib/supporter.ts",
    ROOT / "server/models/LeaderboardCheckin.ts",
    ROOT / "server/models/LeaderboardProfile.ts",
    ROOT / "server/models/SupporterAuthorityPolicy.ts",
    ROOT / "server/models/SupporterCustomer.ts",
    ROOT / "server/models/SupporterEntitlement.ts",
    ROOT / "shared/contracts/supporter.ts",
    ROOT / "node_modules/typescript/package.json",
    ROOT / "node_modules/luxon/package.json",
    ROOT / "node_modules/sequelize/package.json",
    ROOT / "yarn.lock",
)
PINS: tuple[str, ...] = (
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "55d1b3aa2e0aaa6478930973676034169f5d6d423d742a1a3e4e3b6611ba74d5",
    "29e3593ec190dee0324c9bbd71d2ac91cfdcc6e4253e22cd567ed3d53ccb1fdc",
    "36d2613c689e32934d3b6ba351b1a09e9315650d8a184cbfbcd96714622fdd7d",
    "631efe057d55be05e5863a43ce90a849ab5a727e1d59f1ccdae746cf3f03455a",
    "2eeac0602a94fdae2243c718c45f9de0e71bcdf0d5f2e4ceb2b2e367146ba725",
    "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    "e39eade110adf70e68b70cd1b5ccf0809781eecf519bd84164712253b3ab4048",
    "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "c4b448763a5245aea897a7993413598fee8d78ba552c98643ac5350964801f06",
    "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
    "311cc264c8719497778bd684bdac38f343ceb0a26f29f0152215c4dfce68b97a",
    "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    "a07c779b6e4598283a0c6745218bf1efd4d00c8dae6e7c068514308320186275",
    "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
)
EXPECTED_RUNTIME = (
    "PUBLIC_LEADERBOARD_RUNTIME\t343\t"
    "d56d5cc94976748ff9a33ef433e6e765a1938fadee23cf9ef89c38e7f3555571"
)
SQL_LABELS = (
    "rows-all",
    "rows-since",
    "profiles",
    "authority",
    "customers",
    "entitlements",
)
SOURCE_PROJECTIONS = {
    "profiles": (
        'SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", '
        '"optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", '
        '"subject", "useFullName", "verboseNotificationsEnabled", "createdAt", '
        '"updatedAt"'
    ),
    "authority": (
        'SELECT "authorityDigest", "authoritySet", "generation", "id", '
        '"registryRevision", "createdAt", "updatedAt"'
    ),
    "customers": (
        'SELECT "adsEnabled", "detachedAt", "id", "runtimeProjectionGeneration", '
        '"subject", "createdAt", "updatedAt"'
    ),
}
CANDIDATE_PROJECTIONS = {
    "profiles": (
        'SELECT "displayName", "optedOut", "subject", '
        '"supporterBadgePreferenceSet", "supporterBadgeVisible"'
    ),
    "authority": 'SELECT "authoritySet"',
    "customers": 'SELECT "id", "subject"',
}


def digest(path: Path) -> str:
    """Hash one direct proof input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_inputs() -> None:
    """Reject changed proof inputs before or after execution."""
    # require a complete immutable proof inventory
    if len(PINS) != len(INPUTS):
        raise RuntimeError("public leaderboard proof pins are incomplete")
    # compare every path in its fixed declared order
    for path, expected in zip(INPUTS, PINS, strict=True):
        # fail closed on the first changed direct input
        if digest(path) != expected:
            raise RuntimeError(f"changed public leaderboard input: {path}")


def lines(output: str, prefix: str) -> tuple[str, ...]:
    """Select exact deterministic observation rows by prefix."""
    # preserve source order while removing test-harness prefixes
    return tuple(
        line[line.index(prefix) :] for line in output.splitlines() if prefix in line
    )


def sql_rows(rows: tuple[str, ...], prefix: str) -> dict[str, str]:
    """Map one complete labeled SQL inventory without accepting duplicates."""
    result: dict[str, str] = {}
    # retain the declared label while preserving the complete statement
    for row in rows:
        label, sql = row.removeprefix(prefix).split("\t", 1)
        # duplicate labels would hide one source statement
        if label in result:
            raise RuntimeError(f"duplicate SQL label: {label}")
        result[label] = sql
    # require the same six operations on both sides
    if tuple(result) != SQL_LABELS:
        raise RuntimeError(f"unexpected SQL inventory: {tuple(result)}")
    return result


def compact_sql(sql: str) -> str:
    """Normalize insignificant whitespace only."""
    return " ".join(sql.split())


def normalize_source_sql(label: str, sql: str) -> str:
    """Apply only reviewed alias, projection, and literal-to-bind substitutions."""
    normalized = compact_sql(sql)
    # aliases are installed Sequelize syntax absent from the prepared candidate
    for alias in (
        "LeaderboardCheckin",
        "LeaderboardProfile",
        "SupporterAuthorityPolicy",
        "SupporterCustomer",
        "SupporterEntitlement",
    ):
        normalized = normalized.replace(f' AS "{alias}"', "")
        normalized = normalized.replace(f'"{alias}".', "")
    # narrow only source-only columns that never enter the public service result
    if label in SOURCE_PROJECTIONS:
        source_projection = SOURCE_PROJECTIONS[label]
        candidate_projection = CANDIDATE_PROJECTIONS[label]
        # reject unreviewed source or candidate projection drift
        if not normalized.startswith(f"{source_projection} FROM "):
            raise RuntimeError(f"changed source {label} projection: {normalized}")
        normalized = normalized.replace(source_projection, candidate_projection, 1)
    replacements = {
        "rows-all": (("'7'", "$1"), ("'terminal'", "$2")),
        "rows-since": (
            ("'7'", "$1"),
            ("'terminal'", "$2"),
            ("'2026-11-01 07:00:00.000 +00:00'", "$3"),
        ),
        "profiles": (("\"subject\" IN ('badge')", '"subject" = ANY($1::text[])'),),
        "authority": (("'supporter-runtime-v1'", "$1"),),
        "customers": (
            (
                "\"subject\" IN ('badge', 'empty')",
                '"subject" = ANY($1::text[])',
            ),
        ),
        "entitlements": (
            (
                "((\"environment\" = 'production' AND \"providerProjectKey\" = 'prod'))",
                (
                    '("environment", "providerProjectKey") IN '
                    "(SELECT * FROM UNNEST($2::text[], $3::text[]))"
                ),
            ),
            ("'active'", "$4"),
            ("'2026-11-25 20:15:00.123 +00:00'", "$5"),
            (
                (
                    '"customerId" IN '
                    "('00000000-0000-0000-0000-000000000002', "
                    "'00000000-0000-0000-0000-000000000001')"
                ),
                '"customerId" = ANY($1::uuid[])',
            ),
            ("'ferry_fyi_supporter'", "$6"),
        ),
    }
    # substitute exact source literals in their semantic prepared-bind positions
    for source, candidate in replacements[label]:
        # every reviewed substitution must match exactly once
        if normalized.count(source) != 1:
            raise RuntimeError(f"changed source {label} predicate: {normalized}")
        normalized = normalized.replace(source, candidate, 1)
    return normalized


def compare_sql(source: dict[str, str], candidate: dict[str, str]) -> None:
    """Compare all six full statements after only documented safe substitutions."""
    # compare each table, predicate, grouping, ordering, and bind position
    for label in SQL_LABELS:
        normalized_source = normalize_source_sql(label, source[label])
        normalized_candidate = compact_sql(candidate[label])
        # no unreviewed statement difference may survive normalization
        if normalized_source != normalized_candidate:
            raise RuntimeError(
                f"SQL mismatch for {label}:\nsource={normalized_source}\n"
                f"candidate={normalized_candidate}"
            )


def check() -> None:
    """Run closed source and Rust proofs in debug and optimized profiles."""
    verify_inputs()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-leaderboard-"
    ) as name:
        scratch = Path(name)
        sandbox = [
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
            "--bind",
            str(scratch),
            str(scratch),
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"REPO_ROOT={ROOT}",
            f"TMPDIR={scratch}",
        ]

        def run(*args: object) -> str:
            """Execute one bounded command inside the read-only networkless namespace."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)],
                text=True,
                stderr=subprocess.STDOUT,
                env=os.environ.copy(),
                timeout=30,
            )

        run(RUFF, "check", "--no-cache", __file__)
        run(RUFF, "format", "--no-cache", "--check", __file__)
        run(NODE, "--check", ORACLE)
        run(
            NODE,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            ORACLE,
        )
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--config",
            "skip_children=true",
            "--check",
            API / "public_leaderboard_read.rs",
            PERSISTENCE / "public_leaderboard_sql.rs",
            TESTS,
        )
        expected_output = run(NODE, ORACLE)
        # require a repeatable closed source observation
        if expected_output != run(NODE, ORACLE):
            raise RuntimeError("unstable actual public leaderboard observations")
        expected_service = lines(expected_output, "PUBLIC_LEADERBOARD_SOURCE\t")
        expected_period = lines(expected_output, "PUBLIC_LEADERBOARD_PERIOD\t")
        source_sql_output = lines(expected_output, "PUBLIC_LEADERBOARD_SOURCE_SQL\t")
        source_supporter = lines(expected_output, "PUBLIC_LEADERBOARD_SUPPORTER\t")
        runtime = lines(expected_output, "PUBLIC_LEADERBOARD_RUNTIME\t")
        # require the complete expected source branch inventory
        if not (
            len(expected_service) == 2
            and len(expected_period) == 5
            and len(source_sql_output) == 6
            and len(source_supporter) == 3
            and runtime == (EXPECTED_RUNTIME,)
        ):
            raise RuntimeError(expected_output)
        source_sql = sql_rows(source_sql_output, "PUBLIC_LEADERBOARD_SOURCE_SQL\t")
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            TESTS,
            "-o",
            scratch / "public-leaderboard.rmeta",
        )
        candidate_reference = None
        # compare exact source behavior under both compiler profiles
        for profile in ("0", "3"):
            binary = scratch / f"public-leaderboard-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                TESTS,
                "-o",
                binary,
            )
            output = run(binary, "--nocapture", "--test-threads=1")
            # require the full targeted Rust suite
            if "8 passed; 0 failed" not in output:
                raise RuntimeError(output)
            # compare the complete public projection and effect order
            if lines(output, "PUBLIC_LEADERBOARD_SOURCE\t") != expected_service:
                raise RuntimeError(output)
            rust_period = tuple(
                line
                for line in lines(output, "PUBLIC_LEADERBOARD_PERIOD\t")
                if "\toutside\t" not in line
            )
            # compare every period within the reviewed shared range
            if rust_period != expected_period:
                raise RuntimeError(output)
            candidate_sql = sql_rows(
                lines(output, "PUBLIC_LEADERBOARD_CANDIDATE_SQL\t"),
                "PUBLIC_LEADERBOARD_CANDIDATE_SQL\t",
            )
            compare_sql(source_sql, candidate_sql)
            # compiler optimization cannot alter prepared statement evidence
            if candidate_reference is not None and candidate_sql != candidate_reference:
                raise RuntimeError(output)
            candidate_reference = candidate_sql
    verify_inputs()
    print(
        "Public leaderboard read: 2 service cases, 5 exact Pacific starts, "
        "6 installed source SQL statements matched 6 prepared candidates after "
        "explicit narrow-projection and array-bind normalization, 3 supporter "
        "branches, 343 loaded runtime files pinned, 8 Rust tests in debug/opt3 "
        "passed without network or database I/O"
    )


# execute only as the direct checker entrypoint
if __name__ == "__main__":
    check()
