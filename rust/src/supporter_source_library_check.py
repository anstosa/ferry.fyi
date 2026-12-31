#!/usr/bin/env python3
"""Compile and test the actual unified backend source graph without physical drivers."""

import argparse
import hashlib
import json
import os
import re
import runpy
import stat
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "rust/src/supporter_source_library.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
BWRAP = Path("/usr/bin/bwrap")
NODE = Path("/home/ubuntu/n/bin/node")
SPIKES = ROOT / "rust/spikes"
TIDE_BUILD = ROOT / "rust/src/jobs/wsf_admitted_exact_short_check.py"
TIDE_BUILD_SHA256 = "cce7a03b6f3ae95a34441b4d5ac320af4582da969ae5c6c0cee1f4cbf0b6d8f2"
SCALAR_SOURCES = {
    "js_number_text": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "js_json_text": "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
}
SPORTS_SOURCES = {
    "demand_event_persist": "ba7c26df76604a8f1709a5e0a79984badd242d0e884b2c71db1c1fc37076c518",
    "sports_schedule": "b9965cdc721c399279d308ccccb5d6f39c6827e23754e47d0b89960e7f3434e8",
    "sports_provider_iso": "7717f3ec8cfebbb47f30a438776c11506c52cae9e67bf15398901964fd276ed8",
    "sports_provider_shape": "75c80c8afc482bc87b2903c172c3a7efe404cd89fad8ba3a9058526a21b6bf53",
    "sports_provider_wire": "cabd265de5d05559ac55cac204518fa48f7a8a4eae86a4cb0ee7d758aacbac6a",
}
MODULE_INVENTORIES = {
    "--crate-type=rlib": (
        894,
        "1000553ac6e85b676f9d840f999be548143b2695b6600d26e8cb62ededd489e6",
    ),
    "--test": (
        1567,
        "926475b62d01d8fa682ae85c5970104af1b1ac44c55184cd431e0459b153def1",
    ),
}
NOTIFICATION_CONTRACT_MODULE = "rust/src/contract/generated_notifications.rs"
RETIRED_PUSH_POLICY_TEST_INPUT = "tests/server/push-notification-policy.test.ts"
TEST_INVENTORY = (
    3420,
    "f994c7ad170dd34da891a457c48eca10a6dfc8f5269fe76fda8104c7096c768b",
)
# record committed case changes after the historical inventory
ADDED_APPLICATION_CASES = {
    # cover bare camera not-found without consuming other route owners
    "http::ordinary_request_body::tests::bare_camera_reads_return_structured_not_found: test",
    "http::ordinary_request_body::tests::bare_camera_not_found_preserves_other_owners: test",
    "api::camera_ai_lifecycle_service::tests::selected_start_delegates_camera_to_the_same_tracked_lifecycle: test",
    "api::camera_ai_lifecycle_service_application::tests::delegates_selected_camera_to_native_lifecycle: test",
    "api::camera_ai_mutation::tests::invalid_selected_start_never_invokes_service: test",
    "api::camera_ai_mutation::tests::selected_start_returns_only_its_acknowledged_run_id: test",
    "api::camera_ai_mutation::tests::start_body_decoder_rejects_caller_owned_fields_and_malformed_ids: test",
    "api::camera_ai_read_application::tests::trial_review_requires_owner_and_shared_rate_admission: test",
    # cover repeated source refresh after a discarded notification handoff
    "jobs::wsf_terminal_refresh::async_refresh::tests::discarded_terminal_receipt_leaves_same_flush_repeatable: test",
    "jobs::wsf_delay_notifications::tests::elapsed_upcoming_flags_do_not_keep_morning_watches_active: test",
    "jobs::wsf_delay_notifications::tests::stale_copied_gps_cannot_target_a_morning_watch_at_a_later_escalation: test",
    "jobs::wsf_delay_notifications::tests::expired_live_delay_preserves_threshold_until_observed_recovery: test"
}
RENAMED_APPLICATION_CASES = {
    "api::ordinary_camera_ai_mutation_application::tests::start_run_rejects_a_non_object_body: test":
        "api::ordinary_camera_ai_mutation_application::tests::start_run_preserves_acknowledged_run_id: test",
    "jobs::wsf_fare_policy::tests::validates_generation_and_permanent_review_policy: test":
        "jobs::wsf_fare_policy::tests::validates_generation_and_review_age_boundaries: test"
}
APPLICATION_RENDERER_SUITE = "http::browser_application_document_sources::tests::"
APPLICATION_RENDERER_CASE = APPLICATION_RENDERER_SUITE + (
    "application_navigation_uses_shared_node_renderer"
)
BUILT_APPLICATION_RENDERER_CASES = (
    APPLICATION_RENDERER_SUITE + "application_navigation_uses_built_app_renderer",
    APPLICATION_RENDERER_SUITE + "application_navigation_uses_built_home_renderer",
    APPLICATION_RENDERER_SUITE + "application_web_document_handoff_preserves_static_precedence",
)
RENDERER_BRIDGE_CASE = (
    APPLICATION_RENDERER_SUITE + "application_navigation_samples_built_renderer_bridge"
)
BUILT_RENDERER_ENTRY = "entry-server.mjs"
MAX_BUILT_RENDERER_BYTES = 8 * 1024 * 1024
BRIDGE_WARMUP = 12
BRIDGE_SAMPLES = 64
MAX_BRIDGE_INPUT_BYTES = 65_536


