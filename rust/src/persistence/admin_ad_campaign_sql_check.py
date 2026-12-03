#!/usr/bin/env python3
"""verify owner ad-campaign SQL against exact TypeScript and Sequelize output."""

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
SQL = PERSISTENCE / "admin_ad_campaign_sql.rs"
TESTS = PERSISTENCE / "admin_ad_campaign_sql_tests.rs"
ORACLE = PERSISTENCE / "admin_ad_campaign_sql_node_oracle.cjs"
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
    SRC / "api/admin_ad_campaign_schedule.rs",
    SRC / "api/admin_ad_campaign_service.rs",
    SRC / "api/admin_ad_campaign_mutations.rs",
    SRC / "contract/generated_ads.rs",
    ROOT / "server/lib/admin/adCampaigns.ts",
    ROOT / "server/models/AdCampaign.ts",
    ROOT / "server/models/AdPlacement.ts",
    ROOT / "server/migrations/20260804000100-create-ad-placements.js",
    ROOT / "server/migrations/20260804000200-create-ad-tracking.js",
    ROOT / "server/migrations/20260821000100-preserve-ad-cta-labels.js",
    ROOT / "shared/contracts/ads.ts",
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
    "6ac9593a5de938c7b03ce1e83d8095a9da9e8e80a8534333200440ddd6062fca",
    "cebf698fba604895716d778c78bb4278694daf3ec527feabc9b918beed0ebafd",
    "b74f5a012a5fbd37d906549354145ba4adbda17f76ada795a04a83449454102c",
    "4bd5b5dc35bf1a954775e8785c42de2831d69efafc6ccfb387e5aea8edd48401",
    "5b88f7b96490f169611c7cec33739769e6bfc2c06190bc77e36a1eb0541734ac",
    "2f69d05c9ca6172689a041cd279499adf01723f2a0fb8f0697e6ca4a64518e4c",
    "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "8d11603aeeb726c96288d97037bf69ddd980351fddec4105951903c8d9f52d0f",
    "f4dc3012ccf736e991be28be25eddd17653e83e9370c253be390504c44f30799",
    "74cd56f2fe4292110993d5dabc82ff68db97f11cc66a7a71e8e5a9cefa9d2f96",
    "ba574d90a20149f4b0b210cf59b29c11ebeb6f67ec92653dac98bda18eb992a0",
    "32e04678ed36b814fb104889dabcd0bf9ae4759f5e559ada4318826f02ee1d7d",
    "f7fdb1c8684c10623c6de2fba37c37e85366a51777d5d2b41ab34b47bd393677",
    "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
)
EXPECTED_RUNTIME = (
    "ADMIN_AD_CAMPAIGN_RUNTIME\t342\t"
    "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"
)
LABELS = (
    "placement_schedule",
    "overlap",
    "insert",
    "campaign_find",
    "placement_end",
    "campaign_reload",
    "database_now",
    "campaign_update",
)


