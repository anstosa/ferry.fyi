#!/usr/bin/env python3
"""Verify actual owner content SQL without a database or runtime mount."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
SQL = SRC / "persistence/admin_content_sql.rs"
ORACLE = SQL.with_name("admin_content_sql_node_oracle.cjs")
TESTS = SQL.with_name("admin_content_sql_tests.rs")
MODULES = {
    "http": (
        "application_auth",
        "application_owner",
        "admin_typed_confirmation",
        "cache",
        "js_safe_integer",
    ),
    "api": ("admin_content_policy", "admin_content_service", "public_content_read"),
    "persistence": ("admin_content_sql", "keyed_find_or_create", "public_content_sql"),
}
SOURCE_PINS = {
    "rust/src/persistence/admin_content_sql.rs": "23ffa1adedaaf30ead0619e9a6c9622eacbdaa60ddc621dbffda72147b517a0e",
    "rust/src/persistence/admin_content_sql_tests.rs": "7d74d86522e6586ad4dd25db0a84098deb2f00bb9629d90310d6a5d19d5e95da",
    "rust/src/persistence/admin_content_sql_node_oracle.cjs": "2cc1731b3734894d5eebdf155213919a11610c3644afdf2491638f297c41594b",
    "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    "rust/src/persistence/public_content_sql.rs": "b95f313e2f26be5b29aaa0bf4fcba45f1e62235b5d981178d3e3d061160e8f34",
    "rust/src/persistence/public_content_sql_tests.rs": "c44ab789b957781977cde98f8788cad4ec3f5f534cd07128d94a395171c72e5e",
    "rust/src/api/admin_content_policy.rs": "9071c125212f110fc0abe46c69acab0b9eecb27efcc4d34e9747e30d1ca6ad60",
    "rust/src/api/admin_content_service.rs": "ebfdebe0f9a9b6c4ab8310cde0c6990b874d5e3243d5a28a9900ada7de889e69",
    "rust/src/api/public_content_read.rs": "8752309c7dbc84284d155f20c3302c804a4edff6a18184a0f10320d4c6991089",
    "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    "rust/src/http/application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    "rust/src/http/admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    "rust/src/http/admin_confirmation_normalization.rs": "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    "rust/src/http/js_safe_integer.rs": "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "rust/src/contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "rust/src/discovery/mod.rs": "5876faf568326b39702294f6124b5fe9344cb2e49aeea25f2c87d091dc846356",
    "rust/src/discovery/assetlinks.rs": "2448210fc3dced600cb78a48ee13d94a633c08558f02cfaf4b12eb655a27066d",
    "rust/src/discovery/assetlinks_contract.rs": "cf2ae8dac1fa57711ca20921f4961a7f9f95aef64974dd15a1aaa6d339f2a32c",
    "rust/src/discovery/robots.rs": "a48217f7f40e9f519f033de212b0fe4b4a7af107776dbc27670e887e0d3adbad",
    "rust/src/discovery/robots_contract.rs": "d6555938ce06d2e665ed18f961d227f44e775b30c5d6ff1412938b282b1de550",
    "rust/src/discovery/selection.rs": "ff5440b0d0145e0d1816a330981623775a4eb23a5505d00b9131b33f8a8299a1",
    "rust/src/http/cache.rs": "c93f64cfca37d00e99485e8e2397f881e88653bc3f88d39a8998d1c87971bbeb",
    "server/lib/admin/content.ts": "51c4ef4d4a92f698bd99227a0c979ed10b0f8901dc20a3eb8ddf1efdf3e6cee2",
    "server/services/public/content.ts": "f899b9f20e58592b0991a1a68ea65c60ba42a410315cf041b1f1dc133d063865",
    "server/models/Announcement.ts": "c0b040f6596e0d1c58b2f8a67b0a43a337cccbda6695b71a1ba3d15d46e0cab2",
    "server/models/SiteControl.ts": "88c74d172e9eff25bdc77a6edcd4493cdcf451998b4395575cc3495b1e705df1",
    "shared/lib/objects.ts": "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "server/migrations/20260724000800-create-public-content-controls.js": "e8f7590b891e75a772de249a770a0f73e3fd21064b04c44117f8d45c8b9a61cd",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "node_modules/sequelize/lib/sequelize.js": "83af861ca252252a04c762e90cee10728db3525bc9c7bfe7d2ec4f88a7712232",
    "node_modules/sequelize/lib/data-types.js": "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e",
    "node_modules/sequelize/lib/dialects/abstract/query-interface.js": "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    "node_modules/sequelize/lib/dialects/abstract/query-generator.js": "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88",
    "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    "node_modules/lodash/lodash.js": "f5465f55566bf544aad0a31c6135889ca1ed81eea8f53ec61c6cbe86926f07cf",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/usr/bin/bwrap": "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}
CASES = (
    "admin-read",
    "announcement-find",
    "announcement-create",
    "announcement-update",
    "announcement-noop",
    "maintenance-update",
    "settings-update",
    "crawler-key-order-noop",
)


def verify_pins() -> None:
    """Reject any changed authority before or after the focused check."""
    for relative, expected in SOURCE_PINS.items():
        source = ROOT / relative
        if hashlib.sha256(source.read_bytes()).hexdigest() != expected:
            raise RuntimeError(f"changed admin SQL authority: {relative}")


def run(*command: object) -> str:
    """Run inside the isolated environment and surface any failed command."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    if result.returncode:
        raise RuntimeError(f"{command}: {result.stdout}")
    return result.stdout


