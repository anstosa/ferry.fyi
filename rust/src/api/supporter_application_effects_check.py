#!/usr/bin/env python3
"""Verify actual supporter source owners through the authenticated route effects bridge."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "api"
MODULE = HERE / "supporter_application_effects.rs"
TESTS = HERE / "supporter_application_effects_tests.rs"
ORACLE = HERE / "supporter_application_effects_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = {
    "rust/tools/generate-schedule-contract.mjs": "0802113e1a8dde5f5650c9c39a59f273d45e7e581cb9697107d39785c4b60a4e",
    "rust/tools/generate-supporter-contract.mjs": "bdac8aa9b1fb3b504f19beec4378b4a97c61b7be82279910ccd303f26049829b",
    "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "rust/src/api/supporter_preferences_contract_generator.test.mjs": "85482d33c26561d1e047251dd03bc6f9b48d132265342a119351bd927f53be9d",
    "rust/src/api/supporter_preferences_contract_generator.mjs": "a8fee23877daf37b1a5ea96d4be594f8c61b8db9778f6aedd59d17199581bc41",
    "rust/src/persistence/supporter_reconcile_application_check.py": "9ae22eac738fb8c63a4c60a7aba8ca640991ee63850e33dd9d0b83d58c8af5c2",
    "rust/src/persistence/supporter_reconcile_application_tests.rs": "afbb8c8f9b3061ad8b6219fb670573343ae498a62bc1341be29d21f0913039c4",
    "rust/src/persistence/supporter_reconcile_application.rs": "60ad4e8c56cebb4a8bbcf47ab0eb4686b295c9b1195775aea8fb0f0472f297e7",
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/persistence/supporter_reconcile_request_check.py": "f0b6491ffb92ad1d2b4623593ccea08c063d6e181b060508acdcdd5a33eaa5ba",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/usr/bin/bwrap": "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "node_modules/cors/package.json": "b314218cdfc9e9442efd35c74c4176902c0bbd74700ba30d6055e70a76455174",
    "node_modules/express-rate-limit/package.json": "cf9f6a0150fbd9eb49971bac2760a3a0e143b06fac8ce6c0edd3d300cf9f2097",
    "node_modules/express/package.json": "9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "node_modules/supertest/package.json": "42757ec06c59b82b4179d7e821c0c866b7346dd56dce1a8a3da930a6746d6f8c",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/src/api/supporter_application_effects.rs": "6d32a0fcc74d2a630757457a9173f0288d9463df40697e0a86209cee288fafd0",
    "rust/src/api/supporter_application_effects_node_oracle.cjs": "733be18388ebedb03c5f9c77a85b14342060fb597dc9112211d96237a62b8672",
    "rust/src/api/supporter_application_effects_tests.rs": "4bcf8db9d5a7b32ad1cfb40c42343045c7153b39551ae601091b3886ce7829fe",
    "rust/src/api/supporter_preferences.rs": "ccbc1a02551648a9135228d724b7638eab4f51edae828dd3c0d0f19f5e305506",
    "rust/src/api/supporter_preferences_check.bash": "f0286236ca850a96f27efa6847bbfe04fe0d65ad7a6c0c4e741e650a2c8a2c0b",
    "rust/src/api/supporter_preferences_generated.rs": "c577c57afb9ef87777e465ecb8096fc82933577000d0e6916f3e786713cb3745",
    "rust/src/api/supporter_preferences_tests.rs": "28a93f3f108b13f9ee863a88bf2cfef27f0cead381b05c189daeffe30614a418",
    "rust/src/api/supporter_status_check.bash": "c63d9bb09aa5e5c92a346ca0cddccdb58424ee2f21068c8f3e755f9904206456",
    "rust/src/api/supporter_status_route.rs": "14171597f4095af31c1bab53d4d156f90ee42e06c6721b48e264058136db7795",
    "rust/src/api/supporter_status_tests.rs": "3ec7c1a4dd6a3c0f2b17514f3a80e8c9b7aaec6b18dc35b4e71f20f080a15bd1",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    "rust/src/persistence/account_deletion_supporter_sql.rs": "8aec8684770889e658e1acbb6cfe801db2eedf132b2322dea2544e48dd3ef547",
    "rust/src/persistence/account_deletion_supporter_sql_tests.rs": "fed582075e856f1cb5aa90d8359d1a2a76adefc2471fc9a5d964cd371a09ccc9",
    "rust/src/persistence/supporter_preference_application.rs": "3482830bb282b3105c6448420b6a939a9a8b49ad5ae3ed4a27a439f709eb6c90",
    "rust/src/persistence/supporter_preference_application_check.py": "e5053758c8a33ac9d8a2cecc6eae8fb51b38d2ba72760a6b251fb9504eaaf2d9",
    "rust/src/persistence/supporter_preference_application_tests.rs": "5dd1a3adbd23d7a4936e46b18afb9d725a0562aba0cb3e5f67c33ee31d95399d",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    "rust/src/persistence/supporter_status_application.rs": "68d286c118d232de6feb0a06fc089e96b42315a8fb0440d56d180be1bfdb307e",
    "rust/src/persistence/supporter_status_application_check.py": "855f6ad46c355374871b12463e325d8e183ebc53334cdd55a777bb540937fc30",
    "rust/src/persistence/supporter_status_application_tests.rs": "3976ee5d3fc417153bd6a01805b0c2751ef6b7f8c26b43bbc354bdb815847cd1",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "server/controllers/api/supporter.ts": "dee0219a9ec8b48f18ab4af1e095dda590b33edaacdedacb49248a8ca200fdcb",
    "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
}


# hash one pinned source or tool in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source, accepted ancestry, dependency, or tool drift
def verify_pins() -> None:
    for source, expected in PINS.items():
        path = Path(source)
        # repository-relative pins resolve below the exact checkout
        if not path.is_absolute():
            path = ROOT / path
        if digest(path) != expected:
            raise RuntimeError(f"changed supporter application authority: {path}")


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
    # surface exact diagnostics for the failed command
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# run the actual TypeScript controller without any network namespace
def run_oracle() -> str:
    return run(
        BWRAP,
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
        "--chdir",
        ROOT,
        "--",
        NODE,
        ORACLE,
    )


# compose only reviewed route contracts and actual source owners
def write_root(path: Path) -> None:
    path.write_text(
        f"""#![forbid(unsafe_code)]
