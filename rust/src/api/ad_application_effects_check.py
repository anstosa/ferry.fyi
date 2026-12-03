#!/usr/bin/env python3
"""Verify actual ad source owners through the exposure and mutation effects bridge."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "api"
MODULE = HERE / "ad_application_effects.rs"
TESTS = HERE / "ad_application_effects_tests.rs"
ORACLE = HERE / "ad_application_effects_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = {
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
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/src/api/ad_application_effects.rs": "72525a4229c10e1f8210049720155ee03d76e18c654c0ef7642fb961bc382867",
    "rust/src/api/ad_application_effects_node_oracle.cjs": "3b0b4dfc4f1b396366e9db1b2569c8884fe16472d9a2615b508d96918c14644d",
    "rust/src/api/ad_application_effects_tests.rs": "60f4225fa57e2a4d7d8a49c05bb2885b28e05d20408fdacd8979ae9adb2f4a23",
    "rust/src/api/ad_exposure_check.bash": "f747c97f0c21ce2b02e2d86c76e908daf5ce6a2f95de0c4c569df977a9fe65e1",
    "rust/src/api/ad_exposure_route.rs": "7df94847e4385705263eca7c03b146e54d832454b8fa4e2c2f4c605709e0f6b2",
    "rust/src/api/ad_mutation_check.bash": "bcff8cc3ff280df0ddff3dcf777825f0d2dcbe878e50dcd3e43c8df3f4eb42c1",
    "rust/src/api/ad_mutation_route.rs": "4d1f82bf72519360efeedfbbe50b716b1c04ad5572c41caaa7785e465702afff",
    "rust/src/contract/generated_ads.rs": "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    "rust/src/persistence/ad_exposure_claim.rs": "39f31a822d421762433f5f27f38010dd73f27cb8ae4507ef07a518a65beaed45",
    "rust/src/persistence/ad_exposure_claim_check.py": "3ad8bbfc9882566c95050220a35ca7818dd6903b5885a45c1c0b7568ba835689",
    "rust/src/persistence/ad_exposure_issue.rs": "88bf4274ac66e2a72c967cc1245f350cec5ce980becb2b6c24a375a3928d970f",
    "rust/src/persistence/ad_exposure_issue_check.py": "51d4d697e0ede77d9ab96c90cd8f17dbe1bcae1675d26222f60936f27c73d5dd",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "server/controllers/api/ads.ts": "076d940007df7f0d74ec185a4d29755f49dee270ba1078cefa806b25021ad25b",
    "server/lib/adOrigin.ts": "75d5d64c9790dc3e55ca79548c7bdc0b1f7c46f3deb326a33ae96522b4aa6366",
    "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/services/public/adTracking.ts": "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
    "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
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


# reject source, accepted owner, dependency, or tool drift
def verify_pins() -> None:
    # check every reviewed authority before executing it
    for source, expected in PINS.items():
        path = Path(source)
        # repository-relative pins resolve below the exact checkout
        if not path.is_absolute():
            path = ROOT / path
        # fail closed instead of validating a mixed source closure
        if digest(path) != expected:
            raise RuntimeError(f"changed ad application authority: {path}")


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


# run the actual typescript controller without any network namespace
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
        f"""#![allow(dead_code, unused_imports)]
#![forbid(unsafe_code)]
mod http {{
#[path = r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;
}}
mod contract {{
#[path = r"{SRC / "contract/generated_ads.rs"}"] pub mod generated_ads;
#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfStatus {{ pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }}
}}
mod ssr {{
#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;
}}
mod persistence {{
#[path = r"{SRC / "persistence/ad_exposure_issue.rs"}"] pub mod ad_exposure_issue;
#[path = r"{SRC / "persistence/ad_exposure_claim.rs"}"] pub mod ad_exposure_claim;
#[path = r"{SRC / "persistence/supporter_runtime_read.rs"}"] pub mod supporter_runtime_read;
}}
#[path = r"{SRC / "api/ad_exposure_route.rs"}"] mod ad_exposure_route;
#[path = r"{SRC / "api/ad_mutation_route.rs"}"] mod ad_mutation_route;
#[path = r"{MODULE}"] mod ad_application_effects;
""",
        encoding="utf-8",
    )


# validate actual source cases and warning-denied rust in both profiles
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
        raise RuntimeError("unstable ad application source oracle")
    # require every reviewed actual-controller case
    if observed != "Actual ad application effects: 10 route source cases\n":
        raise RuntimeError(f"incomplete ad application source evidence:\n{observed}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ad-application-effects."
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
        # prove debug and optimized behavior against the same frozen closure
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
                "ad_application_effects::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            # reject test-count drift that could silently remove a composition branch
            if "test result: ok. 6 passed; 0 failed" not in output:
                raise RuntimeError(f"ad application adapter tests changed:\n{output}")
    verify_pins()
    print(
        "Actual ad application effects: 6 tests/profile, 10 actual route source cases, retained task custody, exact generated identity"
    )


# execute the closed validation entrypoint
if __name__ == "__main__":
    check()
