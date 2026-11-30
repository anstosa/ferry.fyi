#!/usr/bin/env python3
"""Verify owner moderation SQL against exact TypeScript and installed Sequelize."""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
SQL = PERSISTENCE / "admin_leaderboard_moderation_sql.rs"
TESTS = PERSISTENCE / "admin_leaderboard_moderation_sql_tests.rs"
ORACLE = PERSISTENCE / "admin_leaderboard_moderation_sql_node_oracle.cjs"
INPUTS = (
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    NODE,
    RUFF,
    BWRAP,
    SQL,
    TESTS,
    ORACLE,
    SRC / "api/admin_leaderboard_moderation.rs",
    SRC / "api/admin_leaderboard_moderation_service.rs",
    SRC / "api/admin_operations_route.rs",
    SRC / "contract/generated_admin.rs",
    SRC / "http/admin_typed_confirmation.rs",
    SRC / "http/admin_confirmation_normalization.rs",
    SRC / "http/application_auth.rs",
    SRC / "http/application_owner.rs",
    ROOT / "rust/spikes/js_string_number.rs",
    ROOT / "rust/spikes/js_whitespace.rs",
    ROOT / "server/lib/admin/leaderboardModeration.ts",
    ROOT / "server/models/LeaderboardCheckin.ts",
    ROOT / "server/models/LeaderboardProfile.ts",
    ROOT / "server/models/LeaderboardTerminalPresence.ts",
    ROOT / "server/migrations/20260723000100-create-leaderboards.js",
    ROOT / "server/migrations/20260723000200-add-verbose-leaderboard-notifications.js",
    ROOT / "server/migrations/20260723000300-add-leaderboard-vessel-sailing-id.js",
    ROOT / "server/migrations/20260724000100-add-automatic-leaderboard-checkins.js",
    ROOT
    / "server/migrations/20260817000400-add-last-observed-at-to-leaderboard-terminal-presences.js",
    ROOT / "server/migrations/20260823000100-create-supporter-billing.js",
    ROOT / "server/migrations/20260824000200-default-supporter-badge-visible.js",
    ROOT / "node_modules/typescript/package.json",
    ROOT / "node_modules/sequelize/package.json",
    ROOT / "yarn.lock",
)
PINS: tuple[str, ...] = (
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "504633c9ba53ce11bda5aa2db786e182cd07032c45c07ca474805301138f8e0c",
    "223f4e1e2cb16a1c60e18e6f31b33077b4445b140114a5ba994dcf79cb20ba75",
    "87f10e6087af85a6ebb8c7d9b3a8a09659283f6dd649444748a42d483b4638c9",
    "37be6c131626c16b65bcec6011d7f553c1d22a0f3bf868033f76cbc2b3423550",
    "6acf0ffdbd003ab715b11b61c0925d352fe8e34ffe16fbf8c49f394ec8d4fd5b",
    "e26c1b2082c6f634148695ea802d98f9f2cf5c701f8780420aeba1adbc37ba6c",
    "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "415ec5088ce716e6a7624a8592fb8194bf128e1a057ce74d1a7d658d8deb4524",
    "c4b448763a5245aea897a7993413598fee8d78ba552c98643ac5350964801f06",
    "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
    "eaf873ce74a3bc5c03dde99a660f9ceede10fac9a1d194ca62d2ab29c5424556",
    "90bc2a227acb2394fb5d81cd0226aa1af29038efb530fe0bf039a88d961d9d34",
    "84b441cc23dd16ad6d6928f51646f9296643ea85227f8e925ab2f61233c193fc",
    "17e4a351ef53dc0295af60b3e2f1d0ebd4e9f8dedecb17612cbb3254b90ad8ab",
    "a7203d77e0d675287f295ae44acfa924ca73333fdaed79f4fa3e5006260d5b1b",
    "44ee63737936608544fffe55e661a8b6a0b23759d335c20006dfc614bdaaf173",
    "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "d1e39e4f5b210fb669aaa2bb649380f6edf0acee74795810a120708813c69b0a",
    "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
)
EXPECTED_RUNTIME = (
    "ADMIN_LEADERBOARD_RUNTIME\t342\t"
    "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"
)
SOURCE_LABELS = (
    "profile_by_pk",
    "subject_count",
    "checkins",
    "presences",
    "kind_count_terminal",
    "kind_count_vessel",
    "participant_count",
    "opted_out_count",
    "nonempty_count",
    "profile_savepoint",
    "profile_select",
    "profile_insert",
    "profile_update",
    "checkins_delete_subject",
    "presences_delete_subject",
    "checkin_delete_id",
)
CANDIDATE_SQL_LABELS = (
    "profile_by_pk",
    "subject_count",
    "checkins",
    "presences",
    "kind_count",
    "participant_count",
    "opted_out_count",
    "nonempty_count",
    "profile_savepoint",
    "profile_select",
    "profile_insert",
    "profile_update",
    "checkins_delete_subject",
    "presences_delete_subject",
    "checkin_delete_id",
)
PROFILE_SOURCE_PROJECTION = (
    'SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", '
    '"optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", '
    '"subject", "useFullName", "verboseNotificationsEnabled", "createdAt", '
    '"updatedAt"'
)
PROFILE_CANDIDATE_PROJECTION = (
    'SELECT "displayName", "notificationsEnabled", "optedOut", "subject", '
    '"useFullName", "verboseNotificationsEnabled"'
)
PROFILE_COLUMNS_COMPACT = (
    '"automaticCheckinsEnabled","displayName","notificationsEnabled",'
    '"optedOut","supporterBadgePreferenceSet","supporterBadgeVisible",'
    '"subject","useFullName","verboseNotificationsEnabled","createdAt",'
    '"updatedAt"'
)
# preserve exact installed returning field order
PROFILE_RETURN_PROJECTION = ", ".join(
    f'(testfunc.response)."{name}"'
    for name in (
        "automaticCheckinsEnabled",
        "displayName",
        "notificationsEnabled",
        "optedOut",
        "supporterBadgePreferenceSet",
        "supporterBadgeVisible",
        "subject",
        "useFullName",
        "verboseNotificationsEnabled",
        "createdAt",
        "updatedAt",
    )
)


