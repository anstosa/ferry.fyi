#!/usr/bin/env python3
"""Verify held WSF notification categories against actual TypeScript source."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
SPIKES = ROOT / "rust/spikes"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PRETTIER_IMPL = ROOT / "node_modules/prettier/index.cjs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
LUXON = ROOT / "node_modules/luxon/build/node/luxon.js"
ORACLE = JOBS / "wsf_notification_categories_node_oracle.cjs"
CAPACITY_CHECK = JOBS / "wsf_capacity_refresh_async_check.py"

NOTIFICATION_MODULES = (
    "push_queue_submit",
    "alert_subscription_rules",
    "wsf_notification_dispatch",
    "wsf_cancellation_notifications",
    "wsf_delay_notifications",
    "wsf_sailing_lifecycle_notifications",
    "wsf_corrected_departure",
    "wsf_gps_delay",
    "wsf_vessel_status_refresh",
    "wsf_vessel_status_projection",
    "wsf_vessel_model_cache",
    "wsf_lifecycle_vessel_observation",
)
NOTIFICATION_INPUTS = (
    *(JOBS / f"{module}.rs" for module in NOTIFICATION_MODULES),
    JOBS / "alert_subscription_rules_tests.rs",
    JOBS / "wsf_delay_notifications_tests.rs",
    JOBS / "wsf_sailing_lifecycle_notifications_tests.rs",
    JOBS / "wsf_vessel_model_cache_tests.rs",
    JOBS / "wsf_lifecycle_vessel_observation_tests.rs",
)
CONTRACT_INPUTS = (
    SRC / "contract/mod.rs",
    SRC / "contract/generated.rs",
    SRC / "contract/generated_schedule.rs",
    SRC / "contract/generated_alert_subscriptions.rs",
)
TS_INPUTS = (
    ROOT / "server/lib/cancellationNotifications.ts",
    ROOT / "server/lib/delayNotifications.ts",
    ROOT / "server/lib/sailingLifecycleNotifications.ts",
    ROOT / "server/lib/push.ts",
    ROOT / "server/lib/pushSubscriptions.ts",
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/models/Schedule.ts",
    ROOT / "server/models/Terminal.ts",
    ROOT / "server/models/Vessel.ts",
    ROOT / "shared/lib/alertSubscriptions.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "shared/lib/projectedTiming.ts",
    ROOT / "shared/lib/tidalCancellationRisk.ts",
)
VALIDATOR_INPUTS = (
    NODE,
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    RUFF,
    BWRAP,
    PRETTIER,
    PRETTIER_IMPL,
    TYPESCRIPT,
    LUXON,
    ORACLE,
    CAPACITY_CHECK,
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
    JOBS / "wsf_lifecycle_vessel_observation_node_oracle.cjs",
)
PINNED_INPUTS = (
    *VALIDATOR_INPUTS,
    *NOTIFICATION_INPUTS,
    *CONTRACT_INPUTS,
    *TS_INPUTS,
)
PINNED_HASHES = (
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "20b7d03b2a3936e73ad3eaba0cabe4a105973e593890a3b17cd33ae35e0cf55b",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    "2d3945869e55b98fad57877fa3590ee6b845439a2a9f9b7d35ae555ae90ac9a1",
    "2a6847ce2b94eb8a30f78b119ae9ddcea2bcade66338f1a404df29fcb6f47885",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "7c33b0e2360187bd57682d623d5ca5384768f5fdd22dcc8100032a6d981e1c72",
    "d9512cb83bd7e2f6b79507492731fe5bc511aba9be9b7558a0ffff56f0414c30",
    "31742def17ee03a8c5d8535e936c7dbd4700285448fa3feaf23ff8ae54c18161",
    "5f4827cea65c961bbcb9e3992655d92acebd82014409e261ef752774156317b4",
    "0c2609612f805cf5ffdf7e7cc04b6b339939424e03f31a5e3edd1ee0b8b95352",
    "725d31feb3158def21a332d0eccdd90d3fd754156b914099528d3709f230de9e",
    "5359f23e938f9deb39a6846d0aac6646c543f0239ce72eea16351fed8e12319f",
    "b4f1dd03e5f2d1625cf5da2ce1156609c8543f5dd75de5ef883abfec087367db",
    "e076949263f94ec2908368755358eaa7fe83d0b46447ff670ceb036f4541eb4f",
    "ad5053d6dda63d55e01369191d0846c03d8a24e0e59de0f9a7fbfdb252f728dc",
    "91beee7e4910de24c5bf3b9812866ebf16bfdd24676f1cf682d2d32f760c72cf",
    "e2efc8c3e7b32ce22504abcdf5746a2958dd0f027bada9fe1a9b0b04775be266",
    "39be973211d0b3df236f34e9c4c77625a2893b4bee721a9281c9c4353b7d609f",
    "27e41a8a8f34e90e1a7541861bfe873c53aab28deb04ccd6ba029ccab877a3df",
    "9b34cf27727dbd7def4b7f70108c9127497e15ce360b9582d72be2bf40dbc886",
    "fab98ef7bf6a5aac81917e749191d43d513a488382ea39566fb17b65d6caafe4",
    "16b431f9c9872d48e87faff5057a344804f96697080fbdd8db9950d4adf86ab3",
    "e635a08cee8eed7a4d6a9caff174ee4118a409a55939d064cbab3200d0370979",
    "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "ea09f1471e05deedb1ca6d67fc412564b71c02b6279a22e476095c4b2bc47811",
    "e66b1183eea55b7b5cd37217b49240067c52d7df2344ee906674853483d7817c",
    "75d705d1f9894aac4b3e7daff276be7d4827c930f8228d4dce353e6b08715157",
    "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c",
    "4e0dba1ba9d18d8810c3eb1b9e33c04e4930a73940deb3dd0b73bea5f7ef7d1a",
    "dae37438d63f77378a1d5c9d5b42955c0cacf76b9d656ee341c8f68adc4db3a8",
    "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "614897613aeb9f9268ec47b862764f194b20fba763b34f145c19cdab5bfa45ac",
    "a6a216a920ffb460d022d0ce151a8cb71b688d4f36048c49afd04d42d4cc5219",
    "3777624733295d6ca9e75432358a773156b4a55c212b8a0874ae28ed5c9949df",
    "e86ca26ec9c3b4f05f8e935658dcf5ee92dfc90a8c463a62cb4eb9b710cd2127",
    "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e",
    "b1c51a025c13a145d5d073ebcbd743ca21212c33288013ecba26eabb5a05a7e1",
)
PINNED = dict(zip(PINNED_INPUTS, PINNED_HASHES, strict=True))

FOCUSED_TESTS = (
    ("jobs::alert_subscription_rules::tests::", 11),
    ("jobs::wsf_notification_dispatch::tests::", 3),
    ("jobs::wsf_cancellation_notifications::tests::", 7),
    ("jobs::wsf_delay_notifications::tests::", 8),
    ("jobs::wsf_sailing_lifecycle_notifications::tests::", 9),
    ("jobs::wsf_lifecycle_vessel_observation::tests::", 2),
)
EXPECTED_ORACLE = (
    "cancellation\tquery=cancellations|10|1795554000|10,20|false|Alpha/Beta has cancellations|WSF cancelled the 1:00 PM sailing.|https://fixture.invalid/alpha/beta/alerts|1795550400\teffects=query:cancellations>push:cancellations-1>push:cancellations-2",
    "delay\tescalation=delays|10|1795554000|10,20|false|Alpha/Beta is 30+ mins behind|Fixture Vessel is 35mins late|https://fixture.invalid/alpha/beta|1795550400\trecovery=delays|10|1795554000|10,20|false|Alpha/Beta is back on schedule|All ferries are back on schedule|https://fixture.invalid/alpha/beta|1795550400\teffects=query:delays>push:delays-1>push:delays-2>query:delays>push:delays-1>push:delays-2",
    "lifecycle\tquery=sailing-updates|10|1795549200|10,20|true|Vessel has arrived|Fixture Vessel arrived on time.|https://fixture.invalid/alpha/beta?date=2026-11-24&sailing=1795549200&tab=sailing|1795550400\treplayed=sailing-updates|10|1795549200|10,20|true|Vessel has arrived|Fixture Vessel arrived on time.|https://fixture.invalid/alpha/beta?date=2026-11-24&sailing=1795549200&tab=sailing|1795550400\teffects=query:sailing-updates>push:sailing-updates-1>push:sailing-updates-2>cleanup:10:20:1795549200:10>query:sailing-updates>push:sailing-updates-1>push:sailing-updates-2>cleanup:10:20:1795549200:10",
)


def digest(path: Path) -> str:
    """Hash one exact source, compiler, oracle, or accepted checker input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def capacity_graph() -> dict[str, object]:
    """Load the accepted real forecast graph used by the capacity checker."""
    return runpy.run_path(str(CAPACITY_CHECK), run_name="notification_forecast_graph")


