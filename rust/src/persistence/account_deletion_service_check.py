#!/usr/bin/env python3
"""Verify actual account deletion transaction and SQL owner against actual installed Sequelize owners."""

from __future__ import annotations

import hashlib
import os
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
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = PERSISTENCE / "account_deletion_service.rs"
TESTS = PERSISTENCE / "account_deletion_service_tests.rs"
ORACLE = PERSISTENCE / "account_deletion_service_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/src/contract/generated_user.rs": "2a6ac4874ade14138a20ad4d15722edda1097d5a56e078e89a754593ff5f312a",
    ROOT
    / "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    ROOT
    / "rust/src/contract/generated_seo.rs": "b0454c57d9724509eb0be0d96e0c5a9fc4c35d482956fc5d4cb6b04c48d738d2",
    ROOT
    / "rust/src/contract/generated_alert_subscriptions.rs": "ea09f1471e05deedb1ca6d67fc412564b71c02b6279a22e476095c4b2bc47811",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    ROOT
    / "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    ROOT
    / "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    ROOT
    / "rust/src/api/user_delete_generated.rs": "83702cd59256b40b5fc4b15176a0733640dd7b2ec18b4531f6facccdfcbc8c6d",
    ROOT
    / "rust/src/api/user_delete.rs": "ced0ce41ed62dab639c3134d7edf1325bca27ae50103f018aca738740b74031f",
    ROOT
    / "rust/src/api/account_deletion_effects_tests.rs": "c17da3fba330adba7ac33a8bea56bfdee0d26db32e37a824b80b2800b2382119",
    ROOT
    / "rust/src/api/account_deletion_effects.rs": "2e6136d6cf71c6a95e290988099b843f802b9503d6dbf95e06cecd45f1b0703e",
    ROOT
    / "rust/src/persistence/account_deletion_service.rs": "f1494b015c1d9333f05e087839f193d930c3eaf75fbba39f6bedc24f816c74a5",
    ROOT
    / "rust/src/persistence/account_deletion_service_tests.rs": "48edafbb19bc6e119968c185cc5e5276a930ec06435af36f1de8d4d7625fb34a",
    ROOT
    / "rust/src/persistence/account_deletion_service_node_oracle.cjs": "e9ea7cefcfd290ac1b5b2d8873d3ca752e9a2326bbf651d038dbc16c751fd9cd",
    ROOT
    / "rust/src/persistence/account_deletion_supporter_sql.rs": "8aec8684770889e658e1acbb6cfe801db2eedf132b2322dea2544e48dd3ef547",
    ROOT
    / "rust/src/persistence/account_deletion_supporter_sql_tests.rs": "fed582075e856f1cb5aa90d8359d1a2a76adefc2471fc9a5d964cd371a09ccc9",
    ROOT
    / "rust/src/http/application_revocation.rs": "f29343c987ddb7aeea08caafdf39cabca304c166c96a4b9dd156a2377578b2c1",
    ROOT
    / "rust/src/http/js_safe_integer.rs": "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "rust/src/persistence/admin_session_revocation_sql.rs": "5752084a291bbcb7ce9f06724908cb0ed4443a5ac20e2aacbd4624dc13c9002f",
    ROOT
    / "rust/src/persistence/automatic_enrollment_cleanup.rs": "b94024ac589169fe5fe93e73c353045e5e8fa706488464e5cead06d23a46d8b0",
    ROOT
    / "rust/src/persistence/native_enrollment_revocation.rs": "e7bad882caac33d2d21f2a6623845421c9ae46cfb45fa55a22b53eada9a23412",
    ROOT
    / "rust/src/persistence/native_enrollment_sql.rs": "1ecdb9989be16cf788a861f5bbfb3038d5ae0bca9e74ae488240018e42830a77",
    ROOT
    / "rust/src/persistence/native_enrollment_sql_tests.rs": "e842733109c7a0ea2fc49e57a45f38ce72c17887ea0a8e260fbe85f99fcc5cb8",
    ROOT
    / "server/lib/accountDeletion.ts": "93d1b654a2c249c950bd993f965c239cc60cf974ecdca3911fb1a191e9b31f1f",
    ROOT
    / "server/lib/leaderboardPrivacy.ts": "9fdefee24c703c58391a09d7a5d72e947ae7361f5f090e071c1c063f067f64ff",
    ROOT
    / "server/lib/leaderboardAutomaticPolicy.ts": "87cf5a82900d7d119a60cb1edbb8a17c2018c539634309904855a7c02b2333ee",
    ROOT
    / "server/lib/leaderboards.ts": "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    ROOT
    / "server/lib/admin/sessionRevocation.ts": "d3c50581ab3d1dac86db96469309c2519c71367896d9af8a764576e311c1a5f8",
    ROOT
    / "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    ROOT
    / "server/lib/auth0Admin.ts": "e73393eb56345276f4844e801bd56e129b8c61d370101c72ddc95983c2712261",
    ROOT
    / "shared/contracts/leaderboards.ts": "194e4f8642ebe0f0513b406fd5cabe48fcb5f23bbec6b3caee01f2a4a4dbceea",
    ROOT
    / "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    ROOT
    / "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    ROOT
    / "server/models/SupporterSubscription.ts": "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
    ROOT
    / "server/models/FeatureFlag.ts": "e808077aafe2fca8c4f8e173a1a3b8cb6207a873498670f36f5677fc9dec78ae",
    ROOT
    / "server/models/FeatureFlagAllowlist.ts": "6af5c2e3843889fbe832a38178ec2b46e13542070d45bf881a48c28c472a792b",
    ROOT
    / "server/models/LeaderboardProfile.ts": "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
    ROOT
    / "server/models/LeaderboardAutomaticEnrollment.ts": "a81966cd8e9d058c43553e179def1d88ae82a38b994f9321154c1b6e0f399813",
    ROOT
    / "server/models/LeaderboardAutomaticCandidateReceipt.ts": "7ff0b04759ec8db383b013a0d7d5dd55d14d6a2e9c5e40c1c500df0dac1e7dcd",
    ROOT
    / "server/models/LeaderboardTerminalPresence.ts": "eaf873ce74a3bc5c03dde99a660f9ceede10fac9a1d194ca62d2ab29c5424556",
    ROOT
    / "server/models/LeaderboardCheckin.ts": "c4b448763a5245aea897a7993413598fee8d78ba552c98643ac5350964801f06",
    ROOT
    / "server/models/UserSettings.ts": "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
    ROOT
    / "server/models/UserTicket.ts": "81461f563f8c05984f78066cc89ad48d8bbf5671afbdc0188384caa78fa4fe3c",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


