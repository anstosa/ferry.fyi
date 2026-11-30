#!/usr/bin/env python3
"""Verify the actual DELETE ticket route against its current TypeScript closure."""

from __future__ import annotations

import hashlib
import os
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
MODULE = API / "ticket_delete.rs"
TESTS = API / "ticket_delete_tests.rs"
ORACLE = API / "ticket_delete_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "node_modules/express-oauth2-jwt-bearer/package.json": "8096b03ebc3330c13949de56cde4680c91da66d7f8ba9ca7cd10c52b94e37cf7",
    ROOT
    / "node_modules/express-oauth2-jwt-bearer/dist/index.js": "2eca5c8831188ceb4f85af681e8eb7fb73733bb58315e39e06292805a90d5bb6",
    ROOT
    / "rust/src/api/ticket_delete.rs": "5f70e7b1376a0dbb2b2bb3de86654893d3c8882bf61d665b8a5952af302bd782",
    ROOT
    / "rust/src/api/ticket_delete_tests.rs": "677ce187b33344364b86cf23abde50bf3dab183a8407e9e093db3192471b549e",
    ROOT
    / "rust/src/api/ticket_delete_node_oracle.cjs": "46eb79e2743d5f2dad96977484587db2bd9d05168d5b7c9e4285a0e25c35a569",
    ROOT
    / "rust/src/api/tickets.rs": "71354ce9b2a942cc8e10fff164be3af47e6311e8817fd0e08d8ee0ff731b457d",
    ROOT
    / "rust/src/api/generated_ticket.rs": "4469be85e8ab91d2b9953669c47749476c37387be306334e445b2541df6b2f6d",
    ROOT
    / "rust/src/contract/generated_tickets.rs": "e469d5a3f60745d32ac8103943a490a918d03948a34b023843b05031c91f0389",
    ROOT
    / "rust/src/api/admin_ticket_settings.rs": "c6d24f29702be74f24b731ead3a2bd74c9bce5e0b1aed0ac719ae4eccec53d92",
    ROOT
    / "rust/src/api/ticket_lookup_ids.rs": "780e5049bf8c9a62af5aa2d3399ff85c1075f2a5e2ea296f37857b79e919ff6d",
    ROOT
    / "rust/src/api/ticket_lookup_service.rs": "2ea97ccf5df1d07fb4d0015359ec800c42368e13f8e96564faae4715a5013afd",
    ROOT
    / "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    ROOT
    / "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    ROOT
    / "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    ROOT
    / "rust/src/http/oauth_token_policy.rs": "7392a11410452634e0e2b53c939ab23fc9b85ba6c1cc393c6787f5e9dfd64b91",
    ROOT
    / "rust/src/http/oauth_verification.rs": "529f2c9699df972c47ebe2c6c3bacd68d6a193cb84dc904f852c2fde300307b1",
    ROOT
    / "rust/src/http/oauth_token_policy_tests.rs": "40b6a198c1438be8c815b4e6cd3340bfb3a7f7b7684b724901e95123d76ba9a3",
    ROOT
    / "rust/src/http/oauth_token_policy_cases.tsv": "02909f45ed43b426ea8f82e5629d8f3394513b87c3b4c505dd5293c82ed223a0",
    ROOT
    / "rust/src/http/application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    ROOT
    / "rust/src/http/admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    ROOT
    / "rust/src/http/admin_confirmation_normalization.rs": "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    ROOT
    / "rust/src/http/generated_confirmation_normalization.rs": "86917e2a87cf8d632535ab0dd0e6ea6a666e7fa4c7f855fb64226c435034e599",
    ROOT
    / "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    ROOT
    / "rust/src/persistence/admin_ticket_settings_sql.rs": "255e5fef04972a7cfef949f1f9c16c276d422550f8732dd18f7ffe9fb1906bc1",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql.rs": "0d44390b141366db157c7693cb10f606ae29b0964b2e33a13abb2f452a332299",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "server/controllers/api/tickets.ts": "ba517abdf38c7252175b8fef563d89a7348c48a993bf67fe3eda4a8a541891ca",
    ROOT
    / "server/controllers/api/auth.ts": "eff4c45c13d78dd91403b867fe9e95efd8cc3082a5522b02e4f663ad7246c006",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    ROOT
    / "server/lib/wsf/ticketLookup.ts": "eae13674cb4347ae2fa40c41820d54bf48b5ca70ff99873bc012980a6adaae1e",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/express/package.json": "9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe",
    ROOT
    / "node_modules/supertest/package.json": "42757ec06c59b82b4179d7e821c0c866b7346dd56dce1a8a3da930a6746d6f8c",
    ROOT
    / "node_modules/cors/package.json": "b314218cdfc9e9442efd35c74c4176902c0bbd74700ba30d6055e70a76455174",
    ROOT
    / "node_modules/express-rate-limit/package.json": "cf9f6a0150fbd9eb49971bac2760a3a0e143b06fac8ce6c0edd3d300cf9f2097",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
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


