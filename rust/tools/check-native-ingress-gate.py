#!/usr/bin/env python3
"""Compare native router guard ordering in closed Rust and actual TypeScript fixtures."""

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
RUST_ORACLE = "rust/src/http/native_ingress_gate_oracle.rs"
NODE_ORACLE = "rust/src/http/native_ingress_gate_node_oracle.cjs"
ACCESS_ORACLE = "rust/src/http/native_access_node_oracle.cjs"
AUTH_ENTRY_ORACLE = "rust/src/http/native_authentication_service_node_oracle.cjs"
LOCKED_POLICY_ORACLE = "rust/src/http/native_locked_policy_view_node_oracle.cjs"
RECEIPT_SERVICE_ORACLE = (
    "rust/src/http/native_candidate_receipt_service_node_oracle.cjs"
)
EXPIRY_ORACLE = "rust/src/persistence/native_enrollment_expiry_node_oracle.cjs"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENV = {
    "PATH": f"{RUST}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
}


def run(*command, isolated=False, capture=False):
    """Run only the requested binary and bind child output when comparing rows."""
    arguments = [str(value) for value in command]
    return subprocess.run(
        [*ISOLATION, *arguments] if isolated else arguments,
        cwd=ROOT,
        env=ENV,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def observed_rows(executable, test_name, label):
    """Require one exact marker pair before accepting any compiled fixture rows."""
    output = run(
        executable, test_name, "--exact", "--nocapture", isolated=True, capture=True
    )
    start = f"{label} oracle begin\n".encode()
    end = f"{label} oracle end\n".encode()
    # reject missing, duplicated or reversed markers instead of accepting partial output
    if (
        output.count(start) != 1
        or output.count(end) != 1
        or output.index(start) >= output.index(end)
    ):
        raise AssertionError(f"{label} fixture did not emit its exact markers")
    return output.split(start, 1)[1].split(end, 1)[0]


def main():
    """Compile narrow current oracles and compare the same synthetic native requests."""
    # reject unreviewed tool replacement before compiling or executing a fixture
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            if hashlib.file_digest(tool, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized {path.name}")
    run(NODE, "rust/tools/generate-native-checkin-policy.mjs", "--check", isolated=True)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--config",
        "skip_children=true",
        "--check",
        "rust/src/http/body_decode_stream.rs",
        "rust/src/http/body_decode_stream_tests.rs",
        "rust/src/http/early_policy.rs",
        "rust/src/http/framed_request_body.rs",
        "rust/src/http/framed_request_body_tests.rs",
        "rust/src/http/ingress_body_error.rs",
        "rust/src/http/ingress_body_error_tests.rs",
        "rust/src/http/ingress_request_body.rs",
        "rust/src/http/ingress_request_body_tests.rs",
        "rust/src/http/native_access.rs",
        "rust/src/http/native_access_tests.rs",
        "rust/src/http/native_authentication_service.rs",
        "rust/src/http/native_authentication_service_tests.rs",
        "rust/src/http/native_candidate_dispatch.rs",
        "rust/src/http/native_candidate_dispatch_tests.rs",
        "rust/src/http/native_candidate_response.rs",
        "rust/src/http/native_candidate_receipt_identity.rs",
        "rust/src/http/native_candidate_receipt_identity_tests.rs",
        "rust/src/http/native_candidate_receipt_service.rs",
        "rust/src/http/native_candidate_receipt_service_tests.rs",
        "rust/src/http/native_candidate_semantics.rs",
        "rust/src/http/native_candidate_service_admission.rs",
        "rust/src/http/native_candidate_service_admission_tests.rs",
        "rust/src/http/native_config_dispatch.rs",
        "rust/src/http/native_config_dispatch_tests.rs",
        "rust/src/http/native_config_service_reads.rs",
        "rust/src/http/native_config_service_reads_tests.rs",
        "rust/src/http/native_config_service_output.rs",
        "rust/src/http/native_config_task_receipt.rs",
        "rust/src/http/native_configuration.rs",
        "rust/src/http/native_enrollment_crypto.rs",
        "rust/src/http/native_enrollment_crypto_tests.rs",
        "rust/src/http/native_locked_policy_view.rs",
        "rust/src/http/native_locked_policy_view_tests.rs",
        "rust/src/http/native_policy_service_adapter.rs",
        "rust/src/http/native_policy_service_adapter_tests.rs",
        "rust/src/http/native_policy_status.rs",
        "rust/src/http/native_revoke_dispatch.rs",
        "rust/src/http/native_revoke_service_adapter.rs",
        "rust/src/http/native_revoke_service_adapter_tests.rs",
        "rust/src/http/native_status_dispatch.rs",
        "rust/src/http/native_status_dispatch_tests.rs",
        "rust/src/http/native_terminal_config_loader.rs",
        "rust/src/http/native_terminal_config_loader_tests.rs",
        "rust/src/http/native_terminal_config_sql_adapter.rs",
        "rust/src/http/native_terminal_config_sql_adapter_tests.rs",
        "rust/src/http/native_terminal_presence_lock_adapter.rs",
        "rust/src/http/native_terminal_presence_lock_adapter_tests.rs",
        "rust/src/http/native_terminal_proof_write_sql_adapter.rs",
        "rust/src/http/native_terminal_proof_write_sql_adapter_tests.rs",
        "rust/src/http/native_terminal_candidate_proof_policy.rs",
        "rust/src/http/native_terminal_candidate_proof_policy_tests.rs",
        "rust/src/http/native_terminal_candidate_proof_service.rs",
        "rust/src/http/native_terminal_candidate_proof_service_tests.rs",
        "rust/src/http/native_terminal_proof_effects.rs",
        "rust/src/http/native_terminal_proof_effects_tests.rs",
        "rust/src/http/bounded_body_buffer.rs",
        "rust/src/http/bounded_body_buffer_tests.rs",
        "rust/src/http/native_ingress_gate.rs",
        "rust/src/persistence/native_candidate_receipt_sql.rs",
        "rust/src/persistence/native_candidate_receipt_sql_tests.rs",
        "rust/src/persistence/native_enrollment_admission.rs",
        "rust/src/persistence/native_enrollment_admission_tests.rs",
        "rust/src/persistence/native_enrollment_conflict.rs",
        "rust/src/persistence/native_enrollment_expiry.rs",
        "rust/src/persistence/native_enrollment_expiry_tests.rs",
        "rust/src/persistence/native_enrollment_revocation.rs",
        "rust/src/persistence/native_subject_policy_transaction.rs",
        "rust/src/persistence/native_terminal_config_read_sql.rs",
        "rust/src/persistence/native_terminal_presence_lock_sql.rs",
        "rust/src/persistence/native_terminal_presence_lock_sql_tests.rs",
        "rust/src/persistence/native_terminal_proof_write_sql.rs",
        "rust/src/persistence/native_terminal_proof_write_sql_tests.rs",
        "rust/src/persistence/native_unique_enrollment_authentication.rs",
        "rust/src/persistence/native_unique_enrollment_authentication_tests.rs",
        RUST_ORACLE,
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-ingress-"
    ) as directory:
        scratch = pathlib.Path(directory)
        # check the ordinary oracle binary and standalone Rust tests independently
        for name, extra in (("oracle", ()), ("test", ("--test",))):
            flags = ["--edition=2024", "-D", "warnings", *extra, RUST_ORACLE]
            run(
                RUST / "clippy-driver",
                *flags,
                "--emit=metadata",
                "-o",
                scratch / (name + ".rmeta"),
            )
            run(RUST / "rustc", *flags, "-o", scratch / name)
        run(scratch / "test", isolated=True)
        rust = run(scratch / "oracle", isolated=True, capture=True)
        node = run(NODE, NODE_ORACLE, isolated=True, capture=True)
        # compare all rows rather than accepting a subset of known valid routes
        if rust != node:
            raise AssertionError(
                f"Rust and Node native ingress differ\n{rust!r}\n{node!r}"
            )
        access = observed_rows(
            scratch / "test",
            "native_access::tests::actual_router_fixture",
            "native access",
        )
        node_access = run(NODE, ACCESS_ORACLE, isolated=True, capture=True)
        if access != node_access:
            raise AssertionError(
                f"Rust and Node native access differ\n{access!r}\n{node_access!r}"
            )
        expiry = observed_rows(
            scratch / "test",
            "native_enrollment_expiry::tests::actual_expiry_service_fixture",
            "native expiry",
        )
        node_expiry = run(NODE, EXPIRY_ORACLE, isolated=True, capture=True)
        # compare all observed writes, generation reads and exact terminal outcomes
        if expiry != node_expiry:
            raise AssertionError(
                f"Rust and Node enrollment expiry differ\n{expiry!r}\n{node_expiry!r}"
            )
        entry = observed_rows(
            scratch / "test",
            "native_authentication_service::tests::actual_authentication_entry_fixture",
            "native credential entry",
        )
        node_entry = run(NODE, AUTH_ENTRY_ORACLE, isolated=True, capture=True)
        # compare complete prepared, lookup and transaction branching
        if entry != node_entry:
            raise AssertionError(
                f"Rust and Node native credential entry differ\n{entry!r}\n{node_entry!r}"
            )
        policy_views = observed_rows(
            scratch / "test",
            "native_locked_policy_view::tests::actual_locked_policy_fixture",
            "native locked policy",
        )
        node_policy_views = run(NODE, LOCKED_POLICY_ORACLE, isolated=True, capture=True)
        # compare both complete service views rather than only status codes
        if policy_views != node_policy_views:
            raise AssertionError(
                f"Rust and Node native locked policy differ\n{policy_views!r}\n{node_policy_views!r}"
            )
        receipts = observed_rows(
            scratch / "test",
            "native_candidate_receipt_service::tests::actual_candidate_receipt_service_fixture",
            "native receipt service",
        )
        node_receipts = run(NODE, RECEIPT_SERVICE_ORACLE, isolated=True, capture=True)
        # compare terminal response, complete trace and every promoted persistence field
        if receipts != node_receipts:
            raise AssertionError(
                f"Rust and Node native receipt service differ\n{receipts!r}\n{node_receipts!r}"
            )
    print(
        f"native ingress guards matched: {len(rust.splitlines())} actual TypeScript-router cases"
    )
    print(
        f"native access matched: {len(access.splitlines())} actual TypeScript-router cases"
    )
    print(
        f"native expiry matched: {len(expiry.splitlines())} actual TypeScript-service cases"
    )
    print(
        f"native credential entry matched: {len(entry.splitlines())} actual TypeScript-service cases"
    )
    print(
        f"native locked policy matched: {len(policy_views.splitlines())} actual TypeScript-service cases"
    )
    print(
        f"native receipt service matched: {len(receipts.splitlines())} actual TypeScript-service cases"
    )


if __name__ == "__main__":
    main()