# hash one pinned source or tool in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source, schema, dependency, or tool drift
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # every reviewed byte must retain its accepted hash
        if digest(source) != expected:
            raise RuntimeError(f"changed account deletion source authority: {source}")


# run one deterministic command and retain merged diagnostics
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface the exact failed command and diagnostics
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# Compile actual accepted revocation and billing owners with the deletion transaction.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                "mod contract {",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod base;',
                "pub use base::*;",
                *(
                    f'#[path = r"{SRC / f"contract/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "generated_alert_subscriptions",
                        "generated_seo",
                        "generated_supporter",
                        "generated_user",
                    )
                ),
                "}",
                "mod http {",
                *(
                    f'#[path = r"{SRC / f"http/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "js_safe_integer",
                        "application_revocation",
                        "application_auth",
                    )
                ),
                "}",
                "mod api {",
                f'#[path = r"{SRC / "api/user_delete.rs"}"] pub mod user_delete;',
                f'#[path = r"{SRC / "api/account_deletion_effects.rs"}"] pub mod account_deletion_effects;',
                "}",
                "mod persistence {",
                *(
                    f'#[path = r"{SRC / f"persistence/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "account_deletion_supporter_sql",
                        "admin_session_revocation_sql",
                        "automatic_enrollment_cleanup",
                        "native_enrollment_revocation",
                        "native_enrollment_sql",
                        "account_deletion_service",
                    )
                ),
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Normalize only the exact fixture literals/typed arrays and actual model timestamp.
def expected_rows(observed: str) -> list[str]:
    import json

    subject = "fixture-subject"
    enrollment = "00000000-0000-4000-8000-000000000007"
    removed = "deleted:00000000-0000-4000-8000-000000000009"
    names = [
        "allow-parent",
        "allow-automatic",
        "profile-lock",
        "enrollment-lock",
        "receipt-lock",
        "presence-lock",
        "checkin-lock",
        "delete-receipts",
        "delete-enrollments",
        "anonymize-checkins",
        "delete-presences",
        "delete-profile",
        "delete-settings",
        "delete-tickets",
        "delete-allowlist",
    ]
    found = []
    trace_names = set()
    runtime = 0
    first_failure = 0
    result = []

    def text(value: str) -> str:
        return f"Text({json.dumps(value)})"

    for line in observed.splitlines():
        row = line.split("\t")
        if row[0] == "ACCOUNT_DELETE_SQL":
            _, label, sql, raw_binds = row
            binds = json.loads(raw_binds)
            found.append(label)
            if label in {"allow-parent", "allow-automatic"}:
                assert not binds
                flag = (
                    "leaderboards"
                    if label == "allow-parent"
                    else "automaticLeaderboardCheckins"
                )
                sql = sql.replace(f"'{flag}'", "$1").replace(f"'{subject}'", "$2")
                rendered = [text(flag), text(subject)]
            elif label in {"receipt-lock", "delete-receipts"}:
                assert not binds
                sql = sql.replace(f"IN ('{enrollment}')", "= ANY($1::uuid[])")
                rendered = [f"UuidArray([{json.dumps(enrollment)}])"]
            elif label == "anonymize-checkins":
                assert binds == [removed, "2026-11-25 12:34:56.789 +00:00", subject]
                rendered = [text(removed), "DateMillis(1795610096789)", text(subject)]
            else:
                assert not binds
                sql = sql.replace(f"'{subject}'", "$1")
                rendered = [text(subject)]
            result.append(
                f"ACCOUNT_DELETE_SQL\t{label}\t{sql}\t[{', '.join(rendered)}]"
            )
        elif row[0] == "ACCOUNT_DELETE_TRACE":
            assert row[1] not in trace_names
            trace_names.add(row[1])
            result.append(line)
        elif row[0] == "ACCOUNT_DELETE_FIRST_FAILURE":
            assert row[1:] == ["delete-tickets"]
            first_failure += 1
            result.append(line)
        elif row[0] == "ACCOUNT_DELETE_RUNTIME":
            assert row[1:] == [
                "342",
                "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d",
            ]
            runtime += 1
        else:
            raise RuntimeError(f"unexpected actual account deletion observation: {row}")
    if (
        found != names
        or trace_names
        != {"self", "blocked", "acknowledged", "owner", "identity-failure"}
        or runtime != 1
        or first_failure != 1
    ):
        raise RuntimeError("missing account deletion source evidence")
    return sorted(result)