def digest(path: Path) -> str:
    """Hash one direct proof input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_inputs() -> None:
    """Reject any changed direct authority before and after the proof."""
    # require one immutable digest for every declared input
    if len(PINS) != len(INPUTS):
        raise RuntimeError("admin leaderboard SQL proof pins are incomplete")
    # fail closed on the first changed input
    for path, expected in zip(INPUTS, PINS, strict=True):
        # reject changed bytes at their owning path
        if digest(path) != expected:
            raise RuntimeError(f"changed admin leaderboard SQL input: {path}")


def selected_lines(output: str, prefix: str) -> tuple[str, ...]:
    """Select deterministic protocol rows without test-harness prefixes."""
    # retain output order while removing unrelated test runner text
    return tuple(
        line[line.index(prefix) :] for line in output.splitlines() if prefix in line
    )


def source_rows(output: str) -> tuple[dict[str, str], dict[str, object]]:
    """Parse every complete installed SQL statement and raw bind list."""
    sql: dict[str, str] = {}
    binds: dict[str, object] = {}
    # split only the three protocol fields so complete SQL remains intact
    for row in selected_lines(output, "ADMIN_LEADERBOARD_SOURCE_SQL\t"):
        _, label, statement, values = row.split("\t", 3)
        # duplicates could hide one installed statement
        if label in sql:
            raise RuntimeError(f"duplicate source SQL label: {label}")
        sql[label] = statement
        binds[label] = json.loads(values)
    # require the complete source statement order
    if tuple(sql) != SOURCE_LABELS:
        raise RuntimeError(f"unexpected source SQL inventory: {tuple(sql)}")
    return sql, binds


def candidate_rows(output: str, prefix: str, labels: tuple[str, ...]) -> dict[str, str]:
    """Parse one complete candidate statement or bind inventory."""
    result: dict[str, str] = {}
    # preserve exact statement or JSON text after the label
    for row in selected_lines(output, prefix):
        _, label, value = row.split("\t", 2)
        # duplicates could hide one candidate statement
        if label in result:
            raise RuntimeError(f"duplicate candidate label: {label}")
        result[label] = value
    # require the complete candidate statement order
    if tuple(result) != labels:
        raise RuntimeError(f"unexpected candidate inventory: {tuple(result)}")
    return result


def compact_sql(sql: str) -> str:
    """Normalize insignificant whitespace and terminal semicolon only."""
    normalized = " ".join(sql.split())
    return normalized if normalized.endswith(";") else f"{normalized};"


def normalize_profile_projection(sql: str) -> str:
    """Narrow only installed fields the service never reads or returns."""
    # reject any source projection drift before the reviewed narrowing
    if not sql.startswith(f"{PROFILE_SOURCE_PROJECTION} FROM "):
        raise RuntimeError(f"changed installed profile projection: {sql}")
    return sql.replace(PROFILE_SOURCE_PROJECTION, PROFILE_CANDIDATE_PROJECTION, 1)


def normalize_insert(sql: str) -> str:
    """Translate installed unique-exception create into prepared conflict custody."""
    source = compact_sql(sql)
    delimiter_match = re.search(r"\$func_[0-9a-f]{32}\$", source)
    # require the installed random function delimiter shape
    if delimiter_match is None:
        raise RuntimeError(f"changed installed create delimiter: {source}")
    delimiter = delimiter_match.group(0)
    prefix = (
        "CREATE OR REPLACE FUNCTION pg_temp.testfunc(OUT response "
        '"LeaderboardProfiles", OUT sequelize_caught_exception text) RETURNS '
        f"RECORD AS {delimiter} BEGIN "
    )
    suffix = (
        " RETURNING * INTO response; EXCEPTION WHEN unique_violation THEN GET "
        "STACKED DIAGNOSTICS sequelize_caught_exception = PG_EXCEPTION_DETAIL; "
        f"END {delimiter} LANGUAGE plpgsql; SELECT {PROFILE_RETURN_PROJECTION}, "
        "testfunc.sequelize_caught_exception FROM pg_temp.testfunc(); DROP "
        "FUNCTION IF EXISTS pg_temp.testfunc();"
    )
    # validate the complete installed exception wrapper before extracting insert
    if not source.startswith(prefix) or not source.endswith(suffix):
        raise RuntimeError(f"changed installed create wrapper: {source}")
    insertion = source[len(prefix) : -len(suffix)]
    pattern = re.compile(
        '^INSERT INTO "LeaderboardProfiles" '
        rf"\({re.escape(PROFILE_COLUMNS_COMPACT)}\) VALUES "
        r"\(false,'',true,false,false,true,'auth0\|subject',false,false,"
        r"'(?P<created>\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} \+00:00)',"
        r"'(?P<updated>\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} \+00:00)'\)$"
    )
    match = pattern.fullmatch(insertion)
    # Sequelize uses one managed clock for both create timestamps
    if match is None or match.group("created") != match.group("updated"):
        raise RuntimeError(f"changed installed create values: {insertion}")
    return compact_sql(
        'INSERT INTO "LeaderboardProfiles" '
        f"({PROFILE_COLUMNS_COMPACT.replace(',', ', ')}) VALUES "
        "(FALSE, '', TRUE, FALSE, FALSE, TRUE, $1, FALSE, FALSE, $2, $2) "
        'ON CONFLICT ("subject") DO NOTHING RETURNING "displayName", '
        '"notificationsEnabled", "optedOut", "subject", "useFullName", '
        '"verboseNotificationsEnabled";'
    )


def normalize_source_sql(label: str, sql: str) -> tuple[str, str]:
    """Apply only reviewed aliases, projections, literals, and create translation."""
    # installed findOrCreate uses a complete exception wrapper handled separately
    if label == "profile_insert":
        return "profile_insert", normalize_insert(sql)
    # normalize only the generated outer transaction identifier in the savepoint
    if label == "profile_savepoint":
        # reject changed installed savepoint naming or syntax
        if re.fullmatch(r'SAVEPOINT "[0-9a-f-]{36}-sp-1";', compact_sql(sql)) is None:
            raise RuntimeError(f"changed installed savepoint: {sql}")
        return label, 'SAVEPOINT "ferry_admin_leaderboard_profile";'
    normalized = compact_sql(sql)
    # remove installed model aliases absent from prepared statements
    for alias in (
        "LeaderboardCheckin",
        "LeaderboardProfile",
        "LeaderboardTerminalPresence",
    ):
        normalized = normalized.replace(f' AS "{alias}"', "")
        normalized = normalized.replace(f'"{alias}".', "")
    # source profile reads include model fields outside this service boundary
    if label in ("profile_by_pk", "profile_select"):
        normalized = normalize_profile_projection(normalized)
    normalized = normalized.replace("SELECT count(", "SELECT COUNT(", 1)
    mapped = "kind_count" if label.startswith("kind_count_") else label
    replacements = {
        "profile_by_pk": (("'auth0|subject'", "$1"),),
        "subject_count": (("'auth0|subject'", "$1"),),
        "checkins": (
            ("'auth0|subject'", "$1"),
            ("LIMIT 100 OFFSET 0", "LIMIT $2 OFFSET $3"),
        ),
        "presences": (("'auth0|subject'", "$1"),),
        "kind_count_terminal": (("'terminal'", "$1"),),
        "kind_count_vessel": (("'vessel'", "$1"),),
        "participant_count": (),
        "opted_out_count": (("true", "$1"),),
        "nonempty_count": (("''", "$1"),),
        "profile_savepoint": (),
        "profile_select": (("'auth0|subject'", "$1"),),
        "profile_update": (),
        "checkins_delete_subject": (("'auth0|subject'", "$1"),),
        "presences_delete_subject": (("'auth0|subject'", "$1"),),
        "checkin_delete_id": (("'17'", "$1"),),
    }
    # substitute every exact literal once into its semantic bind position
    for source, candidate in replacements[label]:
        # reject missing or ambiguous source literals
        if normalized.count(source) != 1:
            raise RuntimeError(f"changed source {label} predicate: {normalized}")
        normalized = normalized.replace(source, candidate, 1)
    # normalize only installed generator comma spacing for prepared readability
    normalized = normalized.replace(
        '"optedOut"=$1,"updatedAt"=$2', '"optedOut" = $1, "updatedAt" = $2'
    )
    return mapped, compact_sql(normalized)


def normalized_source_binds(label: str, values: object) -> tuple[str, list[object]]:
    """Validate raw installed binds and expose the prepared semantic bind order."""
    mapped = "kind_count" if label.startswith("kind_count_") else label
    logical: dict[str, list[object]] = {
        "profile_by_pk": ["auth0|subject"],
        "subject_count": ["auth0|subject"],
        "checkins": ["auth0|subject", 100, 0],
        "presences": ["auth0|subject"],
        "kind_count_terminal": ["terminal"],
        "kind_count_vessel": ["vessel"],
        "participant_count": [],
        "opted_out_count": [True],
        "nonempty_count": [""],
        "profile_savepoint": [],
        "profile_select": ["auth0|subject"],
        "profile_insert": ["auth0|subject", "MODEL_TIMESTAMP_MILLIS"],
        "profile_update": [True, "MODEL_TIMESTAMP_MILLIS", "auth0|subject"],
        "checkins_delete_subject": ["auth0|subject"],
        "presences_delete_subject": ["auth0|subject"],
        "checkin_delete_id": ["17"],
    }
    # only installed UPDATE is already parameterized; all others embed literals
    if label == "profile_update":
        # reject reordered or differently typed update binds
        if not (
            isinstance(values, list)
            and len(values) == 3
            and values[0] is True
            and isinstance(values[1], str)
            and re.fullmatch(
                r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} \+00:00",
                values[1],
            )
            and values[2] == "auth0|subject"
        ):
            raise RuntimeError(f"changed installed update binds: {values}")
    # reject binds outside the one installed parameterized statement
    elif values != []:
        raise RuntimeError(f"unexpected installed binds for {label}: {values}")
    return mapped, logical[label]


def compare_sql(
    source_sql: dict[str, str],
    source_binds: dict[str, object],
    candidate_sql: dict[str, str],
    candidate_binds: dict[str, str],
) -> None:
    """Compare every complete statement and logical bind after explicit normalization."""
    normalized_candidates = {
        label: compact_sql(statement) for label, statement in candidate_sql.items()
    }
    # validate both kind literals against the one shared prepared statement
    for label in SOURCE_LABELS:
        mapped, normalized = normalize_source_sql(label, source_sql[label])
        # require a complete normalized statement match
        if normalized != normalized_candidates[mapped]:
            raise RuntimeError(
                f"SQL mismatch for {label}:\nsource={normalized}\n"
                f"candidate={normalized_candidates[mapped]}"
            )
        _, logical = normalized_source_binds(label, source_binds[label])
        candidate_values = json.loads(candidate_binds[label])
        # require identical logical bind values and order
        if logical != candidate_values:
            raise RuntimeError(
                f"bind mismatch for {label}: source={logical} "
                f"candidate={candidate_values}"
            )


def harness_text() -> str:
    """Build the exact isolated module graph required by the adapter tests."""
    return f'''#![allow(dead_code, unused_imports)]
#![forbid(unsafe_code)]
#[path=r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;
#[path=r"{SRC / "http/admin_typed_confirmation.rs"}"] pub mod admin_typed_confirmation;
#[path=r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;
#[path=r"{SRC / "http/application_owner.rs"}"] pub mod application_owner;
pub mod http {{ pub use crate::admin_typed_confirmation; pub use crate::application_auth; pub use crate::application_owner; }}
pub mod contract {{ pub use crate::generated_admin; #[derive(Clone, Copy, Debug, Eq, PartialEq)] pub struct WsfStatus {{ pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }} }}
#[path=r"{SRC / "api/admin_operations_route.rs"}"] pub mod admin_operations_route;
#[path=r"{SRC / "api/admin_leaderboard_moderation.rs"}"] pub mod admin_leaderboard_moderation;
#[path=r"{SRC / "api/admin_leaderboard_moderation_service.rs"}"] pub mod admin_leaderboard_moderation_service;
pub mod api {{ pub use crate::admin_operations_route; pub use crate::admin_leaderboard_moderation; pub use crate::admin_leaderboard_moderation_service; }}
#[path=r"{SQL}"] pub mod admin_leaderboard_moderation_sql;
'''


def check() -> None:
    """Run closed source and Rust proofs in debug and optimized profiles."""
    verify_inputs()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-leaderboard-sql-"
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
            "HOME=/nonexistent",
            "PATH=/usr/bin:/bin",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PYTHONDONTWRITEBYTECODE=1",
            f"REPO_ROOT={ROOT}",
            f"TMPDIR={scratch}",
        ]

        def run(*args: object) -> str:
            """Execute one bounded command inside the networkless namespace."""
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
            SQL,
            TESTS,
        )
        actual = run(NODE, ORACLE)
        source_sql, source_binds = source_rows(actual)
        # require the exact source behavior observation
        if selected_lines(actual, "ADMIN_LEADERBOARD_SOURCE\t") != (
            (
                "ADMIN_LEADERBOARD_SOURCE\treads-issued-in-source-order\t"
                "transaction-callbacks-preserved\treset-checkins-before-presences"
            ),
        ):
            raise RuntimeError(actual)
        # require the exact migration observation
        if selected_lines(actual, "ADMIN_LEADERBOARD_MIGRATION\t") != (
            (
                "ADMIN_LEADERBOARD_MIGRATION\tprofiles-checkins-presences\t"
                "subject-terminal-unique"
            ),
        ):
            raise RuntimeError(actual)
        # require the complete installed runtime closure
        if selected_lines(actual, "ADMIN_LEADERBOARD_RUNTIME\t") != (EXPECTED_RUNTIME,):
            raise RuntimeError(actual)

        harness = scratch / "root.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "admin-leaderboard.rmeta",
        )
        reference: tuple[dict[str, str], dict[str, str]] | None = None
        # compile and compare the exact candidate under both relevant profiles
        for profile in ("0", "3"):
            binary = scratch / f"admin-leaderboard-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(binary, "--nocapture", "--test-threads=1")
            # require the complete focused suite in each profile
            if "17 passed; 0 failed" not in output:
                raise RuntimeError(output)
            candidate_sql = candidate_rows(
                output, "CANDIDATE_SQL\t", CANDIDATE_SQL_LABELS
            )
            candidate_binds = candidate_rows(output, "CANDIDATE_BIND\t", SOURCE_LABELS)
            compare_sql(source_sql, source_binds, candidate_sql, candidate_binds)
            # optimization cannot alter SQL or bind evidence
            if reference is not None and reference != (candidate_sql, candidate_binds):
                raise RuntimeError("compiler profile changed prepared SQL evidence")
            reference = candidate_sql, candidate_binds
    verify_inputs()
    print(
        "Admin leaderboard moderation SQL: source read ordering, transaction "
        "custody, 16 installed Sequelize statements and logical binds matched "
        "15 prepared statements after explicit alias, narrow-projection, "
        "literal-to-bind, and unique-conflict normalization; migration boundary "
        "and loaded runtime pinned; 17 Rust tests passed in debug/opt3 without "
        "network or database I/O"
    )


# execute only as the direct checker entrypoint
if __name__ == "__main__":
    check()