def digest(path: Path) -> str:
    """hash one direct proof input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_inputs() -> None:
    """reject any changed direct authority before and after the proof."""
    # require one immutable digest for every declared input
    if len(PINS) != len(INPUTS):
        raise RuntimeError("admin ad-campaign SQL proof pins are incomplete")
    # fail closed on the first changed input
    for path, expected in zip(INPUTS, PINS, strict=True):
        # retain the exact owning path in drift diagnostics
        if digest(path) != expected:
            raise RuntimeError(f"changed admin ad-campaign SQL input: {path}")


def selected_lines(output: str, prefix: str) -> tuple[str, ...]:
    """select deterministic protocol rows without harness prefixes."""
    return tuple(
        line[line.index(prefix) :] for line in output.splitlines() if prefix in line
    )


def protocol_rows(output: str, prefix: str) -> tuple[dict[str, str], dict[str, object]]:
    """parse every complete statement and logical bind list."""
    statements: dict[str, str] = {}
    binds: dict[str, object] = {}
    # retain row order while parsing JSON-escaped complete SQL
    for row in selected_lines(output, prefix):
        _, label, statement, values = row.split("\t", 3)
        # reject duplicate labels that could conceal one statement
        if label in statements:
            raise RuntimeError(f"duplicate SQL protocol label: {label}")
        statements[label] = json.loads(statement)
        binds[label] = json.loads(values)
    # require the complete reviewed statement inventory
    if tuple(statements) != LABELS:
        raise RuntimeError(f"unexpected ad-campaign SQL inventory: {tuple(statements)}")
    return statements, binds


def compact_sql(sql: str) -> str:
    """normalize only insignificant whitespace between SQL tokens."""
    return " ".join(sql.split())


def replace_literal(sql: str, literal: str, bind: str) -> str:
    """replace exactly one reviewed installed literal with one positional bind."""
    # require one occurrence so normalization cannot hide statement drift
    if sql.count(literal) != 1:
        raise RuntimeError(f"unexpected literal occurrence for {literal}: {sql}")
    return sql.replace(literal, bind)


def normalize_overlap(sql: str) -> str:
    """translate installed named replacements to reviewed positional binds."""
    compact = compact_sql(sql)
    pattern = re.compile(
        '^SELECT "id" FROM "AdCampaigns" WHERE "placementKey" = \'homepage\' '
        'AND "startsAt" < \'(?P<ends>[^\']+)\' AND LEAST\\("endsAt", '
        'COALESCE\\("endedEarlyAt", "endsAt"\\)\\) > \'(?P<starts>[^\']+)\' '
        "LIMIT 1$"
    )
    match = pattern.fullmatch(compact)
    # reject any predicate or replacement-order drift
    if match is None:
        raise RuntimeError(f"changed installed overlap SQL: {compact}")
    normalized = replace_literal(compact, "'homepage'", "$1")
    normalized = replace_literal(normalized, f"'{match.group('ends')}'", "$2")
    return replace_literal(normalized, f"'{match.group('starts')}'", "$3")


def normalize_source_sql(label: str, sql: str, binds: object) -> str:
    """apply only reviewed literal and shared-clock translations."""
    # preserve raw-query predicate structure while replacing named values
    if label == "overlap":
        return normalize_overlap(sql)
    normalized = compact_sql(sql)
    # installed primary-key reads inline values that the Rust port binds
    if label in ("placement_schedule", "placement_end"):
        return replace_literal(normalized, "'homepage'", "$1")
    # both campaign reads inline the same UUID through query generation
    if label in ("campaign_find", "campaign_reload"):
        return replace_literal(
            normalized,
            "'11111111-1111-4111-8111-111111111111'",
            "$1",
        )
    # Sequelize emits two equal creation binds while the prepared owner reuses one
    if label == "insert":
        # validate the reviewed shared-clock logical identity before bind coalescing
        if not isinstance(binds, list) or binds[-2:] != ["MODEL_NOW", "MODEL_NOW"]:
            raise RuntimeError(f"changed installed insert clocks: {binds}")
        return replace_literal(normalized, "$15", "$14")
    return normalized


def compare_sql(
    source_sql: dict[str, str],
    source_binds: dict[str, object],
    candidate_sql: dict[str, str],
    candidate_binds: dict[str, object],
) -> None:
    """compare every complete statement and logical bind after reviewed normalization."""
    # compare every source statement in the preserved invocation order
    for label in LABELS:
        normalized = normalize_source_sql(label, source_sql[label], source_binds[label])
        candidate = compact_sql(candidate_sql[label])
        # reject any token outside the explicit normalization boundary
        if normalized != candidate:
            raise RuntimeError(
                f"SQL mismatch for {label}:\nsource={normalized}\ncandidate={candidate}"
            )
        # require identical logical values and order, including repeated clocks
        if source_binds[label] != candidate_binds[label]:
            raise RuntimeError(
                f"bind mismatch for {label}: source={source_binds[label]} "
                f"candidate={candidate_binds[label]}"
            )


def harness_text() -> str:
    """build the exact isolated typed graph required by adapter tests."""
    return f'''#![allow(dead_code, unused_imports)]
#![forbid(unsafe_code)]
extern crate alloc;
#[path=r"{SRC / "contract/generated_ads.rs"}"] pub mod generated_ads;
pub mod http {{
    pub mod admin_typed_confirmation {{
        use alloc::{{string::String, vec::Vec}};
        #[derive(PartialEq)]
        pub enum AdminConfirmationJsonValue {{
            Null, Bool(bool), Number(f64), String(String),
            Array(Vec<AdminConfirmationJsonValue>),
            Object(Vec<(String, AdminConfirmationJsonValue)>),
        }}
    }}
}}
pub mod admin_ad_campaign_routes {{
    use alloc::{{string::String, vec::Vec}};
    use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue;
    pub type AdminAdCampaignObject = Vec<(String, AdminConfirmationJsonValue)>;
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub enum AdminAdCampaignMutationFailure {{ ErrorMessage(String), NonError }}
}}
pub mod contract {{ pub use crate::generated_ads; }}
#[path=r"{SRC / "api/admin_ad_campaign_schedule.rs"}"] pub mod admin_ad_campaign_schedule;
#[path=r"{SRC / "api/admin_ad_campaign_service.rs"}"] pub mod admin_ad_campaign_service;
#[path=r"{SRC / "api/admin_ad_campaign_mutations.rs"}"] pub mod admin_ad_campaign_mutations;
pub mod api {{
    pub use crate::admin_ad_campaign_mutations;
    pub use crate::admin_ad_campaign_routes;
    pub use crate::admin_ad_campaign_schedule;
    pub use crate::admin_ad_campaign_service;
}}
#[path=r"{SQL}"] pub mod admin_ad_campaign_sql;
'''


def check() -> None:
    """run closed source and Rust proofs in debug and optimized profiles."""
    verify_inputs()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-ad-campaign-sql-"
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
            "TZ=America/Los_Angeles",
        ]

        def run(*args: object) -> str:
            """execute one bounded command inside the networkless namespace."""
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
        source_sql, source_binds = protocol_rows(
            actual, "ADMIN_AD_CAMPAIGN_SOURCE_SQL\t"
        )
        # require the exact source behavior observation
        if selected_lines(actual, "ADMIN_AD_CAMPAIGN_SOURCE\t") != (
            (
                "ADMIN_AD_CAMPAIGN_SOURCE\tplacement-lock-before-overlap\t"
                "campaign-read-before-placement-lock-before-reload\t"
                "rollback-on-errors"
            ),
        ):
            raise RuntimeError(actual)
        # require the exact migration observation
        if selected_lines(actual, "ADMIN_AD_CAMPAIGN_MIGRATION\t") != (
            (
                "ADMIN_AD_CAMPAIGN_MIGRATION\timmutable-snapshot-fields\t"
                "strict-schedule-and-early-end-checks\tcta-label-immutable"
            ),
        ):
            raise RuntimeError(actual)
        # require the complete installed runtime closure
        if selected_lines(actual, "ADMIN_AD_CAMPAIGN_RUNTIME\t") != (EXPECTED_RUNTIME,):
            raise RuntimeError(actual)

        harness = scratch / "root.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "admin-ad-campaign.rmeta",
        )
        reference: tuple[dict[str, str], dict[str, object]] | None = None
        # compile and compare the exact candidate under both relevant profiles
        for profile in ("0", "3"):
            binary = scratch / f"admin-ad-campaign-{profile}"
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
            if "4 passed; 0 failed" not in output:
                raise RuntimeError(output)
            candidate_sql, candidate_binds = protocol_rows(
                output, "ADMIN_AD_CAMPAIGN_CANDIDATE_SQL\t"
            )
            compare_sql(
                source_sql,
                source_binds,
                candidate_sql,
                candidate_binds,
            )
            # optimization cannot alter SQL or bind evidence
            if reference is not None and reference != (candidate_sql, candidate_binds):
                raise RuntimeError("compiler profile changed ad-campaign SQL evidence")
            reference = candidate_sql, candidate_binds
    verify_inputs()
    print(
        "Admin ad-campaign SQL: source transaction ordering, rollback and error "
        "branches, 8 complete installed Sequelize statements and logical binds "
        "matched prepared statements after explicit literal-to-bind and shared-clock "
        "normalization; migrations and loaded runtime pinned; 4 Rust tests passed "
        "in debug/opt3 without network or database I/O"
    )


# execute only as the direct checker entrypoint
if __name__ == "__main__":
    check()
