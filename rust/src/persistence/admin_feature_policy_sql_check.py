#!/usr/bin/env python3
"""Verify actual admin feature policy SQL and transaction behavior without I/O."""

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
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = SRC / "persistence/admin_feature_policy_sql.rs"
TESTS = SRC / "persistence/admin_feature_policy_sql_tests.rs"
ORACLE = SRC / "persistence/admin_feature_policy_sql_node_oracle.cjs"
SOURCE_PINS = {
    SRC
    / "api/admin_feature_application.rs": "9ab868ab415c789534928582160d3c8d4e0b2c4282ca0f9b150123a29b7ace78",
    MODULE: "b14d8849b1bc0e7a9f85c60613221e77247b7d98ab596a7dd06705fb8a6b44d6",
    TESTS: "8e64b88ec2424e528bd74e872eab918cc5934e55ff831e2b3c1fcac8d5506fb7",
    ORACLE: "a636bc9c1f5db98f510aed9440fc4fd8eb16bd37dac88cea06f06756b23cfa63",
    SRC
    / "api/admin_feature_policy.rs": "3108545fccd2809e20bfd14377de977266808965492aed52aa96633103404e3e",
    SRC
    / "api/public_content_read.rs": "8752309c7dbc84284d155f20c3302c804a4edff6a18184a0f10320d4c6991089",
    SRC
    / "api/public_features.rs": "5cd67641ac42a22f88d0f99208fc1888da17819f5ab22b96b39389fb666db7e2",
    SRC
    / "api/public_feature_read.rs": "7937dcdfae49edb276686ab839a099f7a440794c03ecbfce401a4644d3731977",
    SRC
    / "http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    SRC
    / "http/application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    SRC
    / "http/admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    SRC
    / "http/admin_confirmation_normalization.rs": "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    SRC
    / "http/cache.rs": "c93f64cfca37d00e99485e8e2397f881e88653bc3f88d39a8998d1c87971bbeb",
    SRC
    / "persistence/automatic_enrollment_cleanup.rs": "b94024ac589169fe5fe93e73c353045e5e8fa706488464e5cead06d23a46d8b0",
    SRC
    / "persistence/native_enrollment_revocation.rs": "e7bad882caac33d2d21f2a6623845421c9ae46cfb45fa55a22b53eada9a23412",
    SRC
    / "persistence/native_enrollment_sql.rs": "1ecdb9989be16cf788a861f5bbfb3038d5ae0bca9e74ae488240018e42830a77",
    SRC
    / "persistence/native_enrollment_sql_tests.rs": "e842733109c7a0ea2fc49e57a45f38ce72c17887ea0a8e260fbe85f99fcc5cb8",
    SRC
    / "persistence/native_enrollment_expiry.rs": "4771ab89a1de4bbb1639cdd7a1f9e402c56400a1b5d197710526b6d82da2d55b",
    SRC
    / "persistence/native_enrollment_expiry_tests.rs": "c654996cb5426f9886b45dc55120a5d10b51c0b4667fb4495f107207814bada3",
    SRC
    / "persistence/native_subject_policy_transaction.rs": "c7e52947ecb21b02d3b5b516bafa85926c109b93f047c6aa299e072fe77ebac1",
    SRC
    / "persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    SRC
    / "persistence/public_feature_sql.rs": "8f9202e30f93eb27d3216360568ee4d02c18280e25489811d008981680f33bb5",
    SRC
    / "persistence/public_feature_sql_tests.rs": "b926aa5ecaf480a030e1843c569b1b03aa0c3644467535ff3d3c4be523a1f52f",
    SRC
    / "contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    SRC
    / "contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    SRC
    / "contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    SRC
    / "contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    SRC
    / "discovery/mod.rs": "5876faf568326b39702294f6124b5fe9344cb2e49aeea25f2c87d091dc846356",
    SRC
    / "discovery/assetlinks.rs": "2448210fc3dced600cb78a48ee13d94a633c08558f02cfaf4b12eb655a27066d",
    SRC
    / "discovery/assetlinks_contract.rs": "cf2ae8dac1fa57711ca20921f4961a7f9f95aef64974dd15a1aaa6d339f2a32c",
    SRC
    / "discovery/cache_contract.rs": "d9212a83a307c7570d69ca3db1423fcea96dcbd11c3422daf3add6ef7c09d192",
    SRC
    / "discovery/robots.rs": "a48217f7f40e9f519f033de212b0fe4b4a7af107776dbc27670e887e0d3adbad",
    SRC
    / "discovery/robots_contract.rs": "d6555938ce06d2e665ed18f961d227f44e775b30c5d6ff1412938b282b1de550",
    SRC
    / "discovery/robots_oracle.rs": "903f31d8cdd0daeacd82566df64f44b1a31a2632391055cc72a325c4f9c04a3e",
    SRC
    / "discovery/selection.rs": "ff5440b0d0145e0d1816a330981623775a4eb23a5505d00b9131b33f8a8299a1",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "server/lib/leaderboardFlags.ts": "cccb6c73c2dfa1a956b8d4b745eb8e83e13447733298f5d5d87d91971374bf9d",
    ROOT
    / "server/lib/leaderboardAutomaticPolicy.ts": "87cf5a82900d7d119a60cb1edbb8a17c2018c539634309904855a7c02b2333ee",
    ROOT
    / "server/models/FeatureFlag.ts": "e808077aafe2fca8c4f8e173a1a3b8cb6207a873498670f36f5677fc9dec78ae",
    ROOT
    / "server/models/FeatureFlagAllowlist.ts": "6af5c2e3843889fbe832a38178ec2b46e13542070d45bf881a48c28c472a792b",
    ROOT
    / "server/migrations/20260724000400-add-feature-flag-controls.js": "b97cdde84cf37b84e987023dd4a6520c80f7bc791521629ad11494b2cfd8b43c",
    ROOT
    / "server/migrations/20260817000600-add-server-policy-generation-to-feature-flags.js": "fc9b119353a26313bdcd57570e122ce3eda6cfbad95b1e2fc8d3ed299a3d223f",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    ROOT
    / "node_modules/sequelize/lib/sequelize.js": "83af861ca252252a04c762e90cee10728db3525bc9c7bfe7d2ec4f88a7712232",
    ROOT
    / "node_modules/sequelize/lib/data-types.js": "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-interface.js": "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-generator.js": "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88",
    ROOT
    / "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    ROOT
    / "node_modules/lodash/lodash.js": "f5465f55566bf544aad0a31c6135889ca1ed81eea8f53ec61c6cbe86926f07cf",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}
