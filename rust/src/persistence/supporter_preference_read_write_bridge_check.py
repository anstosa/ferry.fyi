#!/usr/bin/env python3
"""Verify the actual preference transaction through the retained admission/status bridge."""

import hashlib
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from supporter_status_read_bridge_check import (
    HERE,
    ROOT,
    RUFF,
    RUST,
    SRC,
    run,
    verify_pins,
)

MODULE = HERE / "supporter_preference_read_write_bridge.rs"
TESTS = HERE / "supporter_preference_read_write_bridge_tests.rs"
PINS = {
    "rust/src/persistence/supporter_preference_application_check.py": "e5053758c8a33ac9d8a2cecc6eae8fb51b38d2ba72760a6b251fb9504eaaf2d9",
    "rust/src/persistence/supporter_preference_application_tests.rs": "5dd1a3adbd23d7a4936e46b18afb9d725a0562aba0cb3e5f67c33ee31d95399d",
    "rust/src/persistence/supporter_preference_application.rs": "3482830bb282b3105c6448420b6a939a9a8b49ad5ae3ed4a27a439f709eb6c90",
    "rust/src/persistence/supporter_status_read_bridge_check.py": "f76865b40a8708eda97f8fed4171611fed4efe5087014868c7a2663437c220cd",
    "rust/src/persistence/supporter_preference_read_write_bridge_tests.rs": "a901a29680e2e226e12b8d0ae19d1323f0613bbc4923114bad8012b68d1c682e",
    "rust/src/persistence/supporter_preference_read_write_bridge.rs": "963b8cb7e4ff7caa951f7404e79d86ba56749b2976a3e094a94df20c5b4888c1",
}


# preserve the exact reviewed source graph and fixture dependencies
def verify():
    verify_pins()
    for name, expected in PINS.items():
        with (ROOT / name).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, name


# compile the actual combined source owners and run both fixture suites
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-preference-bridge."
    ) as directory:
        temp = Path(directory)
        status_source = HERE / "supporter_status_read_bridge.rs"
        copied_status = temp / status_source.name
        combined = temp / "status_and_preference_tests.rs"
        combined.write_text(
            (HERE / "supporter_status_read_bridge_tests.rs").read_text()
            + "\n"
            + TESTS.read_text()
        )
        text = status_source.read_text()
        include = '#[path = "supporter_status_read_bridge_tests.rs"]'
        assert text.count(include) == 1
        # join the exact existing fixture without copying business source into a new implementation
        copied_status.write_text(text.replace(include, f'#[path = "{combined}"]'))
        root = temp / "root.rs"
        root.write_text(f'''#![forbid(unsafe_code)]
#![expect(clippy::duplicate_mod, reason = "pinned owners independently include the accepted JS whitespace helper")]
pub mod http {{
#[path = "{SRC}/http/js_safe_integer.rs"] pub mod js_safe_integer;
#[path = "{SRC}/http/application_revocation.rs"] pub mod application_revocation;
}}
pub mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
pub mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
pub mod persistence {{
#[path = "{HERE}/account_deletion_supporter_sql.rs"] pub mod account_deletion_supporter_sql;
#[path = "{HERE}/admin_session_revocation_sql.rs"] pub mod admin_session_revocation_sql;
#[path = "{HERE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{HERE}/supporter_customer_admission.rs"] pub mod supporter_customer_admission;
#[path = "{HERE}/supporter_status_application.rs"] pub mod supporter_status_application;
#[path = "{copied_status}"] pub mod supporter_status_read_bridge;
#[path = "{HERE}/supporter_preference_application.rs"] pub mod supporter_preference_application;
#[path = "{MODULE}"] pub mod supporter_preference_read_write_bridge;
}}
''')
        flags = ["--edition=2024", "--test", "-Dwarnings", root]
        run(
            RUST / "clippy-driver", *flags, "--emit=metadata", "-o", temp / "root.rmeta"
        )
        # exercise the actual joined source under unoptimized and release profiles
        for profile in ("0", "3"):
            binary = temp / f"test-{profile}"
            run(RUST / "rustc", *flags, "-C", f"opt-level={profile}", "-o", binary)
            output = run(
                binary, "supporter_status_read_bridge::tests::", "--test-threads=1"
            )
            assert "test result: ok. 7 passed; 0 failed" in output, output
            existing = run(
                binary, "supporter_preference_application::tests::", "--test-threads=1"
            )
            assert "test result: ok. 6 passed; 0 failed" in existing, existing
    verify()
    print(
        "Actual supporter preference bridge: 3 new + 4 retained admission/status + 6 existing preference tests/profile"
    )


if __name__ == "__main__":
    check()
