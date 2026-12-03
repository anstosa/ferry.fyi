#!/usr/bin/env python3
"""Verify the actual owner terminal-location model, source, and prepared store."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
PARENT = SRC / "jobs/wsf_terminal_refresh_actual_check.py"
SQL = SRC / "persistence/admin_terminal_locations_sql.rs"
TESTS = SRC / "persistence/admin_terminal_locations_sql_tests.rs"
ORACLE = SRC / "persistence/admin_terminal_locations_sql_node_oracle.cjs"
EXPECTED_RUNTIME = "ADMIN_TERMINAL_RUNTIME\t342\tb98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d"
SOURCE_PINS = {
    "rust/src/jobs/wsf_terminal_refresh_actual_check.py": "af2d37e3a71e63b09f8b703d387fac09386d5977d34c4b13d42beb0a57a4c04a",
    "rust/src/persistence/admin_terminal_locations_sql.rs": "3ba93bb23976535c01b533dd3d7c9308d2aab7f1272f0684366cf1fec6428d9a",
    "rust/src/persistence/admin_terminal_locations_sql_tests.rs": "ef680cee34308337b47cadce39f575d20cae05c5ffe2b9813f9d0e32c63b3ecd",
    "rust/src/persistence/admin_terminal_locations_sql_node_oracle.cjs": "27a71782d620c6d17e7c73e58e6aea184bf7ac84c1b79fd412ce0d6f05cd0553",
    "rust/src/persistence/wsf_terminal_docks_sql.rs": "c7595150a7cd3de7ab848eef589d0d0b3157e87d25ea59e44cdd418ef0e30ac5",
    "rust/src/api/public_content_read.rs": "8752309c7dbc84284d155f20c3302c804a4edff6a18184a0f10320d4c6991089",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/spikes/js_number_text_tests.rs": "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    "rust/src/discovery/mod.rs": "5876faf568326b39702294f6124b5fe9344cb2e49aeea25f2c87d091dc846356",
    "rust/src/discovery/assetlinks.rs": "2448210fc3dced600cb78a48ee13d94a633c08558f02cfaf4b12eb655a27066d",
    "rust/src/discovery/assetlinks_contract.rs": "cf2ae8dac1fa57711ca20921f4961a7f9f95aef64974dd15a1aaa6d339f2a32c",
    "rust/src/discovery/robots.rs": "a48217f7f40e9f519f033de212b0fe4b4a7af107776dbc27670e887e0d3adbad",
    "rust/src/discovery/robots_contract.rs": "d6555938ce06d2e665ed18f961d227f44e775b30c5d6ff1412938b282b1de550",
    "rust/src/discovery/selection.rs": "ff5440b0d0145e0d1816a330981623775a4eb23a5505d00b9131b33f8a8299a1",
    "rust/src/http/cache.rs": "c93f64cfca37d00e99485e8e2397f881e88653bc3f88d39a8998d1c87971bbeb",
    "server/lib/terminalLocations.ts": "bf319f25b69c4854a5b54c7cbb12aaf9be381dcd8e42ba12f1e949f06cca3f94",
    "server/models/TerminalLocationSetting.ts": "c76bf08a41bc856dd2e946a77e381e4524240106120eee2b7eaf7a3e94176abd",
    "server/migrations/20261003000400-create-terminal-location-settings.js": "55e60b361890e068b7d4f2a61c3d9f1fbeaebf9490b261309e0493cf8ac057f9",
    "shared/contracts/terminalLocations.ts": "62f617944d1feddd4f4e8f8d9988d153c28f7cb060e4df0b174fc7e7f4168d7c",
    "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
}
FILTER = "persistence::admin_terminal_locations_sql::tests::"


def parent() -> dict:
    """Reuse the accepted actual WSF model graph without repeating its baseline."""
    return runpy.run_path(str(PARENT), run_name="admin_terminal_parent")


def verify_pins() -> None:
    """Reject changed authority bytes before and after validation."""
    for path, expected in SOURCE_PINS.items():
        with (ROOT / path).open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise RuntimeError(f"changed terminal-location authority: {path}")
    parent()["verify_pins"]()


def records(output: str, prefix: str) -> tuple[str, ...]:
    """Keep complete typed source observations in their invocation order."""
    return tuple(
        line[line.index(prefix) :] for line in output.splitlines() if prefix in line
    )


def check() -> None:
    """Compare full installed statements, binds and actual retained source projections."""
    verify_pins()
    wsf = parent()
    short, _, categories = wsf["parent"]()["parent"]()["launch"]()["parents"]()
    run, rust, node, ruff = (short[key] for key in ("run", "RUST", "NODE", "RUFF"))
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--check", "--no-cache", __file__)
    run(node, "--check", ORACLE)
    run(node, categories["PRETTIER"], "--check", ORACLE)
    run(rust / "rustfmt", "--edition=2024", "--check", SQL, TESTS)
    source = run(node, ORACLE)
    if source != run(node, ORACLE):
        raise RuntimeError("unstable actual terminal-location source")
    if records(source, "ADMIN_TERMINAL_RUNTIME\t") != (EXPECTED_RUNTIME,):
        raise RuntimeError("changed installed terminal-location runtime closure")
    expected_sql = records(source, "ADMIN_TERMINAL_SQL\t")
    expected_projection = records(source, "ADMIN_TERMINAL_SOURCE\t")
    if len(expected_sql) != 3 or len(expected_projection) != 1:
        raise RuntimeError("incomplete actual source cases")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-terminal-location-"
    ) as name:
        scratch = Path(name)
        root = scratch / "owner.rs"
        base = wsf["harness_text"](scratch)
        # compose the actual typed source owner and its accepted shared authorities
        for namespace, module in (
            ("api", SRC / "api/public_content_read.rs"),
            ("persistence", SQL),
        ):
            marker = f"pub mod {namespace} {{"
            if base.count(marker) != 1:
                raise RuntimeError(f"unexpected {namespace} graph")
            base = base.replace(
                marker, marker + f'\n#[path = r"{module}"] pub mod {module.stem};', 1
            )
        if "pub mod discovery" in base:
            raise RuntimeError("unexpected terminal location source module graph")
        root.write_text(
            base
            + f'\npub mod http {{ #[path = r"{SRC / "http/cache.rs"}"] pub mod cache; }}\n'
            + f'\n#[path = r"{SRC / "discovery/mod.rs"}"] pub mod discovery;\n',
            encoding="utf-8",
        )
        common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            *short["compile_dependencies"](scratch),
            root,
        )
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "owner.rmeta",
        )
        for profile in ("0", "3"):
            binary = scratch / f"owner-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(binary, FILTER, "--test-threads=1")
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(output)
            observed = run(
                binary,
                FILTER + "matches_actual_sql_and_source_rows",
                "--nocapture",
                "--test-threads=1",
            )
            if (
                records(observed, "ADMIN_TERMINAL_SQL\t") != expected_sql
                or records(observed, "ADMIN_TERMINAL_SOURCE\t") != expected_projection
            ):
                raise RuntimeError(f"actual SQL/source mismatch\n{source}\n{observed}")
    verify_pins()
    print(
        "Admin terminal locations: 4 tests/profile, 3 exact installed SQL statements/binds, one exact source list, 342 installed runtime files pinned"
    )


if __name__ == "__main__":
    verify_pins()
    command = parent()["parent"]()["parent"]()["launch"]()["parents"]()[2][
        "isolated_command"
    ]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
