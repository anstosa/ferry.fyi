#!/usr/bin/env python3
"""Verify notification policy/runtime SQL against actual TypeScript and Sequelize."""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
SQL = SRC / "persistence/admin_notification_status_sql.rs"
TESTS = SRC / "persistence/admin_notification_status_sql_tests.rs"
ORACLE = SRC / "persistence/admin_notification_status_sql_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = {
    ROOT
    / "rust/src/persistence/admin_notification_status_sql.rs": "3cd602d1d61c848d8ba0c9859cdf10753cef6ce8045ea6877804e061db2f5daa",
    ROOT
    / "rust/src/persistence/admin_notification_status_sql_tests.rs": "4875a752ca4aa043ff1c248d264c5a374cad24df1f487bc01b47e8a2bceb1f8e",
    ROOT
    / "rust/src/persistence/admin_notification_status_sql_node_oracle.cjs": "89421c56a5206228182dcc5715c50eec4618bfd843857b13b07ecde2d70af24e",
    ROOT
    / "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    ROOT
    / "rust/src/api/admin_notification_status.rs": "c1875ca037cdd04986e00acd88f26b0960a56d2a925d998e01dfd5f9fd12a5d2",
    ROOT
    / "rust/src/api/admin_notification_policy.rs": "01ca414e025d4776227eb9b7ba59dec8c76e4e951a1e5c903545a055e1af5b84",
    ROOT
    / "server/lib/admin/notificationPolicy.ts": "fc0e3d24babae68e58e70b0056496832f7cdaf27cf7587023d83eb05babcc9e3",
    ROOT
    / "server/lib/admin/notificationStatus.ts": "aea9ce9cacc36bf8a8df8af611e329d786c73e02790004573b7796feaa4edb39",
    ROOT
    / "server/models/NotificationControl.ts": "edf8d37720eeff3ecbb4031c574678af5fa9ddbc017197173f77d46db57af61e",
    ROOT
    / "server/models/NotificationRuntimeStatus.ts": "af88017e64e634d87546a906acf08ed875e49bc9794583ee65541e1094a4c01a",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    ROOT
    / "server/migrations/20260724000700-create-notification-controls.js": "20d356f3a2e5e3b205237e9f556ae06607ecd6ddbe927f069f9d0782cb21d393",
    ROOT
    / "server/migrations/20260724001000-create-notification-runtime-statuses.js": "3f850c01299da20fe9a57fa6c7dc80ad842c9fb12c0368a16b26c9fd4400d8da",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}
EXPECTED_SOURCE = 'ADMIN_NOTIFICATION_SOURCE\t{"dashboard":{"channels":{"push":{"inFlight":3,"queueState":"active","queued":2,"requestResult":"failed"}},"inFlight":3,"policy":{"paused":false},"queueState":"active","queued":2,"requestResult":"failed"},"paused":true}'
EXPECTED_RUNTIME = "ADMIN_NOTIFICATION_RUNTIME\t342\tb98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"
EXPECTED_BINDS = {
    "control-update": '[true,"2026-11-25 12:34:56.789 +00:00","global"]',
    "status-queued": '[3,"2026-11-25 12:39:56.789 +00:00","2026-11-25 12:34:56.789 +00:00","push"]',
    "status-dequeued": '[4,0,"2026-11-25 12:39:56.789 +00:00","2026-11-25 12:34:56.789 +00:00","push"]',
    "status-finished": '["unavailable","2026-11-25 12:39:56.789 +00:00","2026-11-25 12:34:56.789 +00:00","push"]',
    "control-insert": '["global",false,"2026-11-25 12:34:56.789 +00:00","2026-11-25 12:34:56.789 +00:00"]',
    "status-insert": '["push",null,0,0,null,"2026-11-25 12:34:56.789 +00:00","2026-11-25 12:34:56.789 +00:00"]',
    "status-reset": '[null,0,0,null,"2026-11-25 12:34:56.789 +00:00","push"]',
}


