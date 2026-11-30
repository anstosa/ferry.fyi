#!/usr/bin/env python3
"""Verify held owner support lookup parity without providers, databases, or ports."""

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
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
SOURCE = API / "admin_user_support.rs"
SQL = PERSISTENCE / "admin_user_support_sql.rs"
TESTS = API / "admin_user_support_tests.rs"
ORACLE = API / "admin_user_support_node_oracle.cjs"
EXPECTED_RUNTIME = (
    "ADMIN_USER_SUPPORT_RUNTIME\t342\t"
    "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"
)
INPUTS = (
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    NODE,
    RUFF,
    BWRAP,
    PRETTIER,
    ROOT / "node_modules/typescript/lib/typescript.js",
    ROOT / "node_modules/sequelize/package.json",
    ROOT / "yarn.lock",
    SOURCE,
    SQL,
    TESTS,
    ORACLE,
    ROOT / "rust/src/http/application_auth.rs",
    ROOT / "rust/src/http/application_owner.rs",
    ROOT / "rust/src/jobs/alert_subscription_rules.rs",
    ROOT / "rust/src/contract/generated_alert_subscriptions.rs",
    ROOT / "rust/src/jobs/alert_metadata_normalization.rs",
    ROOT / "rust/spikes/js_whitespace.rs",
    ROOT / "rust/spikes/js_number_text.rs",
    ROOT / "server/controllers/api/admin.ts",
    ROOT / "server/controllers/api/admin/authorization.ts",
    ROOT / "server/controllers/api/admin/users.ts",
    ROOT / "server/lib/admin/users.ts",
    ROOT / "server/models/UserSettings.ts",
    ROOT / "server/models/LeaderboardProfile.ts",
    ROOT / "server/models/LeaderboardCheckin.ts",
    ROOT / "server/models/LeaderboardTerminalPresence.ts",
    ROOT / "shared/contracts/user.ts",
)
PINS: tuple[str, ...] = (
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "1fc4461888e85ed7cc236555cbb0e6b726a663374aeb86bd09e8140d2fd470f6",
    "2a2b026bef8f61eacfca726560c6cf6448c6219bde984a9a2ea2e4a2f5603e18",
    "49325138b2ddace2493ba9dbf5fceb15febb44a351444efb8552ba4982e11257",
    "cff64487948e580836016fbe1338e29fcec47391f14e73da6286d08c7521c888",
    "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    "31742def17ee03a8c5d8535e936c7dbd4700285448fa3feaf23ff8ae54c18161",
    "ea09f1471e05deedb1ca6d67fc412564b71c02b6279a22e476095c4b2bc47811",
    "178f40fbd4cc72d0cee4f4fdfa6db81c6d57d4551dbe2f892e737be5949223fb",
    "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "ba2326057dc2f15352c4b79836760d8445c5517928793c2a10018a1a7cb8b248",
    "05b8904611ce3bcbd82d7edac045162e1d77e355328204f3f33c5747205e4093",
    "4375c591e771add0e3f2bb3299b99d80e285c849f754a1123e40819e7b622c57",
    "eb2b6b27d5292dfe5820f41c4095feb933f5708542685a9f99fa7b6e32703a5b",
    "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
    "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
    "c4b448763a5245aea897a7993413598fee8d78ba552c98643ac5350964801f06",
    "eaf873ce74a3bc5c03dde99a660f9ceede10fac9a1d194ca62d2ab29c5424556",
    "cc97070ee0ec110c0c178a996eadf98b29625a069d4168572aeca36d1913b45c",
)