ORACLE_CASES = (
    "allowlist-read",
    "flag-lock",
    "update-enabled",
    "update-kill",
    "allowlist-delete",
    "allowlist-insert-normalized",
    "read-starts",
    "lock-retry",
    "mutation-branches",
)


# hash each reviewed authority in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # avoid unbounded validation memory for installed dependencies
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject any source, dependency, schema, or tool drift
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # the complete linked and observed graph must remain reviewed
        if digest(source) != expected:
            raise RuntimeError(f"changed admin feature policy authority: {source}")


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
    # surface the exact failed command and output
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# write the exact current module ancestry used by the admin feature SQL owner
def write_root(path: Path) -> None:
    lines = [
        "#![allow(dead_code, unused_imports)]",
        "#![forbid(unsafe_code)]",
        f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod core_contract;',
        f'#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;',
        "pub mod contract { pub use crate::core_contract::*; pub use crate::generated_admin; }",
        f'#[path = r"{SRC / "discovery/mod.rs"}"] pub mod discovery;',
        "pub mod http {",
        f'#[path = r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;',
        f'#[path = r"{SRC / "http/application_owner.rs"}"] pub mod application_owner;',
        f'#[path = r"{SRC / "http/admin_typed_confirmation.rs"}"] pub mod admin_typed_confirmation;',
        f'#[path = r"{SRC / "http/cache.rs"}"] pub mod cache;',
        "}",
        "pub mod api {",
        f'#[path = r"{SRC / "api/admin_feature_policy.rs"}"] pub mod admin_feature_policy;',
        f'#[path = r"{SRC / "api/admin_feature_application.rs"}"] pub mod admin_feature_application;',
        f'#[path = r"{SRC / "api/public_content_read.rs"}"] pub mod public_content_read;',
        f'#[path = r"{SRC / "api/public_features.rs"}"] pub mod public_features;',
        f'#[path = r"{SRC / "api/public_feature_read.rs"}"] pub mod public_feature_read;',
        "}",
        "pub mod persistence {",
    ]
    for name in (
        "automatic_enrollment_cleanup",
        "native_enrollment_revocation",
        "native_enrollment_sql",
        "native_enrollment_expiry",
        "native_subject_policy_transaction",
        "keyed_find_or_create",
        "public_feature_sql",
        "admin_feature_policy_sql",
    ):
        lines.append(
            f'#[path = r"{SRC / "persistence" / (name + ".rs")}"] pub mod {name};'
        )
    lines.extend(("}", "fn main() {}"))
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


# run exact source observations and warning-denied Rust profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    observed = run(NODE, ORACLE)
    rows = tuple(
        line.split("\t")
        for line in observed.splitlines()
        if line.startswith("ADMIN_FEATURE_POLICY_SQL\t")
    )
    # all SQL and source behavior cases must remain complete and stable on repeat
    if tuple(row[1] for row in rows) != ORACLE_CASES or observed != run(NODE, ORACLE):
        raise RuntimeError(f"admin feature policy observations drifted:\n{observed}")
    print(observed, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-feature-policy-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        write_root(root)
        common = ("--edition=2024", "--test", "-Dwarnings", root)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            temp / "root.rmeta",
        )
        # identical reviewed bytes must pass debug and optimized focused tests
        for profile in ("0", "3"):
            binary = temp / f"tests-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            output = run(
                binary,
                "persistence::admin_feature_policy_sql::tests::",
                "--test-threads=1",
            )
            # retain the explicit focused count as a coverage-loss guard
            if "test result: ok. 10 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print(
        "Admin feature policy SQL: 10 focused tests/profile and 9 source observations"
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
