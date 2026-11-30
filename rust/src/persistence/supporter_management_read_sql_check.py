#!/usr/bin/env python3
"""Verify held management reads against actual TypeScript and installed Sequelize."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
MODULE = PERSISTENCE / "supporter_management_read_sql.rs"
TESTS = PERSISTENCE / "supporter_management_read_sql_tests.rs"
ORACLE = PERSISTENCE / "supporter_management_read_sql_node_oracle.cjs"
API = SRC / "api/supporter_management.rs"
RUNTIME_READ = PERSISTENCE / "supporter_runtime_read.rs"
ADMISSION = PERSISTENCE / "supporter_management_admission.rs"
AUTH = SRC / "http/application_auth.rs"
GENERATED = SRC / "contract/generated_supporter.rs"
SNAPSHOT_SCALARS = SRC / "ssr/snapshot_scalars.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = {
    MODULE: "267a67ed280a83572669a9c632a98d5a2a31d2f4ef0d04bbe4747707ce379e13",
    TESTS: "f6f5a1edaae92155c2c9527bca93d3775127c699ba41f7dbdf722ee9463e7066",
    ORACLE: "a1fd18758000a55a9b63430e40ef3bd1200fceac673c76cad54617f41f92e7ec",
    API: "550c862a24b012b5c2455a0f111419ea62ef4dea996a7a02b5c59bdfb956e186",
    RUNTIME_READ: "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    ADMISSION: "33cb92bf84bafdaaad9b1c1eaf672f185de3e660da640fe358733af91bece74f",
    AUTH: "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    GENERATED: "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    SNAPSHOT_SCALARS: "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    ROOT
    / "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    ROOT
    / "server/models/SupporterAuthorityPolicy.ts": "311cc264c8719497778bd684bdac38f343ceb0a26f29f0152215c4dfce68b97a",
    ROOT
    / "server/models/FeatureFlagAllowlist.ts": "6af5c2e3843889fbe832a38178ec2b46e13542070d45bf881a48c28c472a792b",
    ROOT
    / "server/models/SupporterSubscription.ts": "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
    ROOT
    / "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


def digest(path: Path) -> str:
    """Hash one exact source or tool input in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # Keep validation memory independent of artifact size.
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def verify_pins() -> None:
    """Reject drift in every reviewed source, dependency, and executable."""
    # Bind each authority before any checker action executes.
    for path, expected in PINS.items():
        if digest(path) != expected:
            raise RuntimeError(f"changed Supporter management read authority: {path}")


def run(*command: object) -> str:
    """Run one deterministic command and retain merged diagnostics."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # Surface the exact command and complete diagnostic on failure.
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_root(path: Path) -> None:
    """Compose actual accepted modules without selecting a physical runtime."""
    path.write_text(
        f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
pub mod contract {{
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {{ pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }}
    #[path = r"{GENERATED}"] pub mod generated_supporter;
}}
pub mod ssr {{ #[path = r"{SNAPSHOT_SCALARS}"] pub mod snapshot_scalars; }}
#[path = r"{AUTH}"] pub mod application_auth;
pub mod http {{ pub use crate::application_auth; }}
#[path = r"{ADMISSION}"] pub mod supporter_management_admission;
pub mod api {{ #[path = r"{API}"] pub mod supporter_management; }}
pub mod persistence {{
    pub use crate::supporter_management_admission;
    #[path = r"{RUNTIME_READ}"] pub mod supporter_runtime_read;
    #[path = r"{MODULE}"] pub mod supporter_management_read_sql;
}}
""",
        encoding="utf-8",
    )


def text_binds(values: list[str]) -> str:
    """Render the Rust typed-bind debug form used by the closed fixture."""
    return "[" + ", ".join(f"Text({json.dumps(value)})" for value in values) + "]"


