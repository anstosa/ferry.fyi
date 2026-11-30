#!/usr/bin/env python3
"""Verify the actual ticket-settings source, installed model, and prepared owner."""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
SQL = SRC / "persistence/admin_ticket_settings_sql.rs"
TESTS = SRC / "persistence/admin_ticket_settings_sql_tests.rs"
ORACLE = SRC / "persistence/admin_ticket_settings_sql_node_oracle.cjs"
FILTER = "persistence::admin_ticket_settings_sql::tests::"
PINS = {
    "rust/src/contract/generated_tickets.rs": "e469d5a3f60745d32ac8103943a490a918d03948a34b023843b05031c91f0389",
    "rust/src/api/admin_ticket_settings.rs": "c6d24f29702be74f24b731ead3a2bd74c9bce5e0b1aed0ac719ae4eccec53d92",
    "rust/src/api/generated_ticket.rs": "4469be85e8ab91d2b9953669c47749476c37387be306334e445b2541df6b2f6d",
    "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    "rust/src/persistence/admin_ticket_settings_sql.rs": "255e5fef04972a7cfef949f1f9c16c276d422550f8732dd18f7ffe9fb1906bc1",
    "rust/src/persistence/admin_ticket_settings_sql_tests.rs": "b428dad845220858369e415b8a078f4c9d066672e57f40b2abc905d99ee22ed9",
    "rust/src/persistence/admin_ticket_settings_sql_node_oracle.cjs": "63747a3c7dc0510ac1a5dc5609bae76ec198ad9f3b71b74e6b87ec2799b82f39",
    "server/lib/wsf/ticketSettings.ts": "628f8358f47394d4183cb2ea81c342ad6dfb1ef9ad26c697bae71791a7821600",
    "server/models/TicketLookupControl.ts": "36ad11db427b0c38c03e4b99c69bd774090152b2acce0bf74f488b1f5f07f4ff",
    "server/migrations/20260805000100-create-ticket-lookup-controls.js": "cbe477a29a6a06e27dc1422371e70ca07c5053ce5f5217e4eafc515546007ee3",
    "shared/contracts/tickets.ts": "f246df2341cead39534589f1b9e44572c069d414bfcd5b5fc059753a0617b563",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
}
EXPECTED_RUNTIME = "ADMIN_TICKET_RUNTIME\t342\tb98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"


def verify_pins() -> None:
    """Reject any changed authority before or after execution."""
    # pin each authority
    for relative, expected in PINS.items():
        with (ROOT / relative).open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        # reject drift
        if actual != expected:
            raise RuntimeError(f"changed ticket settings authority: {relative}")


def run(*command: object) -> str:
    """Run one no-network command with deterministic process inputs."""
    result = subprocess.run(
        tuple(map(str, command)),
        cwd=ROOT,
        env={
            "CI": "1",
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "NODE_ENV": "test",
            "PATH": "/home/linuxbrew/.linuxbrew/bin:/home/ubuntu/n/bin:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
            "TZ": "America/Los_Angeles",
        },
        check=True,
        capture_output=True,
        text=True,
    )
    return result.stdout


def normalize_oracle(output: str) -> str:
    """Remove only Sequelize's random temporary function delimiter."""
    return re.sub(r"\$func_[0-9a-f]+\$", "$func_PINNED$", output)


def record(output: str, label: str) -> str:
    """Select exactly one complete labeled observation."""
    rows = [line for line in output.splitlines() if line.startswith(label)]
    # require one observation
    if len(rows) != 1:
        raise RuntimeError(f"expected one {label!r}, got {len(rows)}")
    return rows[0]


