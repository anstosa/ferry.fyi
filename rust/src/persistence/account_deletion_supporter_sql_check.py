#!/usr/bin/env python3
"""Verify actual account deletion billing and detachment SQL against actual installed Sequelize owners."""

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
MODULE = PERSISTENCE / "account_deletion_supporter_sql.rs"
TESTS = PERSISTENCE / "account_deletion_supporter_sql_tests.rs"
ORACLE = PERSISTENCE / "account_deletion_supporter_sql_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/src/persistence/account_deletion_supporter_sql.rs": "8aec8684770889e658e1acbb6cfe801db2eedf132b2322dea2544e48dd3ef547",
    ROOT
    / "rust/src/persistence/account_deletion_supporter_sql_tests.rs": "fed582075e856f1cb5aa90d8359d1a2a76adefc2471fc9a5d964cd371a09ccc9",
    ROOT
    / "rust/src/persistence/account_deletion_supporter_sql_node_oracle.cjs": "80809f4aeb9f0bc307bfbc71a629cff006d43070954f58a2505fed0a7904b10b",
    ROOT
    / "server/lib/accountDeletion.ts": "93d1b654a2c249c950bd993f965c239cc60cf974ecdca3911fb1a191e9b31f1f",
    ROOT
    / "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    ROOT
    / "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    ROOT
    / "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    ROOT
    / "server/models/SupporterSubscription.ts": "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
    ROOT
    / "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    ROOT
    / "server/migrations/20260825000100-add-supporter-ads-enabled.js": "50d9e43969473c7dd80349cc631ee27e8d708af0098dc7116145aa64cdae846c",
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
            raise RuntimeError(
                f"changed account deletion billing SQL authority: {source}"
            )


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


# Compile the actual typed billing SQL owner without selecting a physical driver.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code)]",
                "#![forbid(unsafe_code)]",
                "mod persistence {",
                f'#[path = r"{MODULE}"] pub mod account_deletion_supporter_sql;',
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Compare exact normalized installed statement text and logical typed binds.
def expected_rows(observed: str) -> list[str]:
    import json

    names = ["customer", "works", "subscriptions", "detach-read", "detach-update"]
    subject = "fixture-subject"
    customer_id = "00000000-0000-4000-8000-000000000007"
    found = []
    result = []
    source_cases = 0
    runtime_cases = 0
    for line in observed.splitlines():
        row = line.split("\t")
        if row[0] == "ACCOUNT_BILLING_SQL":
            _, label, sql, raw_binds = row
            binds = json.loads(raw_binds)
            found.append(label)
            if label in {"customer", "detach-read"}:
                assert not binds
                sql = sql.replace(f"'{subject}'", "$1")
                rendered = f"[Text({json.dumps(subject)})]"
            elif label in {"works", "subscriptions"}:
                assert not binds
                sql = sql.replace(f"'{customer_id}'", "$1")
                rendered = f"[Text({json.dumps(customer_id)})]"
            elif label == "detach-update":
                assert binds == [
                    "2026-11-25 12:00:00.000 +00:00",
                    "9007199254740994",
                    None,
                    "2026-11-25 12:34:56.789 +00:00",
                    customer_id,
                ]
                rendered = f"[DateMillis(1795608000000), BigInt({int(binds[1])}), Null, DateMillis(1795610096789), Text({json.dumps(customer_id)})]"
            else:
                raise RuntimeError(f"unexpected billing statement: {label}")
            result.append(f"ACCOUNT_BILLING_SQL\t{label}\t{sql}\t{rendered}")
        elif row[0] == "ACCOUNT_BILLING_SOURCE":
            assert row[1:] == [
                "active-by-work,strict-expiry,active-null,missing,detach-bigint"
            ]
            source_cases += 1
        elif row[0] == "ACCOUNT_BILLING_RUNTIME":
            assert row[1:] == [
                "342",
                "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d",
            ]
            runtime_cases += 1
        else:
            raise RuntimeError(f"unexpected actual billing observation: {row}")
    if found != names or source_cases != 1 or runtime_cases != 1:
        raise RuntimeError("missing actual billing source evidence")
    return result


# Compare actual source observations and focused debug/optimized candidate executions.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    if observed != run(NODE, ORACLE):
        raise RuntimeError("unstable actual account-billing source observations")
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-account-billing-sql."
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
                "persistence::account_deletion_supporter_sql::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            rows = []
            for line in output.splitlines():
                start = line.find("ACCOUNT_BILLING_SQL")
                if start != -1:
                    rows.append(line[start:])
            if "test result: ok. 5 passed; 0 failed" not in output or rows != expected:
                raise RuntimeError(
                    f"candidate account-billing SQL or test changed:\n{output}\n{expected}"
                )
    verify_pins()
    print(
        "Actual account deletion billing SQL: 5 tests/profile, 5 complete installed statements/binds and source guard branches"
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