def expected_rows(observed: str) -> list[str]:
    """Normalize actual installed literals into ordered typed prepared binds."""
    expected_source = {
        "main": "SupporterCustomer,SupporterAuthorityPolicy,switch,FeatureFlagAllowlist,SupporterSubscription,clock,clock,admit:00000000-0000-4000-8000-000000000007:127.0.0.1,provider:future",
        "null-period": "SupporterCustomer,SupporterAuthorityPolicy,switch,FeatureFlagAllowlist,SupporterSubscription,admit:00000000-0000-4000-8000-000000000007:127.0.0.2,provider:null-period",
        "missing-customer": "SupporterCustomer",
        "missing-policy": "SupporterCustomer,SupporterAuthorityPolicy",
        "malformed-policy": "SupporterCustomer,SupporterAuthorityPolicy,switch,FeatureFlagAllowlist",
        "switch-short-circuit": "SupporterCustomer,SupporterAuthorityPolicy,switch,SupporterSubscription,admit:00000000-0000-4000-8000-000000000007:127.0.0.6,provider:sandbox-null",
    }
    arguments = {
        "customer": ["fixture-subject"],
        "policy": ["supporter-runtime-v1"],
        "allowlist": ["supporter-sandbox-authority", "fixture-subject"],
        "subscriptions": [
            "production",
            "scope-alpha",
            "sandbox",
            "scope'quoted",
            "00000000-0000-4000-8000-000000000007",
            "active",
            "billing-issue",
            "cancelled-active",
            "grace",
            "rc_billing",
        ],
    }
    sources = {}
    rows = []
    # Parse only the two closed oracle record types.
    for line in observed.splitlines():
        parts = line.split("\t")
        if parts[0] == "SUPPORTER_MANAGEMENT_READ_SOURCE":
            if len(parts) != 3:
                raise RuntimeError(f"invalid source observation: {line}")
            sources[parts[1]] = parts[2]
        elif parts[0] == "SUPPORTER_MANAGEMENT_READ_SQL":
            if len(parts) != 3 or parts[1] not in arguments:
                raise RuntimeError(f"invalid SQL observation: {line}")
            _, label, statement = parts
            values = arguments[label]
            # Replace each installed escaped literal exactly once in bind order.
            for position, value in enumerate(values, 1):
                literal = "'" + value.replace("'", "''") + "'"
                if statement.count(literal) != 1:
                    raise RuntimeError(
                        f"ambiguous installed literal {label}: {literal}"
                    )
                statement = statement.replace(literal, f"${position}")
            rows.append(
                "\t".join(
                    (
                        "SUPPORTER_MANAGEMENT_READ_SQL",
                        label,
                        statement,
                        text_binds(values),
                    )
                )
            )
        else:
            raise RuntimeError(f"unexpected oracle observation: {line}")
    if sources != expected_source:
        raise RuntimeError(f"actual management source branches changed: {sources}")
    if [row.split("\t", 2)[1] for row in rows] != list(arguments):
        raise RuntimeError(f"actual management statements changed: {rows}")
    return rows


def check() -> None:
    """Compare actual source behavior and focused debug/optimized Rust executions."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    if observed != run(NODE, ORACLE):
        raise RuntimeError("unstable actual Supporter management read observations")
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-management-read."
    ) as directory:
        temporary = Path(directory)
        root = temporary / "root.rs"
        write_root(root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            temporary / "root.rmeta",
        )
        # Require identical behavior under debug and optimized code generation.
        for profile in ("0", "3"):
            binary = temporary / f"tests-{profile}"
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
                "persistence::supporter_management_read_sql::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            rows = [
                line[line.index("SUPPORTER_MANAGEMENT_READ_SQL") :]
                for line in output.splitlines()
                if "SUPPORTER_MANAGEMENT_READ_SQL" in line
            ]
            if "test result: ok. 5 passed; 0 failed" not in output or rows != expected:
                raise RuntimeError(
                    f"candidate management reads changed:\n{output}\n{expected}"
                )
    verify_pins()
    print(
        "Actual Supporter management reads: 5 tests/profile, 6 source branches, "
        "4 complete installed Sequelize statements and ordered typed binds"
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
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PATH=/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            "TZ=America/Los_Angeles",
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