def check() -> None:
    """Link the real owner policy, service, and SQL modules in two Rust profiles."""
    verify_pins()
    print(run(RUFF, "check", "--no-cache", __file__), end="")
    print(run(RUFF, "format", "--no-cache", "--check", __file__), end="")
    run(RUST / "rustfmt", "--edition=2024", "--check", SQL, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    actual = run(NODE, ORACLE)
    rows = tuple(
        line.split("\t")
        for line in actual.splitlines()
        if line.startswith("ADMIN_CONTENT_SQL\t")
    )
    if tuple(row[1] for row in rows) != CASES or actual != run(NODE, ORACLE):
        raise RuntimeError("owner SQL source observations are incomplete or unstable")
    print(actual, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-content-sql."
    ) as directory:
        temp = Path(directory)
        harness = temp / "root.rs"
        lines = ["#![allow(dead_code, unused_imports)]", "#![forbid(unsafe_code)]"]
        lines.extend(
            [
                f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod core_contract;',
                f'#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;',
                "pub mod contract { pub use crate::core_contract::*; pub use crate::generated_admin; }",
                f'#[path = r"{SRC / "discovery/mod.rs"}"] pub mod discovery;',
            ]
        )
        for namespace, modules in MODULES.items():
            lines.append(f"pub mod {namespace} {{")
            for name in modules:
                lines.append(
                    f'#[path = r"{SRC / namespace / (name + ".rs")}"] pub mod {name};'
                )
            lines.append("}")
        # Compare direct SELECTs after the one installed literal-to-bind normalization.
        lines.extend(
            [
                "#[test] fn actual_source_selects() {",
                "use persistence::admin_content_sql::*;",
                f'assert_eq!(ADMIN_ANNOUNCEMENT_SELECT_ALL_SQL, r##"{rows[0][2]}"##);',
                f'assert_eq!(ADMIN_ANNOUNCEMENT_SELECT_BY_ID_SQL, r##"{rows[1][2].replace(chr(39) + "123e4567-e89b-42d3-a456-426614174000" + chr(39), "$1")}"##);',
                "}",
            ]
        )
        harness.write_text("\n".join(lines) + "\n", encoding="utf-8")
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            temp / "admin.rmeta",
        )
        for profile in ("0", "3"):
            binary = temp / f"admin-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(binary, "--test-threads=1")
            if "test result: ok. 19 passed; 0 failed" not in output:
                raise RuntimeError(output)
            print(output, end="")
    verify_pins()


if __name__ == "__main__":
    verify_pins()
    # Isolate all compilation and observation from network and persistent storage.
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
            "PATH=/usr/bin:/bin",
            "LC_ALL=C",
            "NODE_ENV=test",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            f"REPO_ROOT={ROOT}",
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