def verify_pins() -> None:
    """Reject direct drift and revalidate the accepted forecast ancestry."""
    # an incomplete freeze cannot authorize tool or source execution
    if len(PINNED) != len(PINNED_INPUTS):
        raise RuntimeError("notification category pins are not frozen")
    # each direct input remains byte-exact for this result
    for path, expected in PINNED.items():
        actual = digest(path)
        # reject drift rather than accepting nearby source behavior
        if actual != expected:
            raise RuntimeError(f"changed notification input: {path}; got {actual}")
    capacity_graph()["verify_pins"]()


def run(*command: object) -> str:
    """Run one bounded compiler, formatter, oracle, or test command."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                "CI": "1",
                "FORCE_COLOR": "0",
                "HOME": "/nonexistent",
                "LC_ALL": "C",
                "NODE_DISABLE_COMPILE_CACHE": "1",
                "NODE_ENV": "test",
                "NO_COLOR": "1",
                "PATH": f"{NODE.parent}:/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE": "1",
                "TMPDIR": "/dev/shm",
                "TZ": "America/Los_Angeles",
            },
            stderr=subprocess.STDOUT,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.output) from error


def run_oracle() -> None:
    """Execute actual source twice and require exact deterministic ASCII output."""
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    first = run(NODE, ORACLE)
    second = run(NODE, ORACLE)
    # repeated execution must not retain category state or clock drift
    if first != second:
        raise RuntimeError("notification category oracle is nondeterministic")
    # split only ASCII newlines so no source value can add a hidden row
    lines = first.rstrip("\n").split("\n")
    if tuple(lines) != EXPECTED_ORACLE:
        raise RuntimeError(f"notification category oracle changed:\n{first}")
    # every observation stays printable and contains no recipient data
    if not first.isascii() or any(ord(character) < 9 for character in first):
        raise RuntimeError("notification category oracle emitted unsafe bytes")


def harness_text() -> str:
    """Compose real forecast, notification, contract, and SQL owners as one crate."""
    capacity = capacity_graph()
    broad = capacity["broad_modules"]()
    added = tuple(
        module for module in capacity["ADDED_JOB_MODULES"] if module not in broad
    )
    modules = tuple(dict.fromkeys((*broad, *added, *NOTIFICATION_MODULES)))
    lines = [
        "#![forbid(unsafe_code)]",
        (
            '#![expect(clippy::duplicate_mod, reason = "pinned owners independently '
            'include accepted scalar helpers")]'
        ),
        "pub mod contract {",
        f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
        "pub use core_contract::*;",
        f'#[path = r"{SRC / "contract/generated_alert_subscriptions.rs"}"] pub mod generated_alert_subscriptions;',
        "}",
        f'#[path = r"{SRC / "ssr/pacific_projection.rs"}"] pub mod pacific_projection;',
        "pub mod jobs {",
    ]
    # expose each actual job owner once in its production namespace
    for module in modules:
        # the accepted prepared pool is outside this notification composition
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "used by the omitted accepted prepared schedule pool")]'
            )
        # the actual async effects consumer is outside this notification composition
        if module == "wsf_scheduled_forecast":
            lines.append(
                '#[expect(dead_code, reason = "used by the omitted accepted async effects composition")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.extend(("}", "pub mod persistence {"))
    # preserve the two actual SQL adapters required by the capacity graph
    for module in capacity["PERSISTENCE_MODULES"]:
        lines.append(f'#[path = r"{PERSISTENCE / f"{module}.rs"}"] pub mod {module};')
    lines.extend(
        (
            "}",
            "pub use jobs::ownership;",
            "pub use jobs::wsf_job_json_provider;",
            "pub use jobs::wsf_json_provider;",
            "pub use jobs::wsf_json_shape;",
            "",
        )
    )
    return "\n".join(lines)


def run_rust_checks() -> None:
    """Compile warning-denied production tests and run each category in two profiles."""
    capacity = capacity_graph()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-notification-categories-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        dependencies = capacity["compile_json_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "notification-categories.rmeta",
        )
        # execute identical focused behavior in debug and optimized builds
        for profile in ("0", "3"):
            binary = scratch / f"notification-categories-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # each filter must execute its exact frozen test count
            for test_filter, expected in FOCUSED_TESTS:
                output = run(binary, test_filter, "--test-threads=1")
                marker = f"test result: ok. {expected} passed; 0 failed"
                # missing or partial category execution is not evidence
                if marker not in output:
                    raise RuntimeError(output)


def check() -> None:
    """Run source, ancestry, formatting, oracle, and two-profile verification."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *NOTIFICATION_INPUTS)
    run_oracle()
    run_rust_checks()
    total = sum(count for _, count in FOCUSED_TESTS)
    print(
        "WSF notification categories: 3 actual TypeScript observations and "
        f"{total} focused Rust tests passed in debug and optimized profiles"
    )


def isolated_command() -> list[str]:
    """Build the read-only no-network command with volatile compiler output."""
    return [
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
        "CI=1",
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
    ]


if __name__ == "__main__":
    verify_pins()
    subprocess.run(isolated_command(), check=True, env=os.environ.copy())
    verify_pins()