def run(
    *command: object,
    timeout: int | None = None,
    merge_stderr: bool = True,
    input_text: str | None = None,
    private_output: bool = False,
    server_typescript: bool = False,
) -> str:
    """Execute a bounded local source check in the isolated filesystem."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            text=True,
            stderr=subprocess.STDOUT if merge_stderr else None,
            timeout=timeout,
            **({"input": input_text} if input_text is not None else {}),
            env={
                "HOME": "/nonexistent",
                "PATH": "/usr/bin:/bin",
                "LC_ALL": "C",
                "TMPDIR": "/dev/shm",
                "TZ": "UTC",
                **({"TS_NODE_PROJECT": str(ROOT / "server/tsconfig.json")} if server_typescript else {}),
            },
        )
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        # retain compiler and assertion diagnostics across the namespace boundary
        if private_output:
            error.output = None
            error.stderr = None
        elif isinstance(error.output, str):
            error.add_note(error.output)
        raise


def verify_inventory(entries: list[str], expected: tuple[int, str]) -> None:
    """Reject omitted or substituted modules or tests, not just reduced totals."""
    digest = hashlib.sha256(("\n".join(sorted(entries)) + "\n").encode()).hexdigest()
    if (len(entries), digest) != expected:
        raise RuntimeError(f"unexpected source inventory: {len(entries)} {digest}")


def verify_application_modules(entries: list[str], mode: str) -> None:
    """Require the baseline graph with the reviewed notification input changes."""
    # reject missing or duplicate coverage before checking the baseline
    if entries.count(NOTIFICATION_CONTRACT_MODULE) != 1:
        raise RuntimeError("notification contract is missing or duplicated")
    # Vitest owns the direct HTTP provider boundary without embedding its fixture in Rust
    if RETIRED_PUSH_POLICY_TEST_INPUT in entries:
        raise RuntimeError("retired push policy fixture is still embedded in the Rust graph")
    baseline = [entry for entry in entries if entry != NOTIFICATION_CONTRACT_MODULE]
    # reconstruct only the historical test graph before checking its exact pin
    if mode == "--test":
        baseline.append(RETIRED_PUSH_POLICY_TEST_INPUT)
    verify_inventory(baseline, MODULE_INVENTORIES[mode])


def verify_application_cases(entries: list[str]) -> None:
    """Require the historical roster and the exact reviewed case delta."""
    required = ADDED_APPLICATION_CASES | RENAMED_APPLICATION_CASES.keys()
    # reject omitted or duplicated current cases
    if not required.issubset(entries) or len(entries) != len(set(entries)):
        raise RuntimeError("application test roster delta mismatch")
    projected = [
        RENAMED_APPLICATION_CASES.get(entry, entry)
        for entry in entries
        if entry not in ADDED_APPLICATION_CASES
    ]
    verify_inventory(projected, TEST_INVENTORY)


def verify_generated_coverage_graph(paths: list[str]) -> None:
    """Require every source-generator output to belong to the compiled Rust graph."""
    required = json.loads(
        run(
            NODE,
            "--input-type=module",
            "-e",
            'import { SOURCE_GENERATOR_FAMILIES as families } from "./rust/tools/generate-shared-contract-coverage.mjs";'
            ' console.log(JSON.stringify([...new Set(families.map((family) => family.outputPath))]));',
        )
    )
    # reject unexpected registry shapes before claiming graph membership
    if not isinstance(required, list) or not required or any(
        not isinstance(path, str) or not path.startswith("rust/src/")
        for path in required
    ):
        raise RuntimeError("invalid shared contract generator output registry")
    missing = sorted(set(required) - set(paths))
    # a generated but uncompiled carrier is not source graph closure
    if missing:
        raise RuntimeError(f"uncompiled generated contract outputs: {missing}")


def verify_web_body_error_node_rows() -> None:
    """Replay the installed Express sender before verifying the Rust fixture rows."""
    http = SOURCE.parent / "http"
    actual = run(
        NODE,
        ROOT / "scripts/register-esbuild.js",
        http / "web_body_error_node_oracle.cjs",
        server_typescript=True,
    )
    # replay the current oracle rather than silently accepting drifted golden rows
    expected = (http / "web_body_error_finalhandler_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("production web body error oracle rows changed")


def verify_webhook_precontroller_node_rows() -> None:
    """Replay the source-owned webhook failure wire before the Rust fixtures."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "webhook_precontroller_node_oracle.cjs", timeout=20)
    # keep actual installed parser and response behavior bound to the Rust comparison
    expected = (http / "webhook_precontroller_wire_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("RevenueCat webhook failure wire oracle rows changed")


def verify_paid_fallback_node_rows() -> None:
    """Replay current paid middleware and the installed fallback response sender."""
    http = SOURCE.parent / "http"
    actual = run(
        NODE,
        ROOT / "scripts/register-esbuild.js",
        http / "paid_fallback_node_oracle.cjs",
        timeout=20,
        server_typescript=True,
    )
    # fail if the real source or installed sender no longer produces the same wire
    expected = (http / "paid_fallback_wire_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("paid-family fallback wire oracle rows changed")


def verify_native_candidate_body_node_rows() -> None:
    """Replay the native router's actual strict parser and rejection sender."""
    http = SOURCE.parent / "http"
    actual = run(
        NODE,
        ROOT / "scripts/register-esbuild.js",
        http / "native_candidate_body_node_oracle.cjs",
        timeout=20,
        server_typescript=True,
    )
    # pin the production parser boundary without opening native effects
    expected = (http / "native_candidate_body_wire_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("native candidate body wire oracle rows changed")


def verify_ad_report_error_node_rows() -> None:
    """Replay the current private report router and production outer error sender."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ad_report_error_node_oracle.cjs", timeout=20)
    # keep early parsing and admitted handler errors bound to their exact stage
    expected = (http / "ad_report_error_wire_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("private ad-report error wire oracle rows changed")


def verify_nested_router_options_node_rows() -> None:
    """Replay current nested registrations and installed automatic OPTIONS."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "router_options_node_oracle.cjs", timeout=20)
    # pin both selected wire and router fallthrough boundaries
    expected = (http / "router_options_wire_rows.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("nested automatic OPTIONS oracle rows changed")


def verify_ordinary_preflight_node_rows() -> None:
    """Replay the installed ordinary API preflight, parser and guard topology."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ordinary_preflight_node_oracle.cjs", timeout=20)
    expected = (http / "ordinary_preflight_node_oracle.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("ordinary preflight oracle rows changed")


def verify_ordinary_options_auth_node_rows() -> None:
    """Replay installed OAuth rejections and inert mount-auth continuation cases."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ordinary_options_auth_node_oracle.cjs", timeout=20)
    expected = (http / "ordinary_options_auth_node_oracle.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("ordinary OPTIONS auth oracle rows changed")


def verify_ordinary_options_child_node_rows() -> None:
    """Replay non-admin child router OPTIONS and matched parameter failures."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ordinary_options_child_node_oracle.cjs", timeout=20)
    expected = (http / "ordinary_options_child_node_oracle.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("ordinary OPTIONS child router oracle rows changed")


def verify_ordinary_options_late_routes_node_rows() -> None:
    """Replay Features method selection and ordered Leaderboards subject gates."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ordinary_options_late_routes_node_oracle.cjs", timeout=20)
    expected = (http / "ordinary_options_late_routes_node_oracle.tsv").read_bytes()
    # require the current installed router and middleware to agree byte for byte
    if actual.encode("ascii") != expected:
        raise RuntimeError("ordinary OPTIONS Features/Leaderboards oracle rows changed")


def verify_ordinary_options_environment_node_rows() -> None:
    """Replay environment mounts, guards and ordered camera-router rate budgets."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "ordinary_options_environment_node_oracle.cjs", timeout=20)
    expected = (http / "ordinary_options_environment_node_oracle.tsv").read_bytes()
    # reject a change in the installed environment-specific wire observations
    if actual.encode("ascii") != expected:
        raise RuntimeError("ordinary OPTIONS environment oracle rows changed")


def verify_admin_options_owner_node_rows() -> None:
    """Replay isolated Express owner verification and admin router OPTIONS."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "admin_options_owner_node_oracle.cjs", timeout=20)
    expected = (http / "admin_options_owner_node_oracle.tsv").read_bytes()
    if actual.encode("ascii") != expected:
        raise RuntimeError("admin OPTIONS owner oracle rows changed")


def verify_http_security_node_rows() -> None:
    """Replay the global security policy and canonical configuration projection."""
    http = SOURCE.parent / "http"
    actual = run(NODE, http / "http_security_node_oracle.cjs", timeout=20)
    expected = (http / "http_security_node_oracle.tsv").read_bytes()
    if actual.encode("utf-8") != expected:
        raise RuntimeError("global HTTP security oracle rows changed")


def compile_internal_source_libraries(
    scratch: Path, profile: str, *, compiler: Path | None = None
) -> tuple[str, ...]:
    """Build only the existing audited in-repo scalar, tidal and sports source crates."""
    # freeze the existing audited crate list and its source-pin verification
    if hashlib.sha256(TIDE_BUILD.read_bytes()).hexdigest() != TIDE_BUILD_SHA256:
        raise RuntimeError("changed internal tidal source-build authority")
    tide = runpy.run_path(str(TIDE_BUILD))
    tide["verify_tide_source_pins"]()
    # bind the additional exact scalar and sports owners used by the actual provider graph
    for name, expected in (SCALAR_SOURCES | SPORTS_SOURCES).items():
        actual = hashlib.sha256((SPIKES / f"{name}.rs").read_bytes()).hexdigest()
        if actual != expected:
            raise RuntimeError(f"changed internal source owner: {name}")
    scratch.mkdir()
    dependencies = ["-L", f"dependency={scratch}"]
    # compile the original source units in their audited dependency order
    for name in (*SCALAR_SOURCES, *tide["TIDE_RLIBS"], *SPORTS_SOURCES):
        output = scratch / f"lib{name}.rlib"
        run(
            compiler if compiler is not None else RUST / "rustc",
            "--edition=2024",
            "--crate-type=rlib",
            "-Dwarnings",
            "-C",
            f"opt-level={profile}",
            *dependencies,
            SPIKES / f"{name}.rs",
            "-o",
            output,
        )
        dependencies.extend(("--extern", f"{name}={output}"))
    return tuple(dependencies)


def check() -> None:
    """Verify production compilation and the actual combined tests in both profiles."""
    verify_web_body_error_node_rows()
    verify_webhook_precontroller_node_rows()
    verify_paid_fallback_node_rows()
    verify_native_candidate_body_node_rows()
    verify_ad_report_error_node_rows()
    verify_nested_router_options_node_rows()
    verify_ordinary_preflight_node_rows()
    verify_ordinary_options_auth_node_rows()
    verify_ordinary_options_child_node_rows()
    verify_ordinary_options_late_routes_node_rows()
    verify_ordinary_options_environment_node_rows()
    verify_admin_options_owner_node_rows()
    verify_http_security_node_rows()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-unified-source-"
    ) as directory:
        scratch = Path(directory)
        dependencies = compile_internal_source_libraries(scratch / "internal-0", "0")
        common = ("--edition=2024", "-Dwarnings", SOURCE, *dependencies)
        for mode, name in (
            ("--crate-type=rlib", "libgraph.rlib"),
            ("--test", "tests"),
        ):
            # lint, emit exact dependency paths and build the debug artifact in one strict invocation
            dep_info = scratch / "graph.d"
            artifact = scratch / name
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "-C",
                "opt-level=0",
                "--out-dir",
                scratch,
                f"--emit=dep-info={dep_info},link={artifact}",
            )
            # the pinned driver must actually emit both files inside the private scratch
            if not dep_info.is_file() or not artifact.is_file():
                raise RuntimeError(f"missing strict debug artifact: {name}")
            paths = dep_info.read_text().splitlines()[0].split(": ", 1)[1].split()
            relative_paths = [str(Path(path).resolve().relative_to(ROOT)) for path in paths]
            verify_application_modules(relative_paths, mode)
            # require the shared generator registry to be compiled in production mode
            if mode == "--crate-type=rlib":
                verify_generated_coverage_graph(relative_paths)
        for profile in ("0", "3"):
            # reuse the strictly linted debug artifacts; rebuild both actual optimized artifacts
            if profile == "3":
                dependencies = compile_internal_source_libraries(
                    scratch / "internal-3", profile
                )
                common = ("--edition=2024", "-Dwarnings", SOURCE, *dependencies)
                # match the code-generation profile of all local source crates
                for mode, name in (
                    ("--crate-type=rlib", "libgraph.rlib"),
                    ("--test", "tests"),
                ):
                    run(
                        RUST / "rustc",
                        *common,
                        mode,
                        "-C",
                        f"opt-level={profile}",
                        "-o",
                        scratch / name,
                    )
            cases = run(scratch / "tests", "--list", "--format=terse").splitlines()
            verify_application_cases(cases)
            output = run(scratch / "tests", "--test-threads=1")
            result = re.search(
                r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
                output,
            )
            # require the exact tested inventory and no ignored or skipped cases
            if result is None or int(result[1]) != len(cases):
                raise RuntimeError(output)
            print(
                f"Unified backend source graph opt-level={profile}: {result[1]} tests passed"
            )


def unique_build_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    """Reject duplicate identities at any depth of the build receipt."""
    value = dict(pairs)
    # reject ambiguous field declarations rather than keeping the last value
    if len(value) != len(pairs):
        raise ValueError("duplicate renderer build receipt field")
    return value


def adopt_built_renderer(output: str, candidate: Path, destination: Path) -> None:
    """Copy only the exact bounded artifact named by one valid build receipt."""
    # reject other stdout and cap parsing before accepting a candidate identity
    if len(output) > 4096 or len(output.splitlines()) != 1:
        raise ValueError("expected one bounded renderer build receipt")
    receipt = json.loads(output, object_pairs_hook=unique_build_object)
    # require the full build schema and meaningful module counts
    if not isinstance(receipt, dict) or receipt.keys() != {
        "artifact", "bytes", "sha256", "sources"
    }:
        raise ValueError("unexpected renderer build receipt")
    size, digest, sources = receipt["bytes"], receipt["sha256"], receipt["sources"]
    if (
        receipt["artifact"] != BUILT_RENDERER_ENTRY
        or type(size) is not int
        or not 0 < size <= MAX_BUILT_RENDERER_BYTES
        or not isinstance(digest, str)
        or re.fullmatch(r"[0-9a-f]{64}", digest) is None
        or not isinstance(sources, dict)
        or sources.keys() != {"bundler", "client", "shared", "node_modules"}
        or any(type(count) is not int or count <= 0 for count in sources.values())
        or sources["bundler"] != 1
    ):
        raise ValueError("invalid renderer build identity")
    directory = os.open(candidate, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        descriptor = os.open(
            BUILT_RENDERER_ENTRY,
            os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK,
            dir_fd=directory,
        )
        with os.fdopen(descriptor, "rb") as artifact:
            # no special files, mutable paths or unbounded byte reads
            info = os.fstat(artifact.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size != size:
                raise ValueError("invalid built renderer file")
            code = artifact.read(size + 1)
    finally:
        os.close(directory)
    # bind the executed bytes to the checked module graph receipt
    if len(code) != size or hashlib.sha256(code).hexdigest() != digest:
        raise ValueError("built renderer digest mismatch")
    destination.parent.mkdir(mode=0o700)
    with destination.open("xb") as adopted:
        adopted.write(code)
    destination.chmod(0o400)


def renderer_test_passed(output: str) -> bool:
    """Reject a zero-test success if the requested fixture is not registered."""
    return re.search(
        r"test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured;", output
    ) is not None


def bridge_line(output: str, prefix: str, maximum: int) -> str:
    """Accept only one bounded line and never echo its values in an error."""
    lines = [
        line[len(prefix) :]
        for line in output.split("\n")
        if line and line.startswith(prefix)
    ]
    # reject a missing, repeated or oversized fixture response
    if len(lines) != 1 or not 0 < len(lines[0].encode()) <= maximum:
        raise ValueError("invalid isolated renderer fixture record")
    return lines[0]


def bridge_measurements(
    record: str, times: set[str], *, framed: bool
) -> dict[str, object]:
    """Accept only the fixed local timing/size report before publishing aggregates."""
    value = json.loads(record, object_pairs_hook=unique_build_object)
    sizes = {"html_bytes", "input_bytes", "reply_json_bytes"} if framed else {"html_bytes"}
    samples = "exchange_ns" if framed else "render_ns"
    # all reported values must be bounded scalars or a fixed count of warm durations
    if (
        not isinstance(value, dict)
        or value.keys() != sizes | times | {samples, "html_sha1"}
        or not isinstance(value["html_sha1"], str)
        or re.fullmatch(r"[0-9a-f]{40}", value["html_sha1"]) is None
        or any(type(value[key]) is not int or not 0 < value[key] <= 8_388_608 for key in sizes)
        or any(type(value[key]) is not int or not 0 < value[key] <= 10_000_000_000 for key in times)
        or not isinstance(value[samples], list)
        or len(value[samples]) != BRIDGE_SAMPLES
        or any(
            type(duration) is not int or not 0 < duration <= 10_000_000_000
            for duration in value[samples]
        )
    ):
        raise ValueError("invalid isolated renderer sample")
    return value


def bridge_percentiles(samples: list[int]) -> dict[str, int]:
    """Report nearest-rank p50/p95 and range; sixty-four samples do not support p99."""
    ordered = sorted(samples)
    return {
        "min_ns": ordered[0],
        "p50_ns": ordered[(50 * BRIDGE_SAMPLES + 99) // 100 - 1],
        "p95_ns": ordered[(95 * BRIDGE_SAMPLES + 99) // 100 - 1],
        "max_ns": ordered[-1],
    }


def sample_built_renderer(executor: tuple[object, ...], artifact: Path, tests: Path) -> str:
    """Return an aggregate-only local diagnostic with exact public HTML parity."""
    framed = run(
        *executor,
        "/usr/bin/env",
        f"FERRY_ISOLATED_APP_RENDERER_ARTIFACT={artifact}",
        tests,
        "--exact",
        RENDERER_BRIDGE_CASE,
        "--nocapture",
        timeout=30,
        private_output=True,
    )
    # a private fixture input must never leave the two isolated runs
    if not renderer_test_passed(framed):
        raise ValueError("isolated renderer bridge test did not finish exactly once")
    payload = bridge_line(framed, "FERRY_RENDERER_BRIDGE_INPUT ", MAX_BRIDGE_INPUT_BYTES)
    exchange = bridge_measurements(
        bridge_line(framed, "FERRY_RENDERER_BRIDGE_SAMPLE ", 4096),
        {"ready_ns", "first_exchange_ns"},
        framed=True,
    )
    if len(payload.encode()) != exchange["input_bytes"]:
        raise ValueError("isolated renderer fixture input length mismatch")
    direct_record = run(
        *executor,
        "/usr/bin/env",
        "-i",
        "LANG=C.UTF-8",
        "NODE_ENV=test",
        "TZ=UTC",
        NODE,
        "--max-old-space-size=64",
        "--max-semi-space-size=8",
        "--",
        SOURCE.parent / "ssr/sample_application_renderer_direct.mjs",
        artifact,
        timeout=30,
        input_text=payload,
        private_output=True,
    )
    direct = bridge_measurements(
        bridge_line(direct_record, "", 4096),
        {"artifact_import_ns", "first_render_ns"},
        framed=False,
    )
    # a different output is not a comparable render even for a local diagnostic
    if direct["html_bytes"] != exchange["html_bytes"] or direct["html_sha1"] != exchange["html_sha1"]:
        raise ValueError("isolated renderer outputs disagree")
    return (
        json.dumps(
            {
                "scope": "isolated_debug_fixture_not_tier_c_or_f",
                "scenario": "public_about_app_root",
                "process_order": "framed_then_direct",
                "serial_concurrency": 1,
                "warmup_after_first": BRIDGE_WARMUP,
                "measured_per_process": BRIDGE_SAMPLES,
                "input_json_bytes": exchange["input_bytes"],
                "result_json_bytes": exchange["reply_json_bytes"],
                "matching_html_bytes": exchange["html_bytes"],
                "ready_ns": exchange["ready_ns"],
                "first_exchange_ns": exchange["first_exchange_ns"],
                "exchange_including_node_render": bridge_percentiles(exchange["exchange_ns"]),
                "artifact_import_ns": direct["artifact_import_ns"],
                "first_direct_render_ns": direct["first_render_ns"],
                "direct_artifact_call": bridge_percentiles(direct["render_ns"]),
            },
            sort_keys=True,
        )
        + "\n"
    )


def check_built_renderer_cases(
    executor: tuple[object, ...], artifact: Path, tests: Path
) -> str:
    """Require each selected built AppRoot route to pass in its own namespace."""
    outputs = []
    # run each exact case against the same verified artifact
    for case in BUILT_APPLICATION_RENDERER_CASES:
        result = run(
            *executor,
            "/usr/bin/env",
            f"FERRY_ISOLATED_APP_RENDERER_ARTIFACT={artifact}",
            tests,
            "--exact",
            case,
            timeout=30,
        )
        # a missing fixture cannot pass by reporting zero selected tests
        if (
            not renderer_test_passed(result)
            or f"test {case} ... ok" not in result.splitlines()
        ):
            raise RuntimeError(result)
        outputs.append(result)
    return "".join(outputs)


def check_built_artifact(scratch: Path, tests: Path, *, sample: bool = False) -> str:
    """Keep build descendants separate from the adopted read-only artifact."""
    build_root = scratch / "builder-input"
    build_root.mkdir(mode=0o700)
    sandbox = (
        BWRAP,
        "--unshare-net",
        "--unshare-pid",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--chdir",
        ROOT,
    )
    candidate = build_root / "built-renderer"
    output = run(
        *sandbox,
        "--bind",
        build_root,
        build_root,
        "--",
        "/usr/bin/env",
        "NODE_ENV=production",
        "NODE_DISABLE_COMPILE_CACHE=1",
        "TMPDIR=/tmp",
        NODE,
        SOURCE.parent / "ssr/check_built_application_renderer.mjs",
        candidate,
        timeout=120,
        merge_stderr=False,
    )
    artifact = scratch / "built-renderer" / BUILT_RENDERER_ENTRY
    adopt_built_renderer(output, candidate, artifact)
    print(output, end="", flush=True)
    executor = (
        *sandbox,
        "--ro-bind",
        artifact.parent,
        artifact.parent,
        "--",
    )
    # sample only in the explicit local measurement mode
    if sample:
        return sample_built_renderer(executor, artifact, tests)
    return check_built_renderer_cases(executor, artifact, tests)


def check_application_renderer(*, built: bool = False, sample: bool = False) -> None:
    """Exercise the selected Node artifact through the unified Rust document owner."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-app-renderer-"
    ) as directory:
        scratch = Path(directory)
        dependencies = compile_internal_source_libraries(scratch / "internal", "0")
        kernel = scratch / "libferry_renderer_fixture_kernel.rlib"
        run(
            RUST / "rustc",
            "--edition=2024",
            "-Dwarnings",
            "--crate-type=rlib",
            "--crate-name=ferry_renderer_fixture_kernel",
            SOURCE.parent / "ssr/supervisor_fixture_kernel.rs",
            "-o",
            kernel,
        )
        artifact = scratch / "tests"
        fixture_flags = ("--cfg", "ferry_built_renderer_fixture") if built else ()
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "-Dwarnings",
            "--test",
            "--cfg",
            "ferry_renderer_linux_fixture",
            *fixture_flags,
            "--extern",
            f"ferry_renderer_fixture_kernel={kernel}",
            SOURCE,
            *dependencies,
            "-o",
            artifact,
        )
        # build only the selected real renderer and carry its exact artifact into the test
        if built:
            output = check_built_artifact(scratch, artifact, sample=sample)
        else:
            output = run(artifact, "--exact", APPLICATION_RENDERER_CASE, timeout=30)
            # reject a zero-test success if the fixture path or configuration drifts
            if not renderer_test_passed(output):
                raise RuntimeError(output)
        print(output, end="")


def check_built_application_renderer() -> None:
    """Test full static precedence and real AppRoot SSR without booting the server."""
    check_application_renderer(built=True)


def sample_application_renderer_bridge() -> None:
    """Compare phases for one built SSR fixture without claiming benchmark fidelity."""
    check_application_renderer(built=True, sample=True)


def main() -> None:
    """Select only a fixed check inside the read-only network and PID namespace."""
    parser = argparse.ArgumentParser(description=__doc__)
    fixture_group = parser.add_mutually_exclusive_group()
    fixture_group.add_argument(
        "--application-renderer-fixture",
        action="store_true",
        help="run the opt-in Node fixture rather than the general source checks",
    )
    fixture_group.add_argument(
        "--built-application-renderer-fixture",
        action="store_true",
        help="build and exercise the actual AppRoot instead of the minimal renderer",
    )
    fixture_group.add_argument(
        "--sample-application-renderer-bridge",
        action="store_true",
        help="observe serial framed and direct render latency in the isolated fixture",
    )
    options = parser.parse_args()
    operation = "check"
    # select the single fixture mode without exposing an arbitrary inner command
    if options.sample_application_renderer_bridge:
        operation = "sample_application_renderer_bridge"
    elif options.built_application_renderer_fixture:
        operation = "check_built_application_renderer"
    elif options.application_renderer_fixture:
        operation = "check_application_renderer"
    print(
        run(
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
            "--tmpfs",
            "/dev/shm",
            "--chdir",
            ROOT,
            "--",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])[sys.argv[2]]()",
            __file__,
            operation,
        ),
        end="",
    )


if __name__ == "__main__":
    main()
