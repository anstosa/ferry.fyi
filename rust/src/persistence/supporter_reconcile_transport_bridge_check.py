#!/usr/bin/env python3
"""Verify actual reconcile transport composition over the retained status bridge."""

import hashlib
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from supporter_reconcile_run_bridge_check import verify as verify_run_bridge
from supporter_status_read_bridge_check import (
    HERE,
    ROOT,
    RUFF,
    RUST,
    SRC,
    run,
    verify_pins,
)

MODULE = HERE / "supporter_reconcile_transport_bridge.rs"
TESTS = HERE / "supporter_reconcile_transport_bridge_tests.rs"
PINS = {
    "rust/src/persistence/supporter_status_read_bridge_check.py": "f76865b40a8708eda97f8fed4171611fed4efe5087014868c7a2663437c220cd",
    "rust/src/persistence/supporter_reconcile_application.rs": "60ad4e8c56cebb4a8bbcf47ab0eb4686b295c9b1195775aea8fb0f0472f297e7",
    "rust/src/persistence/supporter_reconcile_application_tests.rs": "afbb8c8f9b3061ad8b6219fb670573343ae498a62bc1341be29d21f0913039c4",
    "rust/src/persistence/supporter_reconcile_application_check.py": "9ae22eac738fb8c63a4c60a7aba8ca640991ee63850e33dd9d0b83d58c8af5c2",
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/persistence/supporter_reconcile_request_tests.rs": "07d3b0acf8da29bd19a824a252039dabb5a78d9bcf35d309f35cc686d45e44b9",
    "rust/src/persistence/supporter_reconcile_request_check.py": "f0b6491ffb92ad1d2b4623593ccea08c063d6e181b060508acdcdd5a33eaa5ba",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_tests.rs": "835cb5e0457f5b72e5691b82c02d9ef93071488c6a51411a8a19f61f57ab3d74",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "rust/src/persistence/supporter_reconcile_run_bridge.rs": "4e1d678639aa539b530f25776ec3dcff79298bcb4114d70e3ee81709f432b9b4",
    "rust/src/persistence/supporter_reconcile_run_bridge_tests.rs": "b94da8411a5a7e2aca7b5a45c5e668d4de35a741dee952bf5961fe75ef476baf",
    "rust/src/persistence/supporter_reconcile_run_bridge_check.py": "97a4a62b31c18c6591244ff4a100b76887acdaa3731f3d8f14f3926aebb2a345",
    "rust/src/persistence/supporter_reconcile_transport_bridge.rs": "7a3bf699b5438089986203c880e8bbf0700cb75af576ad9155b4cccdaaf1216a",
    "rust/src/persistence/supporter_reconcile_transport_bridge_tests.rs": "11fc0f995de863295afcd26d77b303ceb313d34279e1d7421fc90e2917d33b4f",
}


# preserve the exact accepted source graph and this isolated fixture
def verify():
    verify_pins()
    verify_run_bridge()
    # reject drift in every reconcile owner accepted by this composition
    for name, expected in PINS.items():
        with (ROOT / name).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, name


# compile the actual joined owners and exercise the source coordinator
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-reconcile-transport-bridge."
    ) as directory:
        temp = Path(directory)
        status_source = HERE / "supporter_status_read_bridge.rs"
        copied_status = temp / status_source.name
        combined = temp / "status_and_reconcile_transport_tests.rs"
        combined.write_text(
            (HERE / "supporter_status_read_bridge_tests.rs").read_text()
            + "\n"
            + TESTS.read_text()
        )
        text = status_source.read_text()
        include = '#[path = "supporter_status_read_bridge_tests.rs"]'
        assert text.count(include) == 1
        # join only the fixture while retaining the exact accepted business source
        copied_status.write_text(text.replace(include, f'#[path = "{combined}"]'))
        root = temp / "root.rs"
        root.write_text(
            f'''#![forbid(unsafe_code)]
#![expect(clippy::duplicate_mod, reason = "isolated fixture compiles pinned owners that independently include the JS whitespace helper")]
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
#[path = "{HERE}/supporter_reconcile_request.rs"] pub mod supporter_reconcile_request;
#[path = "{HERE}/supporter_reconcile_projection.rs"] pub mod supporter_reconcile_projection;
#[path = "{HERE}/supporter_reconcile_commit.rs"] pub mod supporter_reconcile_commit;
#[path = "{HERE}/revenuecat_subscription_normalization.rs"] pub mod revenuecat_subscription_normalization;
#[path = "{HERE}/revenuecat_subscriptions_source.rs"] pub mod revenuecat_subscriptions_source;
#[path = "{HERE}/supporter_reconcile_lease.rs"] pub mod supporter_reconcile_lease;
#[path = "{HERE}/supporter_reconcile_run_bridge.rs"] pub mod supporter_reconcile_run_bridge;
#[path = "{HERE}/supporter_reconcile_application.rs"] pub mod supporter_reconcile_application;
#[path = "{MODULE}"] pub mod supporter_reconcile_transport_bridge;
}}
'''
        )
        flags = ["--edition=2024", "--test", "-Dwarnings", root]
        run(
            RUST / "clippy-driver", *flags, "--emit=metadata", "-o", temp / "root.rmeta"
        )
        # prove identical direct composition in debug and optimized profiles
        for profile in ("0", "3"):
            binary = temp / f"test-{profile}"
            run(RUST / "rustc", *flags, "-C", f"opt-level={profile}", "-o", binary)
            output = run(
                binary,
                "supporter_status_read_bridge::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 6 passed; 0 failed" in output, output
    verify()
    print(
        "Actual supporter reconcile transport bridge: 2 source coordinator + "
        "4 retained admission/status tests/profile"
    )


# execute only when selected as the checker entry point
if __name__ == "__main__":
    check()