def check() -> None:
    """Compare source behavior and installed SQL before compiling both profiles."""
    verify_pins()
    run("ruff", "check", "--no-cache", __file__)
    run("ruff", "format", "--check", "--no-cache", __file__)
    run("node", "--check", ORACLE)
    run("node", ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run("rustfmt", "--edition=2024", "--check", SQL, TESTS)
    oracle = run("node", ORACLE)
    # reject nondeterminism
    if normalize_oracle(oracle) != normalize_oracle(run("node", ORACLE)):
        raise RuntimeError("unstable actual ticket settings oracle")
    # pin installed closure
    if record(oracle, "ADMIN_TICKET_RUNTIME\t") != EXPECTED_RUNTIME:
        raise RuntimeError("changed installed ticket settings runtime")
    select = record(oracle, "ADMIN_TICKET_SQL\tselect\t")
    update = record(oracle, "ADMIN_TICKET_SQL\tupdate\t")
    insert = record(oracle, "ADMIN_TICKET_SQL\tinsert\t")
    source = record(oracle, "ADMIN_TICKET_SOURCE\t")
    # verify singleton select
    if 'WHERE "TicketLookupControl"."key" = \'wave2go\';' not in select:
        raise RuntimeError("changed installed singleton select")
    # verify dirty update
    if (
        'UPDATE "TicketLookupControls" SET "userAgentProfile"=$1,"updatedAt"=$2 WHERE "key" = $3'
        not in update
    ):
        raise RuntimeError("changed installed dirty update")
    # verify conflict insert
    for fragment in (
        'INSERT INTO "TicketLookupControls"',
        "'wave2go','identified-contact'",
        "EXCEPTION WHEN unique_violation",
        "RETURNING * INTO response",
    ):
        # require each semantic
        if fragment not in insert:
            raise RuntimeError(f"changed installed create behavior: {fragment}")
    # verify actual projections
    if (
        '"selectedUserAgentProfile":"identified-contact"' not in source
        or '"selectedUserAgentProfile":"identified-product"' not in source
        or '"cacheTtlSeconds":1800' not in source
    ):
        raise RuntimeError("changed actual ticket settings source projection")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ticket-settings-"
    ) as name:
        scratch = Path(name)
        root = scratch / "owner.rs"
        root.write_text(
            "#![forbid(unsafe_code)]\n"
            "pub mod contract {"
            f'#[path = r"{SRC / "contract/generated_tickets.rs"}"] '
            "pub mod generated_tickets; }\n"
            "pub mod api { pub mod admin_ticket_settings {"
            "pub use crate::contract::generated_tickets::{"
            "TICKET_LOOKUP_USER_AGENT_PROFILES, "
            "TicketLookupAdminSettings as AdminTicketLookupSettings, "
            "TicketLookupUserAgentProfile, TicketLookupUserAgentProfileId}; } }\n"
            "pub mod persistence {"
            f'#[path = r"{SRC / "persistence/keyed_find_or_create.rs"}"] '
            "pub mod keyed_find_or_create;"
            f'#[path = r"{SQL}"] pub mod admin_ticket_settings_sql; }}\n',
            encoding="utf-8",
        )
        common = ("--edition=2024", "--test", "-Dwarnings", root)
        run("clippy-driver", *common, "--emit=metadata", "-o", scratch / "owner.rmeta")
        # verify both profiles
        for profile in ("0", "3"):
            binary = scratch / f"owner-{profile}"
            run("rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(binary, FILTER, "--test-threads=1")
            # require all focused tests
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(output)
            observed = run(
                binary,
                FILTER + "find_or_create_paths_and_sql_match_source",
                "--nocapture",
                "--test-threads=1",
            )
            # verify prepared semantics
            for prepared in (
                'WHERE "TicketLookupControl"."key" = $1;',
                'ON CONFLICT ("key") DO NOTHING RETURNING',
                'SET "userAgentProfile"=$1,"updatedAt"=$2 WHERE "key" = $3;',
            ):
                # require each statement
                if prepared not in observed:
                    raise RuntimeError(f"missing prepared semantic: {prepared}")
    verify_pins()
    print(
        "Admin ticket settings: 4 tests/profile, 3 actual installed SQL observations, exact source projection and runtime closure"
    )


if __name__ == "__main__":
    # isolate only once
    if os.environ.get("FERRY_TICKET_SETTINGS_ISOLATED") == "1":
        check()
    else:
        command = [
            "/usr/bin/bwrap",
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
            "/usr/bin/env",
            "FERRY_TICKET_SETTINGS_ISOLATED=1",
            "python3",
            "-I",
            str(Path(__file__).resolve()),
        ]
        subprocess.run(command, check=True, env=os.environ.copy())
