#!/usr/bin/env python3
"""Verify actual authenticated Supporter management application composition."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
PERSISTENCE = SRC / "persistence"
MODULE = API / "supporter_management_application.rs"
TESTS = API / "supporter_management_application_tests.rs"
SUPPORTER_MANAGEMENT = API / "supporter_management.rs"
READ_SQL = PERSISTENCE / "supporter_management_read_sql.rs"
ADMISSION = PERSISTENCE / "supporter_management_admission.rs"
RUNTIME_READ = PERSISTENCE / "supporter_runtime_read.rs"
AUTH = SRC / "http/application_auth.rs"
SNAPSHOT_SCALARS = SRC / "ssr/snapshot_scalars.rs"
CONTROLLER = ROOT / "server/controllers/api/supporter.ts"
SERVICE = ROOT / "server/lib/supporter.ts"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PINS = {
    MODULE: "2512824e46b11787e20149d6f0951374549335efef83e6f720bf0c345e1c9092",
    TESTS: "db70aa753dd16c57aaaa3e280b6d31612249265045186d7e162228ebb35fee14",
    SUPPORTER_MANAGEMENT: "788b3e0bc9f3cd60928032e5c1144ff893d6fedadb46620ae91fb9e4d57ef089",
    READ_SQL: "267a67ed280a83572669a9c632a98d5a2a31d2f4ef0d04bbe4747707ce379e13",
    ADMISSION: "33cb92bf84bafdaaad9b1c1eaf672f185de3e660da640fe358733af91bece74f",
    RUNTIME_READ: "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    AUTH: "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    SRC
    / "contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    SNAPSHOT_SCALARS: "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    CONTROLLER: "dee0219a9ec8b48f18ab4af1e095dda590b33edaacdedacb49248a8ca200fdcb",
    SERVICE: "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


def digest(path: Path) -> str:
    """Hash one exact source or executable input in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # Keep validation memory independent of artifact size.
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def verify_pins() -> None:
    """Reject drift in every reviewed source and executable owner."""
    # Bind each authority before any compiler or source check executes.
    for path, expected in PINS.items():
        if digest(path) != expected:
            raise RuntimeError(
                f"changed Supporter management application authority: {path}"
            )


def verify_source_route() -> None:
    """Bind the application boundary to the authenticated TypeScript POST route."""
    controller = CONTROLLER.read_text(encoding="utf-8")
    service = SERVICE.read_text(encoding="utf-8")
    controller_evidence = (
        'supporterRouter.post("/management", async (request, response, next) => {',
        "response.locals.user.sub,",
        'request.ip ?? "unknown"',
        "response.send({ expiresAt: null, oneTime: true, url });",
    )
    service_evidence = (
        "export const createSupporterManagementLink = async (",
        "await admitManagementAction(customer.id, ip);",
        "return await createRevenueCatManagementUrl(",
    )
    # Require every authenticated route statement used by the composition contract.
    for evidence in controller_evidence:
        if evidence not in controller:
            raise RuntimeError(
                f"missing authenticated management route evidence: {evidence}"
            )
    # Require admission to remain sequenced before provider URL creation in the source owner.
    for evidence in service_evidence:
        if evidence not in service:
            raise RuntimeError(f"missing management service evidence: {evidence}")
    if service.index(service_evidence[1]) >= service.index(service_evidence[2]):
        raise RuntimeError(
            "provider URL creation moved before durable management admission"
        )


def run(*command: object) -> str:
    """Run one deterministic local validation command with complete diagnostics."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # Preserve the exact command and merged diagnostic on failure.
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_root(path: Path) -> None:
    """Compose accepted modules without selecting a physical runtime."""
    path.write_text(
        f'''#![forbid(unsafe_code)]
pub mod contract {{
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {{ pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }}
    #[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;
}}
pub mod ssr {{ #[path = r"{SNAPSHOT_SCALARS}"] pub mod snapshot_scalars; }}
#[path = r"{AUTH}"] pub mod application_auth;
pub mod http {{ pub use crate::application_auth; }}
#[path = r"{ADMISSION}"] pub mod supporter_management_admission;
pub mod api {{
    #[path = r"{SUPPORTER_MANAGEMENT}"] pub mod supporter_management;
    #[path = r"{MODULE}"] pub mod supporter_management_application;
}}
pub mod persistence {{
    pub use crate::supporter_management_admission;
    #[path = r"{RUNTIME_READ}"] pub mod supporter_runtime_read;
    #[path = r"{READ_SQL}"] pub mod supporter_management_read_sql;
}}
''',
        encoding="utf-8",
    )


def check() -> None:
    """Run source binding, strict lint, and both Rust code-generation profiles."""
    verify_pins()
    verify_source_route()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-management-application."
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
        # Require the same application behavior under debug and optimized generation.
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
                "api::supporter_management_application::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print(
        "Actual Supporter management application: authenticated subject/IP, concrete SQL, "
        "dual-principal commit, retained provider receipt, and source wire passed "
        "4 tests/profile with strict Clippy"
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