# Hash one exact authority in bounded chunks.
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as stream:
        # hash bounded chunks without retaining file contents
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# Reject changed source, dependency, or tool bytes.
def verify_pins() -> None:
    # reject any unreviewed authority drift
    for path, expected in PINS.items():
        # compare exact content bytes
        if digest(path) != expected:
            raise RuntimeError(f"changed notification SQL authority: {path}")


# Run one deterministic local command and preserve diagnostics.
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # preserve the complete failing diagnostic
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# Select one Rust prepared SQL constant by exact name.
def rust_sql(name: str) -> str:
    source = SQL.read_text(encoding="utf-8")
    matches = re.findall(rf'pub const {name}: &str =\s*r#"([^\n]+)"#;', source)
    # require one unambiguous prepared statement owner
    if len(matches) != 1:
        raise RuntimeError(f"missing exact SQL constant {name}")
    return matches[0]


# Compare all complete installed SQL shapes and logical values.
def verify_oracle(output: str) -> None:
    rows = [
        line for line in output.splitlines() if line.startswith("ADMIN_NOTIFICATION_")
    ]
    source = [row for row in rows if row.startswith("ADMIN_NOTIFICATION_SOURCE\t")]
    runtime = [row for row in rows if row.startswith("ADMIN_NOTIFICATION_RUNTIME\t")]
    sql_rows = [
        row.split("\t", 3) for row in rows if row.startswith("ADMIN_NOTIFICATION_SQL\t")
    ]
    # require the complete source and installed-runtime closure
    if (
        source != [EXPECTED_SOURCE]
        or runtime != [EXPECTED_RUNTIME]
        or len(sql_rows) != 10
    ):
        raise RuntimeError(f"incomplete actual notification source evidence:\n{output}")
    actual = {label: (sql, binds) for _, label, sql, binds in sql_rows}
    # reject missing or unexpected operation classes
    if set(actual) != {
        "control-select",
        "control-update",
        "status-select",
        "status-lock",
        "status-queued",
        "status-dequeued",
        "status-finished",
        "control-insert",
        "status-insert",
        "status-reset",
    }:
        raise RuntimeError(f"unexpected actual SQL labels: {actual.keys()}")
    # Normalize only source literal primary keys into typed prepared parameters.
    expected = {
        "control-select": rust_sql("NOTIFICATION_CONTROL_SELECT_SQL"),
        "control-update": rust_sql("NOTIFICATION_CONTROL_UPDATE_SQL"),
        "status-select": rust_sql("NOTIFICATION_STATUS_SELECT_SQL"),
        "status-lock": rust_sql("NOTIFICATION_STATUS_LOCK_SQL"),
        "status-queued": rust_sql("NOTIFICATION_STATUS_QUEUED_SQL"),
        "status-dequeued": rust_sql("NOTIFICATION_STATUS_DEQUEUED_SQL"),
        "status-finished": 'UPDATE "NotificationRuntimeStatuses" SET "requestResult"=$1,"expiresAt"=$2,"updatedAt"=$3 WHERE "channel" = $4',
        "status-reset": rust_sql("NOTIFICATION_STATUS_RESET_SQL"),
    }
    # compare each complete prepared operation
    for label, candidate in expected.items():
        sql, binds = actual[label]
        # normalize only installed literal singleton keys
        if label == "control-select":
            sql = sql.replace("'global'", "$1")
        elif label in {"status-select", "status-lock"}:
            sql = sql.replace("'push'", "$1")
        # retain every other byte exactly
        if sql != candidate:
            raise RuntimeError(f"complete {label} SQL differs:\n{sql}\n{candidate}")
        # compare complete logical bind values and order
        if binds != EXPECTED_BINDS.get(label, "[]"):
            raise RuntimeError(f"logical {label} binds differ: {binds}")
    # Prepared find-or-create inserts add only the exact primary-key conflict branch.
    # compare both insert owners independently
    for label, constant, duplicate in (
        ("control-insert", "NOTIFICATION_CONTROL_INSERT_SQL", ("$3,$3", "$3,$4")),
        ("status-insert", "NOTIFICATION_STATUS_INSERT_SQL", ("$6,$6", "$6,$7")),
    ):
        candidate = rust_sql(constant).replace(*duplicate)
        candidate = re.sub(r" ON CONFLICT \([^)]*\) DO NOTHING", "", candidate)
        # allow only the reviewed conflict and timestamp normalization
        if actual[label][0] != candidate:
            raise RuntimeError(
                f"complete {label} SQL differs:\n{actual[label][0]}\n{candidate}"
            )
        # compare complete insert bind values and order
        if actual[label][1] != EXPECTED_BINDS[label]:
            raise RuntimeError(f"logical {label} binds differ")