# Compare actual source observations and focused debug/optimized candidate executions.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        MODULE,
        TESTS,
        SRC / "api/account_deletion_effects.rs",
        SRC / "api/account_deletion_effects_tests.rs",
    )
    observed = run(NODE, ORACLE)
    if observed != run(NODE, ORACLE):
        raise RuntimeError("unstable actual account-deletion source observations")
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-account-deletion-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        write_root(root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            temp / "root.rmeta",
        )
        for profile in ("0", "3"):
            binary = temp / f"tests-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                "-o",
                binary,
            )
            output = run(
                binary,
                "persistence::account_deletion_service::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            rows = []
            for line in output.splitlines():
                start = line.find("ACCOUNT_DELETE_")
                if start != -1:
                    rows.append(line[start:])
            if (
                "test result: ok. 10 passed; 0 failed" not in output
                or sorted(rows) != expected
            ):
                raise RuntimeError(
                    f"candidate account-deletion SQL or test changed:\n{output}\n{expected}"
                )
            output = run(
                binary, "api::account_deletion_effects::tests::", "--test-threads=1"
            )
            if "test result: ok. 3 passed; 0 failed" not in output:
                raise RuntimeError(output)
            output = run(
                binary,
                "persistence::account_deletion_supporter_sql::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 5 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print(
        "Actual account deletion: 10 transaction + 3 route-owner + 5 billing tests/profile, 15 complete installed statements/binds, 5 exact source transaction traces + first-rejection observation"
    )


if __name__ == "__main__":
    verify_pins()
    subprocess.run(
        [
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
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "HOME=/nonexistent",
            "PATH=/usr/bin:/bin",
            "LC_ALL=C",
            "NODE_ENV=test",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            "TZ=America/Los_Angeles",
            f"REPO_ROOT={ROOT}",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            str(Path(__file__).resolve()),
        ],
        check=True,
        env=os.environ.copy(),
    )
    verify_pins()