def digest(path: Path) -> str:
    """Hash one direct validation input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_inputs() -> None:
    """Reject incomplete or changed source, tool, and implementation inputs."""
    # require one immutable pin for every declared direct input
    if len(PINS) != len(INPUTS):
        raise RuntimeError("admin user support proof pins are incomplete")
    # fail closed on the first changed proof input
    for path, expected in zip(INPUTS, PINS, strict=True):
        if digest(path) != expected:
            raise RuntimeError(f"changed admin user support input: {path}")


def run(*command: object) -> str:
    """Run one bounded command with network and credential inputs unavailable."""
    return subprocess.check_output(
        [str(part) for part in command],
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": "/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
        stderr=subprocess.STDOUT,
        text=True,
    )


def records(output: str, prefix: str) -> tuple[str, ...]:
    """Retain complete oracle records in their source order."""
    return tuple(
        line[line.index(prefix) :] for line in output.splitlines() if prefix in line
    )


def check() -> None:
    """Compare actual TypeScript and installed Sequelize with both Rust profiles."""
    verify_inputs()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--check", "--no-cache", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, SQL, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    source = run(NODE, ORACLE)
    # reject nondeterministic installed statements or projections
    if source != run(NODE, ORACLE):
        raise RuntimeError("unstable admin user support source oracle")
    installed = records(source, "ADMIN_USER_SUPPORT_INSTALLED_SQL\t")
    prepared = records(source, "ADMIN_USER_SUPPORT_SQL\t")
    projections = records(source, "ADMIN_USER_SUPPORT_SOURCE\t")
    if len(installed) != 6 or len(prepared) != 6 or len(projections) != 1:
        raise RuntimeError(f"incomplete admin user support oracle:\n{source}")
    if records(source, "ADMIN_USER_SUPPORT_SIBLINGS\t") != (
        "ADMIN_USER_SUPPORT_SIBLINGS\t6\t5",
    ):
        raise RuntimeError("source sibling retention changed")
    if records(source, "ADMIN_USER_SUPPORT_REJECTION_ORDER\t") != (
        "ADMIN_USER_SUPPORT_REJECTION_ORDER\tprofile-before-settings",
    ):
        raise RuntimeError("source first-rejection order changed")
    if records(source, "ADMIN_USER_SUPPORT_IDENTITY\t") != (
        "ADMIN_USER_SUPPORT_IDENTITY\tvalidation\temail-only\tsubject-only",
    ):
        raise RuntimeError("source identity authority changed")
    if records(source, "ADMIN_USER_SUPPORT_OWNER\t") != (
        "ADMIN_USER_SUPPORT_OWNER\t403\t400\tcomposed-before-users",
    ):
        raise RuntimeError("owner route composition changed")
    if records(source, "ADMIN_USER_SUPPORT_RUNTIME\t") != (EXPECTED_RUNTIME,):
        raise RuntimeError("installed admin user support runtime changed")
    projection = projections[0]
    # private source values must never cross the returned projection
    for private in (
        "private-token",
        "private-ticket",
        "auth0Metadata",
        "supporterBadge",
    ):
        if private in projection:
            raise RuntimeError(f"private support value leaked: {private}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-user-support-"
    ) as directory:
        scratch = Path(directory)
        common = ("--edition=2024", "--test", "-Dwarnings", TESTS)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "admin-user-support.rmeta",
        )
        # require identical behavior under debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"admin-user-support-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(binary, "--test-threads=1")
            if "test result: ok. 33 passed; 0 failed" not in output:
                raise RuntimeError(output)
            observed = run(
                binary,
                "emits_exact_installed_sql_and_bind_evidence",
                "--nocapture",
                "--test-threads=1",
            )
            if records(observed, "ADMIN_USER_SUPPORT_SQL\t") != prepared:
                raise RuntimeError(
                    f"prepared SQL mismatch at opt-level {profile}\n{source}\n{observed}"
                )
    verify_inputs()
    owner_hashes = ", ".join(
        f"{path.name}={digest(path)[:12]}"
        for path in (
            ROOT / "server/controllers/api/admin/users.ts",
            ROOT / "server/lib/admin/users.ts",
            ROOT / "server/models/UserSettings.ts",
            ROOT / "server/models/LeaderboardProfile.ts",
            ROOT / "server/models/LeaderboardCheckin.ts",
            ROOT / "server/models/LeaderboardTerminalPresence.ts",
        )
    )
    print(
        "Admin user support: 6 exact installed and prepared SQL statements, one exact "
        "privacy projection, rejection order, sibling retention, owner composition, "
        "and 33 Rust tests "
        f"passed in debug and optimized profiles; owners {owner_hashes}"
    )


if __name__ == "__main__":
    verify_inputs()
    isolation = [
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
        "LC_ALL=C",
        "PATH=/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE=1",
        "TMPDIR=/dev/shm",
        "TZ=UTC",
        "/usr/bin/python3",
        "-I",
        "-c",
        "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
        str(Path(__file__).resolve()),
    ]
    subprocess.run(isolation, check=True, env=os.environ.copy())
    verify_inputs()