# Hash one reviewed authority in bounded chunks.
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # Keep validation memory bounded.
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# Reject any route, auth, service, contract, dependency, or tool drift.
def verify_pins() -> None:
    # Validate every reviewed authority before effects run.
    for source, expected in SOURCE_PINS.items():
        if digest(source) != expected:
            raise RuntimeError(f"changed ticket delete authority: {source}")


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
    # Surface the exact failed command without substituting a fallback check.
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# Write the actual accepted ticket lookup graph plus the new delete owner.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
                f'#[path = r"{SRC / "contract/generated_tickets.rs"}"] pub mod generated_tickets;',
                f'#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;',
                "mod contract { pub use crate::core_contract::*; pub use crate::generated_admin; pub use crate::generated_tickets; }",
                "mod http {",
                *(
                    f'#[path = r"{SRC / f"http/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "application_auth",
                        "application_owner",
                        "admin_typed_confirmation",
                    )
                ),
                "}",
                "mod api {",
                *(
                    f'#[path = r"{API / f"{module}.rs"}"] pub mod {module};'
                    for module in (
                        "tickets",
                        "admin_ticket_settings",
                        "ticket_lookup_ids",
                        "ticket_lookup_service",
                        "ticket_delete",
                    )
                ),
                "}",
                "mod persistence {",
                *(
                    f'#[path = r"{SRC / f"persistence/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "keyed_find_or_create",
                        "admin_ticket_settings_sql",
                        "user_ticket_cache_sql",
                    )
                ),
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Select complete cross-language observations from test harness noise.
def observations(output: str) -> list[str]:
    rows = []
    # Retain exact complete lines rather than matching partial semantics.
    for line in output.splitlines():
        start = line.find("TICKET_DELETE\t")
        if start != -1:
            rows.append(line[start:])
    return sorted(rows)


# Verify actual middleware behavior and both Rust optimization profiles.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    node = run(NODE, ORACLE)
    expected = observations(node)
    # Require every auth/effect branch and byte-stable actual source output.
    if len(expected) != 9 or node != run(NODE, ORACLE):
        raise RuntimeError("unstable or missing actual ticket delete cases")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ticket-delete."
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
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            SRC / "http/oauth_token_policy_tests.rs",
            "-o",
            temp / "oauth.rmeta",
        )
        # Execute identical source under debug and optimized code generation.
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
                "api::ticket_delete::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            # Reject test loss or any mismatch in complete response/effect rows.
            if "test result: ok. 2 passed; 0 failed" not in output:
                raise RuntimeError(output)
            if observations(output) != expected:
                raise RuntimeError(
                    f"ticket delete source mismatch:\n{output}\n{expected}"
                )
            oauth_binary = temp / f"oauth-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                SRC / "http/oauth_token_policy_tests.rs",
                "-o",
                oauth_binary,
            )
            oauth_output = run(
                oauth_binary,
                "validation_delivers_claims_only_after_required_proof_and_preserves_optional_scope",
                "--test-threads=1",
            )
            # Prove rejected optional verifier input becomes empty claims in both profiles.
            if "test result: ok. 1 passed; 0 failed" not in oauth_output:
                raise RuntimeError(oauth_output)
    verify_pins()
    print(
        "Actual ticket delete: 2 route + 1 optional-verifier tests/profile and 9 exact TypeScript source cases"
    )


if __name__ == "__main__":
    # Enter the no-network namespace exactly once.
    if os.environ.get("FERRY_TICKET_DELETE_ISOLATED") == "1":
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
                "FERRY_TICKET_DELETE_ISOLATED=1",
                "HOME=/nonexistent",
                "PATH=/usr/bin:/bin",
                "LC_ALL=C",
                "NODE_DISABLE_COMPILE_CACHE=1",
                "NODE_ENV=test",
                "PYTHONDONTWRITEBYTECODE=1",
                "TMPDIR=/dev/shm",
                "TZ=America/Los_Angeles",
                "/usr/bin/python3",
                "-I",
                str(Path(__file__).resolve()),
            ],
            check=True,
            env=os.environ.copy(),
        )