# Write the actual API and held SQL module graph.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                "mod api {",
                "pub mod admin_notification_policy {",
                "#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub enum NotificationRequestResult { Accepted, Failed, Paused, Unavailable }",
                "#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub enum NotificationQueueState { Active, NotQueued }",
                "#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub struct NotificationPolicy { pub paused: bool }",
                "#[derive(Clone,Debug,PartialEq)] pub struct NotificationChannelDashboard { pub in_flight:f64,pub queue_state:NotificationQueueState,pub queued:f64,pub request_result:Option<NotificationRequestResult> }",
                "#[derive(Clone,Debug,PartialEq)] pub struct NotificationChannels { pub push:NotificationChannelDashboard }",
                "#[derive(Clone,Debug,PartialEq)] pub struct NotificationDashboard { pub channels:NotificationChannels,pub in_flight:f64,pub policy:NotificationPolicy,pub queue_state:NotificationQueueState,pub queued:f64,pub request_result:Option<NotificationRequestResult> }",
                "}",
                f'#[path = r"{SRC / "api/admin_notification_status.rs"}"] pub mod admin_notification_status;',
                "}",
                "mod persistence {",
                f'#[path = r"{SRC / "persistence/keyed_find_or_create.rs"}"] pub mod keyed_find_or_create;',
                f'#[path = r"{SQL}"] pub mod admin_notification_status_sql;',
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Verify source/SQL parity and both Rust optimization profiles.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--check", "--no-cache", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", SQL, TESTS)
    output = run(NODE, ORACLE)
    # require deterministic source and installed-model evidence
    if output != run(NODE, ORACLE):
        raise RuntimeError("unstable actual notification SQL oracle")
    verify_oracle(output)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-notification-sql."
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
        # exercise debug and optimized integer/timestamp behavior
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
            result = run(
                binary,
                "persistence::admin_notification_status_sql::tests::",
                "--test-threads=1",
            )
            # require every focused test in each profile
            if "test result: ok. 8 passed; 0 failed" not in result:
                raise RuntimeError(result)
    verify_pins()
    print(
        "Admin notification status SQL: 8 tests/profile and 12 exact source/installed-SQL observations"
    )


# select the isolated child or its network-disabled supervisor
if __name__ == "__main__":
    # run assertions only inside the bounded sandbox
    if os.environ.get("FERRY_NOTIFICATION_SQL_ISOLATED") == "1":
        check()
    else:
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
                "CI=1",
                "HOME=/nonexistent",
                "LC_ALL=C",
                "NODE_DISABLE_COMPILE_CACHE=1",
                "NODE_ENV=test",
                "PATH=/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE=1",
                "TMPDIR=/dev/shm",
                "TZ=America/Los_Angeles",
                "FERRY_NOTIFICATION_SQL_ISOLATED=1",
                "/usr/bin/python3",
                "-I",
                str(Path(__file__).resolve()),
            ],
            check=True,
            env=os.environ.copy(),
        )
