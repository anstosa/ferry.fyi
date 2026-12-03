#!/usr/bin/env python3
"""Verify typed account ticket cache SQL against actual installed Sequelize owners."""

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
MODULE = PERSISTENCE / "user_ticket_cache_sql.rs"
TESTS = PERSISTENCE / "user_ticket_cache_sql_tests.rs"
ORACLE = PERSISTENCE / "user_ticket_cache_sql_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql.rs": "0d44390b141366db157c7693cb10f606ae29b0964b2e33a13abb2f452a332299",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql_tests.rs": "1cd745c330525af8bab45288247befa2b47864075678f20cad95ba0c3872dc24",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql_node_oracle.cjs": "84406f1862b06aa05d24272c9729bfd2185f5576cf6d07940f4bc10280842005",
    ROOT
    / "rust/src/api/tickets.rs": "71354ce9b2a942cc8e10fff164be3af47e6311e8817fd0e08d8ee0ff731b457d",
    ROOT
    / "rust/src/api/generated_ticket.rs": "4469be85e8ab91d2b9953669c47749476c37387be306334e445b2541df6b2f6d",
    ROOT
    / "rust/src/contract/generated_tickets.rs": "e469d5a3f60745d32ac8103943a490a918d03948a34b023843b05031c91f0389",
    ROOT
    / "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    ROOT
    / "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "server/lib/wsf/userTicketCache.ts": "071c48547ca4be669c8c52d0d047ee2ed9629ea39f7761ccd7f4e16d77c38bdd",
    ROOT
    / "server/models/UserTicket.ts": "81461f563f8c05984f78066cc89ad48d8bbf5671afbdc0188384caa78fa4fe3c",
    ROOT
    / "server/migrations/20260805000200-create-user-tickets.js": "5a96f812956c71a39fe4ec7ae5d93385d5ecfdadbb5160970df1742e6cb411ef",
    ROOT
    / "shared/contracts/tickets.ts": "f246df2341cead39534589f1b9e44572c069d414bfcd5b5fc059753a0617b563",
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
            raise RuntimeError(f"changed user ticket cache SQL authority: {source}")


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


# write the actual contract, ticket contract and persistence module ancestry
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
                f'#[path = r"{SRC / "contract/generated_tickets.rs"}"] pub mod generated_tickets;',
                "mod contract { pub use crate::core_contract::*; pub use crate::generated_tickets; }",
                "mod api {",
                f'#[path = r"{SRC / "api/tickets.rs"}"] pub mod tickets;',
                "}",
                "mod persistence {",
                f'#[path = r"{MODULE}"] pub mod user_ticket_cache_sql;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Compare complete actual SQL and typed logical values, never SQL substrings.
def verify_observations(observed: str) -> None:
    import json
    import re

    names = {
        "read": "READ",
        "write": "WRITE",
        "delete": "DELETE",
        "prune-empty": "PRUNE_EMPTY",
        "prune-nonempty": "PRUNE",
    }
    rust = MODULE.read_text()
    source = {
        "description": "fixture",
        "expirationDate": None,
        "id": "synthetic-ticket",
        "name": "test",
        "plu": "sample",
        "price": "0",
        "status": "fixture",
        "usesRemaining": 1,
    }
    rows = [line.split("\t") for line in observed.splitlines()]
    if [row[1] for row in rows if row[0] == "USER_TICKET_SQL"] != list(names):
        raise RuntimeError("actual cache statement coverage changed")
    for row in rows:
        if row[0] == "USER_TICKET_SQL":
            _, name, sql, raw_binds = row
            binds = json.loads(raw_binds)
            if name == "write":
                expected = [
                    "2026-11-25 12:00:00.456 +00:00",
                    "fixture-subject",
                    source,
                    "fixture-ticket",
                    "2026-11-25 12:34:56.789 +00:00",
                    "2026-11-25 12:34:56.789 +00:00",
                ]
                binds[2] = json.loads(binds[2])
                if binds != expected:
                    raise RuntimeError("actual upsert bind drift")
            else:
                if binds:
                    raise RuntimeError("expected literal source predicates")
                sql = sql.replace("'fixture-subject'", "$1")
                if name in {"read", "delete"}:
                    sql = sql.replace("'fixture-ticket'", "$2")
                elif name == "prune-nonempty":
                    sql = sql.replace(
                        "NOT IN ('fixture-ticket', 'fixture-other')",
                        "<> ALL($2::text[])",
                    )
            candidate = re.findall(
                rf'pub const USER_TICKET_{names[name]}_SQL: &str =\s*r#"([^\n]+)"#;',
                rust,
            )
            if candidate != [sql]:
                raise RuntimeError(f"complete {name} candidate SQL differs: {sql}")
        elif row[0] == "USER_TICKET_SOURCE":
            if json.loads(row[1]) != {
                "fresh": False,
                "sourceUpdatedAt": 1795608000.456,
                "ticket": source,
            }:
                raise RuntimeError("actual cache projection drift")
        elif row[0] == "USER_TICKET_RUNTIME":
            if row[1:] != [
                "342",
                "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d",
            ]:
                raise RuntimeError("loaded installed runtime authority drift")
        else:
            raise RuntimeError(f"unexpected source output: {row}")
    if [row[0] for row in rows].count("USER_TICKET_SOURCE") != 1 or [
        row[0] for row in rows
    ].count("USER_TICKET_RUNTIME") != 1:
        raise RuntimeError("missing exact result or runtime receipt")


# exercise actual Sequelize comparison and both Rust optimization profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    # exact full installed query shapes, with only literal-to-bind normalization
    if observed != run(NODE, ORACLE):
        raise RuntimeError("unstable actual ticket cache observations")
    verify_observations(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-user-ticket-cache-sql."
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
        # identical source bytes must pass debug and optimized focused tests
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
                "persistence::user_ticket_cache_sql::tests::",
                "--test-threads=1",
            )
            # keep focused-test count explicit to catch accidental coverage loss
            if "test result: ok. 5 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print("User ticket cache SQL: 5 focused tests/profile and 5 actual statements")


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
