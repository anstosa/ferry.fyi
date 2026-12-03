#!/usr/bin/env python3
"""Verify the held owner user-data deletion route against actual TypeScript source."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
SOURCE = API / "admin_user_data_delete.rs"
TESTS = API / "admin_user_data_delete_tests.rs"
ORACLE = API / "admin_user_data_delete_node_oracle.cjs"
ACCOUNT_CHECKER = SRC / "persistence/account_deletion_service_check.py"
ACCOUNT_INPUTS = runpy.run_path(ACCOUNT_CHECKER)["SOURCE_PINS"]
SOURCE_PINS = {
    **ACCOUNT_INPUTS,
    ACCOUNT_CHECKER: "7533972b0606a2cf7ac1eda19ea4c950b3332847fd693dd7872823f3e1f949ec",
    API
    / "admin_user_data_delete_wire.rs": "b1de8ae0ca21ec435d3566e72c327718ecdcfa6730487dc69e7057f340ea7f7c",
    SOURCE: "21ecaddc82b96c50471f728d377530be388d6bef9c1fa0e589e840dbb7672081",
    TESTS: "c908a0a87773e0a9ecd9ca5236f1201978ef3a3f53996f45371cd229ce7de5ca",
    ORACLE: "f1ada50a7d09cdb34646a3ac3854c684155bb8f5ac017ca3a26cf7765c7f0026",
    SRC
    / "contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    SRC
    / "http/application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    SRC
    / "http/admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    SRC
    / "http/admin_confirmation_normalization.rs": "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    ROOT
    / "server/controllers/api/admin/users.ts": "4375c591e771add0e3f2bb3299b99d80e285c849f754a1123e40819e7b622c57",
    ROOT
    / "server/controllers/api/admin/confirmation.ts": "9b0a2ea367e81d9cc22b2e02ddb26deb0f997971bfca9dba7787fbb0c55239b0",
    ROOT
    / "server/controllers/api/admin/authorization.ts": "05b8904611ce3bcbd82d7edac045162e1d77e355328204f3f33c5747205e4093",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    ROOT
    / "shared/contracts/admin.ts": "8fcfe155cfc7e929923f94c018adea8ca2972e658ba792dbe0329c6bce971d55",
    ROOT
    / "node_modules/express/package.json": "9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe",
    ROOT
    / "node_modules/supertest/package.json": "42757ec06c59b82b4179d7e821c0c866b7346dd56dce1a8a3da930a6746d6f8c",
    ROOT
    / "node_modules/cors/package.json": "b314218cdfc9e9442efd35c74c4176902c0bbd74700ba30d6055e70a76455174",
    ROOT
    / "node_modules/express-rate-limit/package.json": "cf9f6a0150fbd9eb49971bac2760a3a0e143b06fac8ce6c0edd3d300cf9f2097",
}


# Hash one reviewed authority in bounded chunks.
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # Keep proof memory bounded.
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# Reject route, service, contract, dependency, or tool drift.
def verify_pins() -> None:
    # Validate every reviewed authority before commands execute.
    for source, expected in SOURCE_PINS.items():
        if digest(source) != expected:
            raise RuntimeError(f"changed admin user-data delete authority: {source}")


# Run one deterministic local command and retain complete diagnostics.
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # Surface the exact failure without substituting a weaker check.
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# Compile the actual authorization, confirmation, deletion, and persistence graph.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/source_graph.rs"}"] mod contract;',
                f'mod ssr {{ #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}',
                "mod http {",
                *(
                    f'#[path = r"{SRC / f"http/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "js_safe_integer",
                        "application_revocation",
                        "application_auth",
                        "application_owner",
                        "admin_typed_confirmation",
                        "buffered_response",
                        "freshness",
                        "http_entity_digest",
                    )
                ),
                "}",
                "mod api {",
                *(
                    f'#[path = r"{API / f"{module}.rs"}"] pub mod {module};'
                    for module in (
                        "user_delete",
                        "account_deletion_effects",
                        "admin_user_data_delete",
                        "admin_user_data_delete_wire",
                        "public_schedule_json",
                        "public_read_wire",
                    )
                ),
                "}",
                "mod persistence {",
                *(
                    f'#[path = r"{SRC / f"persistence/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "account_deletion_supporter_sql",
                        "admin_session_revocation_sql",
                        "automatic_enrollment_cleanup",
                        "native_enrollment_revocation",
                        "native_enrollment_sql",
                        "account_deletion_service",
                    )
                ),
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Select only complete cross-language response and effect records.
def observations(output: str) -> tuple[str, ...]:
    rows = []
    # Retain source order so scenario loss or reordering fails closed.
    for line in output.splitlines():
        start = line.find("ADMIN_USER_DATA_DELETE\t")
        if start != -1:
            rows.append(line[start:])
    return tuple(rows)


# Verify actual Express behavior and identical Rust debug/optimized behavior.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        SOURCE,
        TESTS,
        API / "admin_user_data_delete_wire.rs",
    )
    actual = run(NODE, ORACLE)
    expected = observations(actual)
    # Require all owner, confirmation, success, and service-failure cases.
    if len(expected) != 9 or actual != run(NODE, ORACLE):
        raise RuntimeError(
            "unstable or incomplete admin user-data delete source oracle"
        )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-user-data-delete."
    ) as directory:
        scratch = Path(directory)
        root = scratch / "root.rs"
        write_root(root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            scratch / "root.rmeta",
        )
        # Execute identical source under debug and optimized code generation.
        for profile in ("0", "3"):
            binary = scratch / f"tests-{profile}"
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
                "api::admin_user_data_delete::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            # Reject test loss or any complete response/effect mismatch.
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(output)
            if observations(output) != expected:
                raise RuntimeError(
                    f"admin user-data delete source mismatch:\n{actual}\n{output}"
                )
            owner_output = run(
                binary,
                "persistence::account_deletion_service::tests::exact_source_owner_data_only",
                "--test-threads=1",
            )
            # Prove the selected service mode retains Auth0 in both profiles.
            if "test result: ok. 1 passed; 0 failed" not in owner_output:
                raise RuntimeError(owner_output)
    verify_pins()
    print(
        "Actual admin user-data deletion: 4 route/auth/application tests and one "
        "data-only service test/profile, plus 9 exact TypeScript Express cases"
    )


if __name__ == "__main__":
    verify_pins()
    # Enter one credential-free private network namespace for all proof commands.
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
            "NODE_ENV=test",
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