pub mod http {{
#[path = r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;
}}
pub mod contract {{
#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;
pub use core_contract::*;
#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;
}}
pub mod ssr {{
#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;
}}
pub mod persistence {{
#[path = r"{SRC / "persistence/supporter_runtime_read.rs"}"] pub mod supporter_runtime_read;
#[path = r"{SRC / "persistence/supporter_reconcile_request.rs"}"] pub mod supporter_reconcile_request;
#[path = r"{SRC / "persistence/supporter_reconcile_lease.rs"}"] pub mod supporter_reconcile_lease;
#[path = r"{SRC / "persistence/supporter_reconcile_application.rs"}"] pub mod supporter_reconcile_application;
#[path = r"{SRC / "persistence/supporter_status_application.rs"}"] pub mod supporter_status_application;
#[path = r"{SRC / "persistence/account_deletion_supporter_sql.rs"}"] pub mod account_deletion_supporter_sql;
#[path = r"{SRC / "persistence/supporter_preference_application.rs"}"] pub mod supporter_preference_application;
}}
pub mod api {{
#[path = r"{SRC / "api/supporter_status_route.rs"}"] pub mod supporter_status_route;
#[path = r"{SRC / "api/supporter_preferences.rs"}"] pub mod supporter_preferences;
#[path = r"{MODULE}"] pub mod supporter_application_effects;
}}
""",
        encoding="utf-8",
    )


# validate actual source cases and warning-denied Rust in both profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run_oracle()
    # repeated isolated execution rejects unstable source evidence
    if observed != run_oracle():
        raise RuntimeError("unstable supporter application source oracle")
    if observed != "Actual supporter application effects: 8 route source cases\n":
        raise RuntimeError(
            f"incomplete supporter application source evidence:\n{observed}"
        )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-application-effects."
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
                "api::supporter_application_effects::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if "test result: ok. 6 passed; 0 failed" not in output:
                raise RuntimeError(
                    f"supporter application adapter tests changed:\n{output}"
                )
    verify_pins()
    print(
        "Actual supporter application effects: 6 tests/profile, 8 actual route source cases and actual reconcile custody, canonical generated status type and retained source allocation"
    )


if __name__ == "__main__":
    check()
